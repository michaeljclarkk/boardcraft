//! Native Connect boards and Dependency operations. The caller owns authorization and the transaction.
use super::columns::{ColumnError, ColumnKind, CreateColumn};
use crate::{BoardId, ItemId};
use postgres::{GenericClient, Transaction};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConnectionConfig {
    pub board_ids: Vec<Uuid>,
    pub allow_multiple: bool,
}
impl ConnectionConfig {
    pub fn new(board_ids: Vec<Uuid>, allow_multiple: bool) -> Self {
        Self {
            board_ids,
            allow_multiple,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConnectionLink {
    pub item_id: Uuid,
    pub board_id: Uuid,
    pub item_name: String,
    pub available: bool,
}
impl ConnectionLink {
    pub fn new(item_id: Uuid, board_id: Uuid, item_name: String, available: bool) -> Self {
        Self {
            item_id,
            board_id,
            item_name,
            available,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConnectionCell {
    pub item_revision: i64,
    pub column_revision: i64,
    pub links: Vec<ConnectionLink>,
    pub total_count: u64,
    pub has_more: bool,
    pub original_text: Option<String>,
}
impl ConnectionCell {
    pub fn new(
        item_revision: i64,
        column_revision: i64,
        links: Vec<ConnectionLink>,
        total_count: u64,
        has_more: bool,
    ) -> Self {
        Self {
            item_revision,
            column_revision,
            links,
            total_count,
            has_more,
            original_text: None,
        }
    }
    pub fn with_original_text(mut self, text: Option<String>) -> Self {
        self.original_text = text;
        self
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SaveBoardConnections {
    pub item_revision: i64,
    pub column_revision: i64,
    pub target_item_ids: Vec<Uuid>,
}
impl SaveBoardConnections {
    pub fn new(item_revision: i64, column_revision: i64, target_item_ids: Vec<Uuid>) -> Self {
        Self {
            item_revision,
            column_revision,
            target_item_ids,
        }
    }
}

#[derive(Debug)]
pub enum ConnectionError {
    Missing,
    Invalid,
    Conflict,
    DependencyCycle,
    Database(postgres::Error),
}
impl From<postgres::Error> for ConnectionError {
    fn from(value: postgres::Error) -> Self {
        Self::Database(value)
    }
}

/// Settings share the ordinary owner column commit and its replay/revision contract.
pub fn configure_connections(
    db: &mut Transaction<'_>,
    board: BoardId,
    input: &CreateColumn,
    config: &ConnectionConfig,
    preserve_text: bool,
) -> Result<(), ColumnError> {
    if input.kind != ColumnKind::ConnectBoards
        || config.board_ids.len() > 50
        || config.board_ids.iter().any(Uuid::is_nil)
        || config
            .board_ids
            .iter()
            .copied()
            .collect::<HashSet<_>>()
            .len()
            != config.board_ids.len()
    {
        return Err(ColumnError::Invalid);
    }
    // Structure writers lock the board before inspecting the column.
    db.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR UPDATE",
        &[&board.as_uuid()],
    )?
    .ok_or(ColumnError::Missing)?;
    let replay = input.column_revision == 0
        && db
            .query_opt("SELECT id FROM board_columns WHERE id=$1", &[&input.id])?
            .is_some();
    if !replay {
        let existing = db.query_opt(
            "SELECT revision,kind,state FROM board_columns WHERE board_id=$1 AND id=$2",
            &[&board.as_uuid(), &input.id],
        )?;
        if let Some(existing) = existing.filter(|row| row.get::<_, &str>(1) == "text") {
            let revision: i64 = db
                .query_one(
                    "SELECT revision FROM boards WHERE id=$1",
                    &[&board.as_uuid()],
                )?
                .get(0);
            if existing.get::<_, i16>(2) != 0 {
                return Err(ColumnError::Missing);
            }
            if input.board_revision != revision
                || input.column_revision != existing.get::<_, i64>(0)
            {
                return Err(ColumnError::Conflict);
            }
            if !preserve_text && db.query_one(
                "SELECT EXISTS(SELECT 1 FROM item_cells WHERE column_id=$1 AND text_value IS NOT NULL AND text_value<>'')",
                &[&input.id],
            )?.get::<_, bool>(0) {
                return Err(ColumnError::ConnectionTextConfirmation);
            }
            // The composite FK cascades only the kind, retaining the exact cell payload and revision.
            db.execute(
                "UPDATE board_columns SET kind='connect_boards' WHERE board_id=$1 AND id=$2",
                &[&board.as_uuid(), &input.id],
            )?;
            disable_converted_dependencies(db, board, input.id)?;
        }
    }
    super::columns::create_column(db, board, input)?;
    if replay {
        return Ok(());
    }
    let count: i64 = db
        .query_one(
            "SELECT count(*) FROM boards WHERE id=ANY($1)",
            &[&config.board_ids],
        )?
        .get(0);
    if count as usize != config.board_ids.len() {
        return Err(ColumnError::Invalid);
    }
    db.execute("UPDATE board_columns SET connected_board_ids=$3,allow_multiple_connections=$4 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &input.id, &config.board_ids, &config.allow_multiple])?;
    link_retained_matches(db, board, input.id, config)?;
    Ok(())
}

fn disable_converted_dependencies(
    db: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
) -> Result<(), ColumnError> {
    let resource = column.to_string();
    let rows = db.query(
        "SELECT id,definition::text FROM automations WHERE board_id=$1 AND NOT archived AND definition IS NOT NULL FOR UPDATE",
        &[&board.as_uuid()],
    )?;
    for row in rows {
        let definition: crate::automation::Definition = serde_json::from_str(row.get::<_, &str>(1))
            .map_err(|_| ColumnError::HistoryEncoding)?;
        if definition.trigger.column_id.as_deref() == Some(&resource)
            || (definition.trigger.column_id.as_deref() == Some("Group")
                && (definition.trigger.value.as_deref() == Some(&resource)
                    || definition.trigger.previous_value.as_deref() == Some(&resource)))
            || definition.all_conditions().any(|condition| {
                condition.column_id == resource
                    || (condition.column_id == "Group"
                        && condition.value.as_deref() == Some(&resource))
            })
            || definition.all_actions().any(|action| {
                action.column_id.as_deref() == Some(&resource)
                    || (action.kind == crate::automation::ActionKind::MoveToGroup
                        && action.value.as_deref() == Some(&resource))
            })
        {
            db.execute(
                "UPDATE automations SET enabled=false,revision=revision+1,dependency_issue=$2 WHERE id=$1",
                &[&row.get::<_, Uuid>(0), &"Column converted to Connect boards. Existing text is retained; review this automation before enabling."],
            )?;
        }
    }
    Ok(())
}

// Ordinal case comparison does not expand a character or map non-ASCII letters into ASCII.
fn ordinal_name(text: &str) -> String {
    text.trim()
        .chars()
        .map(|ch| {
            if ch.is_ascii() {
                return ch.to_ascii_uppercase();
            }
            let mut upper = ch.to_uppercase();
            let first = upper.next().unwrap_or(ch);
            if upper.next().is_none() && !first.is_ascii() {
                first
            } else {
                ch
            }
        })
        .collect()
}

/// A comma may be part of an item name. Only one complete interpretation is accepted.
fn resolve_retained_text(
    text: &str,
    names: &HashMap<String, Vec<Uuid>>,
    multiple: bool,
) -> Vec<Uuid> {
    if !multiple {
        return names
            .get(&ordinal_name(text))
            .filter(|ids| ids.len() == 1)
            .cloned()
            .unwrap_or_default();
    }
    let parts: Vec<_> = text.split(',').collect();
    if parts.len() > 100 {
        return Vec::new();
    }
    let mut paths = vec![0u8; parts.len() + 1];
    let mut next = vec![0; parts.len()];
    let mut targets = vec![Uuid::nil(); parts.len()];
    paths[parts.len()] = 1;
    for start in (0..parts.len()).rev() {
        for end in start + 1..=parts.len() {
            if paths[start] >= 2 {
                break;
            }
            if paths[end] == 0 {
                continue;
            }
            let name = ordinal_name(&parts[start..end].join(","));
            if name.is_empty() {
                continue;
            }
            if let Some(ids) = names.get(&name) {
                for id in ids.iter().take(2) {
                    paths[start] = (paths[start] + paths[end]).min(2);
                    next[start] = end;
                    targets[start] = *id;
                    if paths[start] >= 2 {
                        break;
                    }
                }
            }
        }
    }
    if paths[0] != 1 {
        return Vec::new();
    }
    let mut ids = Vec::new();
    let mut index = 0;
    while index < parts.len() {
        if !ids.contains(&targets[index]) {
            ids.push(targets[index]);
        }
        index = next[index];
    }
    ids
}

fn link_retained_matches(
    db: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    config: &ConnectionConfig,
) -> Result<(), ColumnError> {
    if config.board_ids.is_empty() {
        return Ok(());
    }
    let rows = db.query(
        "SELECT i.id,c.text_value FROM item_cells c JOIN board_items i ON (i.board_id,i.id)=(c.board_id,c.item_id)
         WHERE c.board_id=$1 AND c.column_id=$2 AND i.state=0 AND c.text_value IS NOT NULL
         AND NOT EXISTS(SELECT 1 FROM item_connection_overrides o WHERE o.column_id=c.column_id AND o.item_id=c.item_id)
         AND NOT EXISTS(SELECT 1 FROM item_connections e WHERE e.column_id=c.column_id AND e.item_id=c.item_id)
         ORDER BY i.id FOR UPDATE OF i",
        &[&board.as_uuid(), &column],
    )?;
    if rows.is_empty() {
        return Ok(());
    }
    // Settings authorization holds configured board/workspace access through this transaction.
    let targets = db.query(
        "SELECT i.id,i.title FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
         WHERE i.board_id=ANY($1) AND i.state=0 AND g.active ORDER BY i.id FOR SHARE OF i,g",
        &[&config.board_ids],
    )?;
    let mut names: HashMap<String, Vec<Uuid>> = HashMap::new();
    for target in targets {
        names
            .entry(ordinal_name(target.get(1)))
            .or_default()
            .push(target.get(0));
    }
    for row in rows {
        let text: &str = row.get(1);
        if text.trim().is_empty() {
            continue;
        }
        let ids = resolve_retained_text(text, &names, config.allow_multiple);
        if ids.is_empty() {
            continue;
        }
        let item: Uuid = row.get(0);
        db.execute(
            "INSERT INTO item_connection_overrides(board_id,column_id,item_id) VALUES($1,$2,$3)",
            &[&board.as_uuid(), &column, &item],
        )?;
        for target in ids {
            db.execute("INSERT INTO item_connections(board_id,column_id,item_id,target_item_id) VALUES($1,$2,$3,$4)", &[&board.as_uuid(), &column, &item, &target])?;
        }
        let next: i64 = db
            .query_one(
                "UPDATE board_items SET revision=revision+1 WHERE id=$1 RETURNING revision",
                &[&item],
            )?
            .get(0);
        db.execute("INSERT INTO item_field_revisions(board_id,item_id,field,revision) VALUES($1,$2,$3,$4) ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision", &[&board.as_uuid(), &item, &format!("cell:{column}"), &next])?;
    }
    Ok(())
}

fn context(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    exclusive: bool,
) -> Result<(i64, ConnectionConfig, bool), ConnectionError> {
    let board_query = if exclusive {
        "SELECT id FROM boards WHERE id=$1 FOR UPDATE"
    } else {
        "SELECT id FROM boards WHERE id=$1 FOR SHARE"
    };
    db.query_opt(board_query, &[&board.as_uuid()])?
        .ok_or(ConnectionError::Missing)?;
    let row = db.query_opt("SELECT revision,connected_board_ids,allow_multiple_connections,kind='dependency'
        FROM board_columns WHERE board_id=$1 AND id=$2 AND kind IN ('connect_boards','dependency') AND state=0 FOR SHARE",
        &[&board.as_uuid(), &column])?.ok_or(ConnectionError::Missing)?;
    Ok((
        row.get(0),
        ConnectionConfig::new(row.get(1), row.get(2)),
        row.get(3),
    ))
}

/// Full picker selection, bounded to 100 links. Truncation disables editing in the UI.
pub fn read_connection_cell(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
) -> Result<ConnectionCell, ConnectionError> {
    let (column_revision, _, dependency) = context(db, board, column, false)?;
    let revision = db.query_opt("SELECT i.revision FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active FOR SHARE OF i,g",
        &[&board.as_uuid(), &item.as_uuid()])?.ok_or(ConnectionError::Missing)?.get(0);
    let rows = db.query("SELECT t.id,t.board_id,t.title,
        COALESCE(t.state=0 AND g.active AND (NOT $4 OR t.parent_item_id IS NULL OR (p.state=0 AND p.board_id=t.board_id)),false),
        count(*) OVER()
        FROM item_connections e JOIN board_items t ON t.id=e.target_item_id
        JOIN board_groups g ON (g.board_id,g.id)=(t.board_id,t.group_id)
        LEFT JOIN board_items p ON p.id=t.parent_item_id
        WHERE e.board_id=$1 AND e.column_id=$2 AND e.item_id=$3 ORDER BY t.id LIMIT 100",
        &[&board.as_uuid(), &column, &item.as_uuid(), &dependency])?;
    let total = rows.first().map_or(0, |row| row.get::<_, i64>(4) as u64);
    let links = rows
        .iter()
        .map(|row| {
            let available = row.get(3);
            ConnectionLink::new(
                row.get(0),
                row.get(1),
                if available {
                    row.get(2)
                } else {
                    "Unavailable item".into()
                },
                available,
            )
        })
        .collect();
    let original_text = db
        .query_opt(
            "SELECT text_value FROM item_cells WHERE board_id=$1 AND column_id=$2 AND item_id=$3",
            &[&board.as_uuid(), &column, &item.as_uuid()],
        )?
        .and_then(|row| row.get(0));
    Ok(
        ConnectionCell::new(revision, column_revision, links, total, total > 100)
            .with_original_text(original_text),
    )
}

/// Save one complete selection. Only additions need to remain eligible; retained unavailable links may be removed.
pub fn save_board_connections(
    db: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    input: &SaveBoardConnections,
    allowed_boards: &[Uuid],
) -> Result<ConnectionCell, ConnectionError> {
    let selected: HashSet<_> = input.target_item_ids.iter().copied().collect();
    if selected.len() != input.target_item_ids.len()
        || selected.len() > 100
        || selected.iter().any(Uuid::is_nil)
    {
        return Err(ConnectionError::Invalid);
    }
    let dependency: bool = db
        .query_opt(
            "SELECT kind='dependency' FROM board_columns WHERE board_id=$1 AND id=$2 AND kind IN ('connect_boards','dependency')",
            &[&board.as_uuid(), &column],
        )?
        .ok_or(ConnectionError::Missing)?
        .get(0);
    // The kind is fixed for a Dependency column. Serialise graph validation before item locks.
    let (column_revision, config, _) = context(db, board, column, dependency)?;
    if column_revision != input.column_revision {
        return Err(ConnectionError::Conflict);
    }
    let revision: i64 = db.query_opt("SELECT i.revision FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active FOR UPDATE OF i FOR SHARE OF g",
        &[&board.as_uuid(), &item.as_uuid()])?.ok_or(ConnectionError::Missing)?.get(0);
    let stamp = db
        .query_opt(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&item.as_uuid(), &format!("cell:{column}")],
        )?
        .map_or(1, |row| row.get::<_, i64>(0));
    if !(1..=revision).contains(&input.item_revision) || stamp > input.item_revision {
        return Err(ConnectionError::Conflict);
    }
    if (!config.allow_multiple && selected.len() > 1)
        || (config.board_ids.is_empty() && !selected.is_empty())
    {
        return Err(ConnectionError::Invalid);
    }
    let prior: HashSet<Uuid> = db
        .query(
            "SELECT target_item_id FROM item_connections WHERE column_id=$1 AND item_id=$2",
            &[&column, &item.as_uuid()],
        )?
        .iter()
        .map(|row| row.get(0))
        .collect();
    let additions: Vec<_> = selected.difference(&prior).copied().collect();
    if dependency
        && !additions.is_empty()
        && db
            .query_one(
                "WITH RECURSIVE upstream(id) AS (
                     SELECT unnest($3::uuid[])
                     UNION
                     SELECT e.target_item_id FROM item_connections e
                     JOIN upstream p ON p.id=e.item_id WHERE e.board_id=$1 AND e.column_id=$2
                 ) SELECT EXISTS (SELECT 1 FROM upstream WHERE id=$4)",
                &[&board.as_uuid(), &column, &additions, &item.as_uuid()],
            )?
            .get::<_, bool>(0)
    {
        return Err(ConnectionError::DependencyCycle);
    }
    // Target item/group locks keep validation true through commit without locking target boards out of order.
    let valid = db.query("SELECT t.id FROM board_items t JOIN board_groups g ON (g.board_id,g.id)=(t.board_id,t.group_id)
        WHERE t.id=ANY($1) AND t.board_id=ANY($2) AND t.board_id=ANY($3) AND t.state=0 AND g.active
        AND (NOT $4 OR t.parent_item_id IS NULL OR EXISTS (SELECT 1 FROM board_items p
            WHERE p.id=t.parent_item_id AND p.board_id=t.board_id AND p.state=0 FOR SHARE))
        ORDER BY t.id FOR SHARE OF t,g",
        &[&additions,&config.board_ids,&allowed_boards,&dependency])?;
    if valid.len() != additions.len() {
        return Err(ConnectionError::Invalid);
    }
    if selected != prior {
        db.execute("INSERT INTO item_connection_overrides(board_id,column_id,item_id) VALUES($1,$2,$3) ON CONFLICT(column_id,item_id) DO NOTHING", &[&board.as_uuid(), &column, &item.as_uuid()])?;
        db.execute("DELETE FROM item_connections WHERE column_id=$1 AND item_id=$2 AND NOT (target_item_id=ANY($3))", &[&column,&item.as_uuid(),&input.target_item_ids])?;
        for target in additions {
            db.execute("INSERT INTO item_connections(board_id,column_id,item_id,target_item_id) VALUES($1,$2,$3,$4)", &[&board.as_uuid(),&column,&item.as_uuid(),&target])?;
        }
        let next: i64 = db
            .query_one(
                "UPDATE board_items SET revision=revision+1 WHERE id=$1 RETURNING revision",
                &[&item.as_uuid()],
            )?
            .get(0);
        db.execute("INSERT INTO item_field_revisions(board_id,item_id,field,revision) VALUES($1,$2,$3,$4) ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision", &[&board.as_uuid(),&item.as_uuid(),&format!("cell:{column}"),&next])?;
    }
    read_connection_cell(db, board, column, item)
}

/// One bounded projection for the whole grid, including empty cells; no per-cell network or store reads.
pub(super) fn grid_connection_cells(
    db: &mut impl GenericClient,
    row_scope: &str,
    row_params: &[&(dyn postgres::types::ToSql + Sync)],
    link_limit: usize,
) -> Result<Vec<(Uuid, Uuid, bool, ConnectionCell)>, postgres::Error> {
    let rows = db.query(&format!("SELECT c.id,i.id,i.revision,c.revision,t.id,t.board_id,t.title,
        (t.state=0 AND tg.active AND (c.kind<>'dependency' OR t.parent_item_id IS NULL OR (p.state=0 AND p.board_id=t.board_id))),
        e.total,v.text_value,c.kind='dependency'
        FROM board_columns c JOIN board_items i ON i.board_id=c.board_id
        JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
        LEFT JOIN item_cells v ON (v.column_id,v.item_id)=(c.id,i.id)
        LEFT JOIN LATERAL (SELECT target_item_id,count(*) OVER() AS total FROM item_connections
            WHERE column_id=c.id AND item_id=i.id ORDER BY target_item_id LIMIT {link_limit}) e ON true
        LEFT JOIN board_items t ON t.id=e.target_item_id
        LEFT JOIN board_groups tg ON (tg.board_id,tg.id)=(t.board_id,t.group_id)
        LEFT JOIN board_items p ON p.id=t.parent_item_id
        WHERE c.board_id=$1 AND c.kind IN ('connect_boards','dependency') AND c.state=0 AND {row_scope}
        ORDER BY c.id,i.id,t.id"), row_params)?;
    let mut cells: Vec<(Uuid, Uuid, bool, ConnectionCell)> = Vec::new();
    for row in rows {
        let id = (row.get::<_, Uuid>(0), row.get::<_, Uuid>(1));
        if cells
            .last()
            .is_none_or(|(col, item, _, _)| (*col, *item) != id)
        {
            let total = row.get::<_, Option<i64>>(8).unwrap_or(0) as u64;
            cells.push((
                id.0,
                id.1,
                row.get(10),
                ConnectionCell::new(
                    row.get(2),
                    row.get(3),
                    Vec::new(),
                    total,
                    total > link_limit as u64,
                )
                .with_original_text(row.get(9)),
            ));
        }
        if let Some(target) = row.get::<_, Option<Uuid>>(4) {
            let available = row.get::<_, Option<bool>>(7).unwrap_or(false);
            if let Some((_, _, _, cell)) = cells.last_mut() {
                cell.links.push(ConnectionLink::new(
                    target,
                    row.get(5),
                    if available {
                        row.get(6)
                    } else {
                        "Unavailable item".into()
                    },
                    available,
                ));
            }
        }
    }
    Ok(cells)
}

#[cfg(test)]
mod retained_tests {
    use super::*;

    #[test]
    fn retained_connections_require_one_complete_interpretation() {
        let entries = [
            (1, "North"),
            (2, "East, West"),
            (3, "South"),
            (4, "South"),
            (5, "Élan"),
        ];
        let mut names: HashMap<String, Vec<Uuid>> = HashMap::new();
        for (id, name) in entries {
            names
                .entry(ordinal_name(name))
                .or_default()
                .push(Uuid::from_u128(id));
        }
        let resolve = |text, multiple| resolve_retained_text(text, &names, multiple);
        assert_eq!(
            resolve(" north, East, West ", true),
            vec![Uuid::from_u128(1), Uuid::from_u128(2)]
        );
        for text in ["North, South", "North, Missing", "", "North,", "Missing"] {
            assert!(resolve(text, true).is_empty(), "{text}");
        }
        assert_eq!(resolve("North, North", true), vec![Uuid::from_u128(1)]);
        assert_eq!(resolve(" éLAN ", true), vec![Uuid::from_u128(5)]);
        assert_eq!(resolve("East, West", false), vec![Uuid::from_u128(2)]);
        assert!(resolve("North, East, West", false).is_empty());
        let hundred = vec!["North"; 100].join(",");
        assert_eq!(resolve(&hundred, true), vec![Uuid::from_u128(1)]);
        assert!(resolve(&format!("{hundred},North"), true).is_empty());
        names.insert(ordinal_name("North, East, West"), vec![Uuid::from_u128(6)]);
        assert!(resolve_retained_text("North, East, West", &names, true).is_empty());
        assert_eq!(
            resolve_retained_text("North, East, West", &names, false),
            vec![Uuid::from_u128(6)]
        );
        for (a, b) in [("ı", "I"), ("ſ", "S"), ("ß", "ẞ"), ("K", "K")] {
            assert_ne!(ordinal_name(a), ordinal_name(b));
        }
        assert_eq!(ordinal_name("𐐨ς"), ordinal_name("𐐀Σ"));
    }
}
