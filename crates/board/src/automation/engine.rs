//! Evaluate saved typed recipes inside the caller's item transaction.
//!
//! The caller owns the item mutation and commits the item, runs and notification
//! intents together. The engine never keeps a snapshot between operations.
use super::model::*;
use super::rules;
use crate::{BoardId, ItemId};
use postgres::GenericClient;
use std::collections::{HashMap, HashSet, VecDeque};
use uuid::Uuid;

pub struct Event {
    pub kind: TriggerKind,
    pub column_id: Option<String>,
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub recipients: Vec<String>,
    pub actor: Uuid,
    source: Option<String>,
    post_id: Option<Uuid>,
    reaction: Option<String>,
}

impl Event {
    /// A conversation transition shares its stable identity across its events.
    pub fn conversation(
        kind: TriggerKind,
        actor: Uuid,
        recipients: Vec<String>,
        source: String,
        post_id: Uuid,
        reaction: Option<String>,
    ) -> Self {
        Self {
            kind,
            column_id: None,
            before: Vec::new(),
            after: Vec::new(),
            recipients,
            actor,
            source: Some(source),
            post_id: Some(post_id),
            reaction,
        }
    }
    pub fn item_created(actor: Uuid) -> Self {
        Self {
            kind: TriggerKind::ItemCreated,
            column_id: None,
            before: Vec::new(),
            after: Vec::new(),
            recipients: Vec::new(),
            actor,
            source: None,
            post_id: None,
            reaction: None,
        }
    }

    pub fn renamed(actor: Uuid, before: &str, after: &str) -> Self {
        Self {
            kind: TriggerKind::ColumnChanged,
            column_id: Some("Name".into()),
            before: vec![before.into()],
            after: vec![after.into()],
            recipients: Vec::new(),
            actor,
            source: None,
            post_id: None,
            reaction: None,
        }
    }

    pub fn column_changed(
        actor: Uuid,
        column: &str,
        before: Option<String>,
        after: Option<String>,
        source: Option<String>,
    ) -> Self {
        Self::column_values_changed(
            actor,
            column,
            before.into_iter().collect(),
            after.into_iter().collect(),
            source,
        )
    }

    pub fn button_clicked(actor: Uuid, column: &str) -> Self {
        Self {
            kind: TriggerKind::ButtonClicked,
            column_id: Some(column.into()),
            before: Vec::new(),
            after: Vec::new(),
            recipients: Vec::new(),
            actor,
            source: None,
            post_id: None,
            reaction: None,
        }
    }

    /// Structured scalar events preserve both Date and optional Time values.
    pub fn column_values_changed(
        actor: Uuid,
        column: &str,
        before: Vec<String>,
        after: Vec<String>,
        source: Option<String>,
    ) -> Self {
        Self {
            kind: TriggerKind::ColumnChanged,
            column_id: Some(column.into()),
            before,
            after,
            recipients: Vec::new(),
            actor,
            source,
            post_id: None,
            reaction: None,
        }
    }

    /// The accepted event identity. It makes a retried enclosing write reuse the
    /// same run instead of applying the actions twice.
    fn idempotency(&self, item: ItemId, item_revision: i64, rule: &str) -> String {
        let source = self
            .source
            .clone()
            .unwrap_or_else(|| item_revision.to_string());
        format!("{}:{source}:{rule}", item.as_uuid().simple())
    }
}

#[derive(Debug)]
pub enum Error {
    Rejected(String),
    Database(postgres::Error),
}

impl From<postgres::Error> for Error {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

#[derive(Debug)]
pub enum ButtonError {
    InvalidClick,
    Missing,
    AutomationRequired,
    Engine(Error),
}

impl From<postgres::Error> for ButtonError {
    fn from(error: postgres::Error) -> Self {
        Self::Engine(Error::Database(error))
    }
}

/// Accept one identified button press inside the caller's transaction. The item
/// lock serializes concurrent retries; its revision, actions and run receipts
/// commit together. A replay returns the original result even after rule edits.
pub fn press_button(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    actor: Uuid,
    click: Uuid,
) -> Result<Outcome, ButtonError> {
    if click.is_nil() {
        return Err(ButtonError::InvalidClick);
    }
    db.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR SHARE",
        &[&board.as_uuid()],
    )?
    .ok_or(ButtonError::Missing)?;
    db.query_opt(
        "SELECT i.id FROM board_items i
         JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
         JOIN board_columns c ON c.board_id=i.board_id
         WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active
           AND c.id=$3 AND c.kind='button' AND c.state=0
         FOR UPDATE OF i FOR SHARE OF g,c",
        &[&board.as_uuid(), &item.as_uuid(), &column],
    )?
    .ok_or(ButtonError::Missing)?;
    let source = format!("button:{actor}:{column}:{click}");
    let prefix = format!("{}:{source}:", item.as_uuid().simple());
    fn accepted_outcome(
        db: &mut impl GenericClient,
        board: BoardId,
        item: ItemId,
        actor: Uuid,
        prefix: &str,
    ) -> Result<Vec<postgres::Row>, postgres::Error> {
        db.query(
            "SELECT outcome FROM automation_runs
             WHERE board_id=$1 AND item_id=$2 AND actor_id=$3
               AND left(idempotency_key,length($4))=$4",
            &[&board.as_uuid(), &item.as_uuid(), &actor, &prefix],
        )
    }
    let previous = accepted_outcome(db, board, item, actor, &prefix)?;
    if !previous.is_empty() {
        return Ok(
            if previous
                .iter()
                .any(|row| row.get::<_, &str>(0) == "succeeded")
            {
                Outcome::Succeeded
            } else {
                Outcome::ConditionNotMet
            },
        );
    }
    let column_id = column.to_string();
    let rules = load_rules(db, board).map_err(ButtonError::Engine)?;
    let configured = rules.iter().any(|rule| {
        rule.enabled
            && rule.definition.as_ref().is_some_and(|definition| {
                definition.trigger.kind == TriggerKind::ButtonClicked
                    && definition.trigger.column_id.as_deref() == Some(column_id.as_str())
            })
    });
    if !configured {
        return Err(ButtonError::AutomationRequired);
    }
    db.execute(
        "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &item.as_uuid()],
    )?;
    let mut event = Event::button_clicked(actor, &column_id);
    event.source = Some(source);
    apply_rules(db, board, item, event, Vec::new(), rules).map_err(ButtonError::Engine)?;
    Ok(
        if accepted_outcome(db, board, item, actor, &prefix)?
            .iter()
            .any(|row| row.get::<_, &str>(0) == "succeeded")
        {
            Outcome::Succeeded
        } else {
            Outcome::ConditionNotMet
        },
    )
}

struct ItemState {
    id: String,
    title: String,
    group: String,
    revision: i64,
    created_by: Option<Uuid>,
    statuses: HashMap<String, String>,
    texts: HashMap<String, String>,
    dates: HashMap<String, crate::store::DateValue>,
    links: HashMap<String, crate::store::LinkValue>,
    emails: HashMap<String, crate::store::EmailValue>,
    phones: HashMap<String, crate::store::PhoneValue>,
    tags: HashMap<String, Vec<String>>,
    people: HashMap<String, Vec<String>>,
}

fn load_item(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
) -> Result<ItemState, Error> {
    let row = db
        .query_opt(
            "SELECT i.title,i.group_id,i.revision,i.created_by FROM board_items i
             JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
             WHERE i.board_id=$1 AND i.id=$2 AND g.active AND i.state=0",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .ok_or_else(|| Error::Rejected("The item is no longer available.".into()))?;
    let statuses = db
        .query(
            "SELECT c.column_id,c.value FROM item_cells c
             JOIN board_columns s ON s.id=c.column_id
             WHERE c.board_id=$1 AND c.item_id=$2 AND s.kind='status' AND s.state=0 AND c.value IS NOT NULL",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .into_iter()
        .map(|row| (row.get::<_, Uuid>(0).to_string(), row.get::<_, String>(1)))
        .collect();
    let mut texts: HashMap<String, String> = db
        .query(
            "SELECT c.column_id,CASE WHEN s.kind IN ('number','rating') THEN c.number_value::text WHEN s.kind='checkbox' THEN c.checked_value::text WHEN s.kind='week' THEN to_char(c.date_value,'YYYY-MM-DD') ELSE c.text_value END FROM item_cells c
        JOIN board_columns s ON s.id=c.column_id WHERE c.board_id=$1 AND c.item_id=$2
        AND s.kind IN ('text','long_text','color_picker','hour','country','number','rating','checkbox','week') AND s.state=0
        AND (c.checked_value IS NOT NULL OR c.number_value IS NOT NULL OR (s.kind='week' AND c.date_value IS NOT NULL) OR (c.text_value IS NOT NULL AND c.text_value<>''))",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .into_iter()
        .map(|row| (row.get::<_, Uuid>(0).to_string(), row.get::<_, String>(1)))
        .collect();
    // File presence is derived from active assets, never a generic text cell.
    for row in db.query(
        "SELECT DISTINCT f.column_id FROM column_files f
        JOIN board_columns c ON (c.board_id,c.id)=(f.board_id,f.column_id)
        WHERE f.board_id=$1 AND f.item_id=$2 AND NOT f.deleted AND c.state=0 AND c.kind='files'",
        &[&board.as_uuid(), &item.as_uuid()],
    )? {
        texts.insert(row.get::<_, Uuid>(0).to_string(), "files".into());
    }
    let dates = db.query(
        "SELECT c.column_id,to_char(c.date_value,'YYYY-MM-DD'),to_char(c.time_value,'HH24:MI:SS') FROM item_cells c
        JOIN board_columns s ON s.id=c.column_id WHERE c.board_id=$1 AND c.item_id=$2
        AND s.kind IN ('date','week') AND s.state=0 AND c.date_value IS NOT NULL",
        &[&board.as_uuid(),&item.as_uuid()],
    )?.into_iter().map(|row| (row.get::<_,Uuid>(0).to_string(),crate::store::DateValue::new(row.get(1),row.get(2)))).collect();
    let links = db
        .query(
            "SELECT c.column_id,c.link_url,c.link_text FROM item_cells c
        JOIN board_columns s ON s.id=c.column_id WHERE c.board_id=$1 AND c.item_id=$2
        AND s.kind='link' AND s.state=0 AND c.link_url IS NOT NULL",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .into_iter()
        .map(|row| {
            (
                row.get::<_, Uuid>(0).to_string(),
                crate::store::LinkValue::new(row.get(1), row.get(2)),
            )
        })
        .collect();
    let emails = db
        .query(
            "SELECT c.column_id,c.text_value,c.link_text FROM item_cells c
        JOIN board_columns s ON s.id=c.column_id WHERE c.board_id=$1 AND c.item_id=$2
        AND s.kind='email' AND s.state=0 AND c.text_value IS NOT NULL",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .into_iter()
        .map(|row| {
            (
                row.get::<_, Uuid>(0).to_string(),
                crate::store::EmailValue::new(row.get(1), row.get(2)),
            )
        })
        .collect();
    let phones = db
        .query(
            "SELECT c.column_id,c.text_value,c.link_text FROM item_cells c
        JOIN board_columns s ON s.id=c.column_id WHERE c.board_id=$1 AND c.item_id=$2
        AND s.kind='phone' AND s.state=0 AND c.text_value IS NOT NULL",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .into_iter()
        .map(|row| {
            (
                row.get::<_, Uuid>(0).to_string(),
                crate::store::PhoneValue::new(row.get(1), row.get(2)),
            )
        })
        .collect();
    let tags = db
        .query(
            "SELECT c.column_id,c.label_ids FROM item_cells c
             JOIN board_columns s ON (s.board_id,s.id)=(c.board_id,c.column_id)
             WHERE c.board_id=$1 AND c.item_id=$2 AND s.kind='tags' AND s.state=0
             AND c.label_ids IS NOT NULL",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .into_iter()
        .map(|row| {
            (
                row.get::<_, Uuid>(0).to_string(),
                row.get::<_, Vec<String>>(1),
            )
        })
        .collect();
    let people=db.query("SELECT c.column_id,c.people FROM item_cells c JOIN board_columns s ON s.id=c.column_id AND s.board_id=c.board_id WHERE c.board_id=$1 AND c.item_id=$2 AND s.state=0 AND s.kind='people' AND c.people IS NOT NULL",&[&board.as_uuid(),&item.as_uuid()])?.into_iter().map(|row|(row.get::<_,Uuid>(0).to_string(),row.get(1))).collect();
    Ok(ItemState {
        people,
        id: item.as_uuid().to_string(),
        title: row.get(0),
        group: row.get(1),
        revision: row.get(2),
        created_by: row.get(3),
        statuses,
        texts,
        dates,
        links,
        emails,
        phones,
        tags,
    })
}

fn item_values(item: &ItemState) -> HashMap<String, Vec<String>> {
    let mut values = item.people.clone();
    values.insert("Name".into(), vec![item.title.clone()]);
    values.insert("Group".into(), vec![item.group.clone()]);
    for (column, value) in &item.statuses {
        values.insert(column.clone(), vec![value.clone()]);
    }
    for (column, value) in &item.texts {
        values.insert(column.clone(), vec![value.clone()]);
    }
    for (column, value) in &item.dates {
        values.insert(
            column.clone(),
            std::iter::once(value.date.clone())
                .chain(value.time.clone())
                .collect(),
        );
    }
    for (column, value) in &item.links {
        values.insert(
            column.clone(),
            vec![
                value.url().to_owned(),
                value.label().unwrap_or("").to_owned(),
            ],
        );
    }
    for (column, value) in &item.emails {
        values.insert(
            column.clone(),
            std::iter::once(value.address().to_owned())
                .chain(value.label().map(str::to_owned))
                .collect(),
        );
    }
    for (column, value) in &item.phones {
        values.insert(
            column.clone(),
            std::iter::once(value.number().to_owned())
                .chain(value.country().map(str::to_owned))
                .collect(),
        );
    }
    for (column, tags) in &item.tags {
        values.insert(column.clone(), tags.clone());
    }
    values
}

fn trigger_matches(trigger: &Trigger, event: &Event) -> bool {
    trigger.kind == event.kind
        && (trigger.kind != TriggerKind::ButtonClicked || trigger.column_id == event.column_id)
        && (trigger.kind != TriggerKind::PersonAssigned
            || trigger.column_id.as_deref().unwrap_or("Assigned")
                == event.column_id.as_deref().unwrap_or(""))
        && (trigger.kind != TriggerKind::ColumnChanged
            || (trigger
                .column_id
                .as_deref()
                .is_some_and(|column| event.column_id.as_deref() == Some(column))
                && (trigger.value.is_none()
                    || trigger.value.as_deref() == Some("") && event.after.is_empty()
                    || event
                        .after
                        .iter()
                        .any(|value| Some(value) == trigger.value.as_ref()))
                && (trigger.previous_value.is_none()
                    || trigger.previous_value.as_deref() == Some("") && event.before.is_empty()
                    || event
                        .before
                        .iter()
                        .any(|value| Some(value) == trigger.previous_value.as_ref()))))
}

/// Run every ready rule for this event, including the events produced by their
/// actions. Each rule runs at most once per accepted item transition.
pub fn apply(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
    event: Event,
) -> Result<usize, Error> {
    if event.kind == TriggerKind::ItemCreated {
        crate::history::record_item_event(db, board, item, event.actor, "Created item", None)?;
    }
    let rules = load_rules(db, board)?;
    apply_rules(db, board, item, event, Vec::new(), rules)
}

/// Evaluate the ordered events from one accepted conversation transition in
/// the same queue and state as their cascading actions.
pub fn apply_conversation_post(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
    mut events: Vec<Event>,
) -> Result<usize, Error> {
    if events.is_empty() {
        return Ok(0);
    }
    let rules = load_rules(db, board)?;
    let first = events.remove(0);
    apply_rules(db, board, item, first, events, rules)
}

fn apply_rules(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
    event: Event,
    following: Vec<Event>,
    rules: Vec<Rule>,
) -> Result<usize, Error> {
    if rules.is_empty() {
        return Ok(0);
    }
    let catalog = super::store::catalog(db, board.as_uuid())
        .map_err(|_| Error::Rejected("The automation catalog could not be read.".to_owned()))?;
    let mut state = load_item(db, board, item)?;
    // Numeric persistence can retain the old scale for a numerically equal
    // accepted edit. Every condition and subsequent event in this operation
    // observes the accepted in-memory spelling, just as its trigger does.
    if event.kind == TriggerKind::ColumnChanged
        && let Some(column) = event.column_id.as_ref()
        && catalog
            .column(column)
            .is_some_and(|column| matches!(column.kind.as_str(), "number" | "rating"))
    {
        if let Some(value) = event.after.first() {
            state.texts.insert(column.clone(), value.clone());
        } else {
            state.texts.remove(column);
        }
    }
    let original_group = state.group.clone();
    let original_statuses = state.statuses.clone();
    let original_people = state.people.clone();
    let original_dates = state.dates.clone();
    let trigger_column = event.column_id.clone();
    let actor = event.actor;
    let mut queue = VecDeque::from([event]);
    queue.extend(following);
    let mut evaluated = HashSet::new();
    let mut runs = 0;
    while let Some(event) = queue.pop_front() {
        if event.kind == TriggerKind::ColumnChanged
            && event
                .column_id
                .as_ref()
                .and_then(|id| catalog.column(id))
                .is_some_and(|c| c.kind == "people")
        {
            let added: Vec<String> = event
                .after
                .iter()
                .filter(|p| !event.before.contains(p))
                .cloned()
                .collect();
            if !added.is_empty() {
                queue.push_back(Event {
                    kind: TriggerKind::PersonAssigned,
                    column_id: event.column_id.clone(),
                    before: event.before.clone(),
                    after: event.after.clone(),
                    recipients: added,
                    actor: event.actor,
                    source: event.source.clone(),
                    post_id: None,
                    reaction: None,
                });
            }
        }
        let values = item_values(&state);
        let item_revision = state.revision;
        let mut before = values.clone();
        if event.kind == TriggerKind::ItemCreated {
            // A created item had no cells: every populated column is a change.
            before.clear();
        }
        for rule in &rules {
            let Some(definition) = &rule.definition else {
                continue;
            };
            if evaluated.contains(&rule.id) || !trigger_matches(&definition.trigger, &event) {
                continue;
            }
            evaluated.insert(rule.id.clone());
            let condition = rules::conditions_match_all(
                &definition.conditions,
                definition.conditions_mode,
                &values,
            );
            let branches: Vec<bool> = definition
                .action_groups
                .iter()
                .map(|group| rules::conditions_match_all(&group.conditions, group.mode, &values))
                .collect();
            let outcome = if !rule.enabled {
                Outcome::SkippedDisabled
            } else if !condition {
                Outcome::ConditionNotMet
            } else {
                Outcome::Succeeded
            };
            let idempotency = event.idempotency(item, item_revision, &rule.id);
            let trigger_snapshot = serde_json::json!({
                "trigger": {
                    "kind": event.kind,
                    "columnId": event.column_id,
                    "before": event.before,
                    "after": event.after,
                    "postId": event.post_id,
                    "reactionType": event.reaction,
                    "recipients": event.recipients,
                },
                "rule": {
                    "trigger": rule.trigger,
                    "conditions": rule.conditions,
                    "enabled": rule.enabled,
                    "disposition": rule.disposition,
                    "evidence": rule.evidence,
                    "decision": rule.decision,
                    "definition": definition,
                }
            })
            .to_string();
            let inserted = db.query_opt(
                "INSERT INTO automation_runs(
                        id,automation_id,board_id,item_id,item_title,idempotency_key,
                        rule_name,rule_revision,item_revision,actor_id,outcome,
                        trigger_snapshot,action_snapshot)
                     VALUES(gen_random_uuid(),$1,$2,$3,$4,$5,$6,$7::bigint,$8,$9,$10,$11,'{}')
                     ON CONFLICT (idempotency_key) DO NOTHING RETURNING id",
                &[
                    &store_uuid(&rule.id)?,
                    &board.as_uuid(),
                    &item.as_uuid(),
                    &state.title,
                    &idempotency,
                    &rule.name,
                    &rule.revision,
                    &item_revision,
                    &event.actor,
                    &outcome_name(outcome),
                    &trigger_snapshot,
                ],
            )?;
            if inserted.is_none() {
                continue;
            }
            runs += 1;
            let mut index = 0usize;
            if outcome == Outcome::Succeeded {
                for action in &definition.actions {
                    execute(
                        db,
                        board,
                        item,
                        &mut state,
                        action,
                        index,
                        &event,
                        rule,
                        &catalog,
                        &idempotency,
                    )?;
                    index += 1;
                }
                for (branch, group) in branches.iter().zip(&definition.action_groups) {
                    for action in &group.actions {
                        if *branch {
                            execute(
                                db,
                                board,
                                item,
                                &mut state,
                                action,
                                index,
                                &event,
                                rule,
                                &catalog,
                                &idempotency,
                            )?;
                        }
                        index += 1;
                    }
                }
            }
            let action_snapshot = serde_json::json!({
                "actions": rule.actions,
                "assigneeIds": rule.assignee_ids,
                "groupId": state.group,
                "statuses": state.statuses,
                "dates": state.dates.iter().map(|(column,value)| (column, serde_json::json!({"date":value.date,"time":value.time}))).collect::<HashMap<_,_>>(),
                "configuredActions": definition.actions,
                "configuredActionGroups": definition.action_groups,
                "matchedActionGroups": branches,
                "executed": outcome == Outcome::Succeeded,
            })
            .to_string();
            db.execute(
                "UPDATE automation_runs SET action_snapshot=$2 WHERE idempotency_key=$1",
                &[&idempotency, &action_snapshot],
            )?;
        }
        enqueue_changes(&mut queue, &before, &item_values(&state), &event);
    }
    let mut changed_columns: Vec<_> = original_statuses
        .keys()
        .chain(state.statuses.keys())
        .collect();
    changed_columns.sort();
    changed_columns.dedup();
    let actor_name = catalog
        .people
        .iter()
        .find(|person| person.id == actor.to_string())
        .map_or("Unknown user", |person| person.name.as_str());
    if original_group != state.group {
        db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value)
            VALUES($1,$2,$3,$4,$5,'GroupId',$6,$7)",
            &[&board.as_uuid(),&item.as_uuid(),&state.revision,&actor,&actor_name,&original_group,&state.group])?;
    }
    for (column, people) in &state.people {
        if original_people.get(column) == Some(people) {
            continue;
        }
        let id = Uuid::parse_str(column)
            .map_err(|_| Error::Rejected("Invalid people column.".into()))?;
        let created = db
            .query_opt(
                "SELECT 1 FROM item_cells WHERE column_id=$1 AND item_id=$2",
                &[&id, &item.as_uuid()],
            )?
            .is_none();
        let next = (!people.is_empty()).then_some(people);
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,people,revision) VALUES($1,$2,$3,'people',$4,$5) ON CONFLICT(column_id,item_id) DO UPDATE SET people=excluded.people,revision=excluded.revision",&[&board.as_uuid(),&id,&item.as_uuid(),&next,&state.revision])?;
        db.execute("INSERT INTO item_field_revisions(board_id,item_id,field,revision) VALUES($1,$2,$3,$4) ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision",&[&board.as_uuid(),&item.as_uuid(),&format!("cell:{id}"),&state.revision])?;
        if trigger_column.as_ref() != Some(column) {
            let before = crate::store::CellValue::People(
                original_people
                    .get(column)
                    .cloned()
                    .map(crate::store::PeopleValue::new),
            );
            let after =
                crate::store::CellValue::People(next.cloned().map(crate::store::PeopleValue::new));
            crate::history::record_cell_change(
                db,
                board,
                id,
                item,
                state.revision,
                created,
                &before,
                &after,
                actor,
                actor_name,
            )
            .map_err(date_error)?;
        }
    }
    for column in changed_columns {
        // The caller records the triggering field using its pre-write value and final value.
        if trigger_column.as_ref() == Some(column) {
            continue;
        }
        let before = original_statuses.get(column).map(String::as_str);
        let after = state.statuses.get(column).map(String::as_str);
        let column = Uuid::parse_str(column)
            .map_err(|_| Error::Rejected("Invalid status column identity".into()))?;
        crate::history::record_status_change(
            db,
            board,
            column,
            item,
            state.revision,
            before,
            after,
            actor,
            actor_name,
        )
        .map_err(|error| match error {
            crate::columns::Error::Store(error) => Error::Database(error),
            _ => Error::Rejected("The status activity could not be recorded.".into()),
        })?;
    }
    let mut changed_dates: Vec<_> = original_dates.keys().chain(state.dates.keys()).collect();
    changed_dates.sort();
    changed_dates.dedup();
    for column in changed_dates {
        let before = crate::store::CellValue::Date(original_dates.get(column).cloned());
        let after = crate::store::CellValue::Date(state.dates.get(column).cloned());
        if before == after {
            continue;
        }
        let id = Uuid::parse_str(column)
            .map_err(|_| Error::Rejected("Invalid date column identity".into()))?;
        // Persist only the settled effect, matching tracked original-to-final properties.
        let created = crate::store::set_date_automatic(
            db,
            board,
            id,
            item,
            state.revision,
            state.dates.get(column).unwrap(),
        )
        .map_err(date_error)?;
        // The caller owns activity for the user's triggering cell, using its pre-write value.
        if trigger_column.as_ref() == Some(column) {
            continue;
        }
        crate::history::record_cell_change(
            db,
            board,
            id,
            item,
            state.revision,
            created,
            &before,
            &after,
            actor,
            actor_name,
        )
        .map_err(|error| match error {
            crate::store::ColumnError::Database(error) => Error::Database(error),
            _ => Error::Rejected("The date activity could not be recorded.".into()),
        })?;
    }
    Ok(runs)
}

fn store_uuid(rule: &str) -> Result<Uuid, Error> {
    super::store::parse_rule_id(rule)
        .ok_or_else(|| Error::Rejected("This automation identity is not valid.".into()))
}

fn outcome_name(outcome: Outcome) -> String {
    match outcome {
        Outcome::Succeeded => "succeeded".into(),
        Outcome::SkippedDisabled => "skipped_disabled".into(),
        Outcome::ConditionNotMet => "condition_not_met".into(),
    }
}

fn load_rules(db: &mut impl GenericClient, board: BoardId) -> Result<Vec<Rule>, Error> {
    let rows = db.query(
        "SELECT id,name,trigger,conditions,actions,enabled,revision::bigint,disposition,
                dependency_issue,product_column_id,assignee_ids,source_recipes,
                evidence,decision,canonical_rule_id,definition::text,position::bigint,archived,
                created_by,to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM automations WHERE board_id=$1 AND NOT archived AND disposition='ready'
           AND dependency_issue IS NULL ORDER BY position,id LIMIT 251",
        &[&board.as_uuid()],
    )?;
    if rows.len() > rules::MAXIMUM_RULES as usize {
        return Err(Error::Rejected(
            "The automation configuration limit was exceeded. Ask the Owner to archive unused rules."
                .into(),
        ));
    }
    rows.into_iter()
        .map(|row| {
            let definition: Option<String> = row.try_get(15)?;
            Ok(Rule {
                id: super::store::rule_id(row.get::<_, Uuid>(0)),
                name: row.get(1),
                trigger: row.get(2),
                conditions: row.get(3),
                actions: row.get(4),
                enabled: row.get(5),
                revision: row.get(6),
                disposition: Disposition::Ready,
                dependency_issue: row.get(8),
                product_column_id: row.get(9),
                assignee_ids: row.get(10),
                source_recipes: row.get(11),
                evidence: row.get(12),
                decision: row.get(13),
                canonical_rule_id: row.get(14),
                definition: definition.and_then(|text| serde_json::from_str(&text).ok()),
                position: row.get(16),
                archived: row.get(17),
                created_by: row.try_get::<_, Uuid>(18)?.to_string(),
                created_at: row.get(19),
            })
        })
        .collect::<Result<Vec<_>, postgres::Error>>()
        .map_err(Error::Database)
}

#[allow(clippy::too_many_arguments)]
fn execute(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
    state: &mut ItemState,
    action: &Action,
    index: usize,
    event: &Event,
    rule: &Rule,
    catalog: &Catalog,
    idempotency: &str,
) -> Result<(), Error> {
    match action.kind {
        ActionKind::ChangeStatus => {
            let column = action.column_id.as_deref().unwrap_or("");
            let id = Uuid::parse_str(column).map_err(|_| {
                Error::Rejected(format!(
                    "Automation '{}' has an invalid status column.",
                    rule.name
                ))
            })?;
            let value = action.value.as_deref().unwrap_or("");
            let value = (!value.is_empty() && value != "empty").then(|| value.to_owned());
            let changed =
                crate::columns::set_status_automatic(db, board, id, item, state.revision, value);
            let (saved, _) = match changed {
                Ok(saved) => saved,
                Err(crate::columns::Error::Store(error)) => return Err(Error::Database(error)),
                Err(_) => {
                    return Err(Error::Rejected(format!(
                        "Automation '{}' cannot set an unavailable status. Update the recipe, then retry.",
                        rule.name
                    )));
                }
            };
            state.revision = saved.revision;
            if let Some(value) = saved.value {
                state.statuses.insert(id.to_string(), value);
            } else {
                state.statuses.remove(&id.to_string());
            }
        }
        ActionKind::MoveToGroup => {
            let group = action.value.as_deref().unwrap_or("");
            db.query_opt(
                "SELECT 1 FROM board_groups WHERE board_id=$1 AND id=$2 AND active",
                &[&board.as_uuid(), &group],
            )?
            .ok_or_else(|| {
                Error::Rejected(format!(
                    "Automation '{}' cannot move the item to an unavailable group.",
                    rule.name
                ))
            })?;
            db.execute(
                "UPDATE board_items SET group_id=$3,group_revision=revision
                 WHERE board_id=$1 AND id=$2 AND group_id<>$3",
                &[&board.as_uuid(), &item.as_uuid(), &group],
            )?;
            state.group = group.to_owned();
        }
        ActionKind::Notify => {
            let recipients = match action.recipient() {
                Recipient::Creator => vec![state.created_by.unwrap_or(event.actor).to_string()],
                Recipient::People => action.person_ids.clone(),
                Recipient::TriggerPeople => event.recipients.clone(),
                Recipient::Assigned => state
                    .people
                    .get(action.column_id.as_deref().unwrap_or("Assigned"))
                    .cloned()
                    .unwrap_or_default(),
            };
            let title = action.title.as_deref().unwrap_or("Automation notification");
            let message = action.message.as_deref().unwrap_or("");
            let automation_id = store_uuid(&rule.id)?;
            let mut expanded = Vec::new();
            for recipient in recipients {
                if let Some(team) = recipient.strip_prefix("team:") {
                    let id = Uuid::parse_str(team)
                        .map_err(|_| Error::Rejected("Invalid team.".into()))?;
                    if db
                        .query_opt(
                            "SELECT 1 FROM teams WHERE id=$1 AND NOT deleted FOR SHARE",
                            &[&id],
                        )?
                        .is_none()
                    {
                        if action.recipient() == Recipient::People {
                            return Err(Error::Rejected(
                                "The selected team is no longer available.".into(),
                            ));
                        }
                        continue;
                    }
                    expanded.extend(
                        db.query(
                            "SELECT account_id::text FROM team_members WHERE team_id=$1",
                            &[&id],
                        )?
                        .into_iter()
                        .map(|r| r.get::<_, String>(0)),
                    );
                } else {
                    expanded.push(recipient)
                }
            }
            let mut seen = HashSet::new();
            for recipient in expanded {
                if !seen.insert(recipient.clone()) {
                    continue;
                }
                let Ok(recipient) = Uuid::parse_str(&recipient) else {
                    continue;
                };
                if event.kind == TriggerKind::PersonMentioned && recipient == event.actor {
                    continue;
                }
                let exists = db.query_opt(
                    "SELECT 1 FROM accounts WHERE id=$1 AND active",
                    &[&recipient],
                )?;
                if exists.is_none() {
                    continue;
                }
                crate::notifications::enqueue_delivery(
                    db,
                    &crate::notifications::DeliveryIntent {
                        board_id: board.as_uuid(),
                        item_id: item.as_uuid(),
                        automation_id: Some(automation_id),
                        recipient_id: recipient,
                        actor_id: Some(event.actor),
                        kind: match event.kind {
                            TriggerKind::PersonMentioned => "mention",
                            TriggerKind::PersonAssigned => "assignment",
                            TriggerKind::ItemCreated => "creation",
                            _ => "automation",
                        },
                        title: expand(title, state, event, catalog, board),
                        message: expand(message, state, event, catalog, board),
                        idempotency_key: format!("notify:{idempotency}:{index}:{recipient}"),
                    },
                )?;
            }
        }
        ActionKind::SetDate | ActionKind::PushDate => {
            let column = action.column_id.as_deref().unwrap_or("");
            let id = Uuid::parse_str(column)
                .map_err(|_| Error::Rejected("Invalid date column identity".into()))?;
            let previous = state.dates.get(column);
            if action.kind == ActionKind::PushDate && previous.is_none() {
                return Ok(());
            }
            let row = if action.kind == ActionKind::PushDate {
                let date = &previous.unwrap().date;
                db.query_one(
                    "SELECT to_char($1::text::date+$2::int,'YYYY-MM-DD'),
                    ($1::text::date+$2::int) BETWEEN DATE '0001-01-01' AND DATE '9999-12-31'",
                    &[date, &action.days],
                )?
            } else {
                db.query_one("SELECT to_char(base+$2::int,'YYYY-MM-DD'),
                    (base+$2::int) BETWEEN DATE '0001-01-01' AND DATE '9999-12-31'
                    FROM (SELECT CASE WHEN $3 THEN (created_at AT TIME ZONE 'Australia/Brisbane')::date
                    ELSE (current_timestamp AT TIME ZONE 'Australia/Brisbane')::date END AS base
                    FROM board_items WHERE id=$1) source",
                    &[&item.as_uuid(),&action.days,&(action.date_basis()==DateBasis::ItemCreation)])?
            };
            if row.get::<_, Option<bool>>(1) != Some(true) {
                return Err(Error::Rejected(if action.kind == ActionKind::PushDate {
                    "An automation would push a date outside the supported calendar. Correct its day offset and retry."
                } else {
                    "An automation would set a date outside the supported calendar. Correct its date basis or day offset and retry."
                }.into()));
            }
            let value = crate::store::DateValue::new(
                row.get(0),
                if action.kind == ActionKind::PushDate {
                    previous.and_then(|value| value.time.clone())
                } else {
                    None
                },
            );
            if previous == Some(&value) {
                return Ok(());
            }
            state.dates.insert(id.to_string(), value);
        }
        ActionKind::AssignPeople
        | ActionKind::ReplacePeople
        | ActionKind::ClearPeople
        | ActionKind::AssignCreator => {
            let column = action.column_id.as_deref().unwrap_or("Assigned");
            let target = catalog
                .column(column)
                .filter(|c| c.kind == "people")
                .ok_or_else(|| Error::Rejected("Choose an available people column.".into()))?;
            let mut people = match action.kind {
                ActionKind::AssignPeople => state.people.get(column).cloned().unwrap_or_default(),
                _ => Vec::new(),
            };
            let incoming = match action.kind {
                ActionKind::ClearPeople => Vec::new(),
                ActionKind::AssignCreator => {
                    vec![state.created_by.unwrap_or(event.actor).to_string()]
                }
                _ => action.person_ids.clone(),
            };
            for principal in incoming {
                if !target
                    .choices
                    .iter()
                    .any(|choice| choice.value == principal)
                {
                    return Err(Error::Rejected(
                        "The selected person or team is no longer available.".into(),
                    ));
                }
                if let Some(id) = principal.strip_prefix("team:") {
                    if db
                        .query_opt(
                            "SELECT 1 FROM teams WHERE id::text=$1 AND NOT deleted FOR SHARE",
                            &[&id],
                        )?
                        .is_none()
                    {
                        return Err(Error::Rejected(
                            "The selected team is no longer available.".into(),
                        ));
                    }
                }
                if !people.contains(&principal) {
                    people.push(principal)
                }
            }
            state.people.insert(column.to_owned(), people);
        }
    }
    Ok(())
}

fn date_error(error: crate::store::ColumnError) -> Error {
    match error {
        crate::store::ColumnError::Database(error) => Error::Database(error),
        crate::store::ColumnError::DateClock => Error::Rejected("Choose an unambiguous Brisbane time. This historical clock transition is not supported.".into()),
        crate::store::ColumnError::DateRange => Error::Rejected("The Brisbane time falls outside the source UTC calendar.".into()),
        _ => Error::Rejected("The automation date is unavailable. Update the recipe, then retry.".into()),
    }
}

fn expand(
    message: &str,
    state: &ItemState,
    event: &Event,
    catalog: &Catalog,
    board: BoardId,
) -> String {
    let post = event.post_id.map(|id| id.to_string()).unwrap_or_default();
    let path = event
        .post_id
        .map(|id| {
            format!(
                "/boards/{}/pulses/{}/updates/{id}",
                board.as_uuid(),
                state.id
            )
        })
        .unwrap_or_default();
    let actor = catalog
        .people
        .iter()
        .find(|person| person.id == event.actor.to_string())
        .map(|person| person.name.as_str())
        .unwrap_or("");
    message
        .replace("{item.name}", &state.title)
        .replace("{board.name}", &catalog.board_name)
        .replace("{item.id}", &state.id)
        .replace("{post.id}", &post)
        .replace("{post.url}", &path)
        .replace("{actor.id}", &event.actor.to_string())
        .replace("{actor.name}", actor)
        .replace(
            "{reaction.type}",
            event.reaction.as_deref().unwrap_or_default(),
        )
}

fn enqueue_changes(
    queue: &mut VecDeque<Event>,
    before: &HashMap<String, Vec<String>>,
    after: &HashMap<String, Vec<String>>,
    source: &Event,
) {
    // A tracked Status receipt refers to the requested change, before its cascading effects.
    let source_key = source.source.as_ref().map(|key| {
        if let Some(attempt) = key.strip_prefix("status-edit:") {
            format!("status-effect:{attempt}")
        } else {
            key.clone()
        }
    });
    let mut columns: Vec<_> = before.keys().chain(after.keys()).collect();
    columns.sort();
    columns.dedup();
    for column in columns {
        let value = after.get(column).cloned().unwrap_or_default();
        let previous = before.get(column).cloned().unwrap_or_default();
        if previous != value {
            queue.push_back(Event {
                kind: TriggerKind::ColumnChanged,
                column_id: Some(column.clone()),
                before: previous,
                after: value,
                recipients: Vec::new(),
                actor: source.actor,
                source: source_key.clone(),
                post_id: None,
                reaction: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_clear_emits_an_empty_transition_for_following_rules() {
        let actor = Uuid::from_u128(1);
        let source =
            Event::column_changed(actor, "Name", Some("Ink".into()), Some("Wash".into()), None);
        let before = HashMap::from([("status".to_owned(), vec!["done".to_owned()])]);
        let mut queue = VecDeque::new();
        enqueue_changes(&mut queue, &before, &HashMap::new(), &source);
        let event = queue.pop_front().unwrap();
        assert_eq!(event.column_id.as_deref(), Some("status"));
        assert_eq!(event.before, vec!["done"]);
        assert!(event.after.is_empty());
        assert_eq!(event.actor, actor);
        assert!(queue.is_empty());
    }
}
