use crate::{ApiResult, access, read_json, realtime::Hub, wire::WireRequest};
use boardcraft_account::Account;
use boardcraft_api::{
    CreateMyWorkItem, CreatedMyWorkItem, MyWorkBoard, MyWorkBucket, MyWorkBucketKind, MyWorkColumn,
    MyWorkData, MyWorkGroup, MyWorkInput, MyWorkItem, MyWorkPerson, MyWorkPreferences,
    MyWorkStatus, SaveMyWorkPreferences,
};
use boardcraft_board::{BoardId, ItemId, automation, store};
use postgres::{Client, IsolationLevel, Row, Transaction};
use std::collections::HashSet;
use tiny_http::Method;
use uuid::Uuid;

const CHOICE_LIMIT: i64 = 1_000;
const MAX_OFFSET: usize = 100_000;
const MAX_SELECTIONS: usize = 200;

pub(super) fn route(
    db: &mut Client,
    request: &mut dyn WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
    hub: &Hub,
) -> ApiResult {
    let action = match (
        request.method(),
        path.split('/').collect::<Vec<_>>().as_slice(),
    ) {
        (&Method::Get, ["", "navigation", "my-work"]) => {
            Action::Read(if request.body_length().unwrap_or(0) == 0 {
                MyWorkInput::default()
            } else {
                read_json(request)?
            })
        }
        (&Method::Put, ["", "navigation", "my-work", "preferences"]) => {
            Action::Save(read_json(request)?)
        }
        (&Method::Get, ["", "navigation", "my-work", "boards", board, "groups"]) => {
            Action::Groups(Uuid::parse_str(board).map_err(|_| 422u16)?)
        }
        (&Method::Post, ["", "navigation", "my-work", "items"]) => {
            Action::Create(read_json(request)?)
        }
        _ => return Err(404),
    };
    let actor = actor?;
    let mut tx = match action {
        Action::Read(_) => db
            .build_transaction()
            .isolation_level(IsolationLevel::RepeatableRead)
            .start(),
        _ => db.transaction(),
    }
    .map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?;
    let account_id = account.id;
    let mut created = None;
    let mut preferences_changed = false;
    let body = match action {
        Action::Read(input) => serde_json::to_vec(&read(&mut tx, account, input)?),
        Action::Save(input) => {
            let (accepted, changed) = save_preferences(&mut tx, account.id, input)?;
            preferences_changed = changed;
            serde_json::to_vec(&accepted)
        }
        Action::Groups(board) => serde_json::to_vec(&groups(&mut tx, account, board)?),
        Action::Create(input) => {
            let (accepted, recipients) = create(&mut tx, account, input)?;
            created = recipients.map(|recipients| (accepted.board_id, accepted.id, recipients));
            serde_json::to_vec(&accepted)
        }
    }
    .map_err(|_| 500u16)?;
    tx.commit().map_err(unavailable)?;
    if preferences_changed {
        hub.publish_my_work_preferences(account_id);
    }
    if let Some((board, item, recipients)) = created {
        for recipient in recipients {
            hub.publish_my_work_item(recipient);
        }
        // The creating person is not always in the explicit recipient list,
        // and every other board reader still needs the new row.
        hub.publish_board(db, boardcraft_api::ChangeKind::ItemCreated, board, item);
    }
    Ok((body, None))
}

enum Action {
    Read(MyWorkInput),
    Save(SaveMyWorkPreferences),
    Groups(Uuid),
    Create(CreateMyWorkItem),
}

fn preferences(tx: &mut Transaction<'_>, account: Uuid) -> Result<MyWorkPreferences, u16> {
    let profile = tx
        .query_opt(
            "SELECT revision,my_work_board_ids,my_work_person_ids,my_work_hide_done
             FROM personal_profiles WHERE account_id=$1",
            &[&account],
        )
        .map_err(unavailable)?;
    Ok(profile.map_or(
        MyWorkPreferences {
            revision: 0,
            board_ids: Vec::new(),
            person_ids: Vec::new(),
            hide_done: false,
        },
        |row| MyWorkPreferences {
            revision: row.get(0),
            board_ids: row.get(1),
            person_ids: row.get(2),
            hide_done: row.get(3),
        },
    ))
}

fn visible_boards() -> String {
    format!(
        "SELECT b.board_id,b.name,w.name AS workspace_name
         FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id
         WHERE {} AND {}",
        access::board_visible(""),
        access::workspace_visible("")
    )
}

pub(super) fn visible_people() -> String {
    format!(
        "SELECT a.id,a.username AS name,a.role FROM accounts a
         WHERE a.active AND (a.id=$1 OR EXISTS (
             SELECT 1 FROM visible_boards visible
             JOIN board_policies b ON b.board_id=visible.board_id
             JOIN workspaces w ON w.id=b.workspace_id WHERE {} AND {}
         ))",
        access::board_visible("").replace("$1", "a.id"),
        access::workspace_visible("").replace("$1", "a.id")
    )
}

fn read(tx: &mut Transaction<'_>, account: Account, input: MyWorkInput) -> Result<MyWorkData, u16> {
    if input.offset > MAX_OFFSET
        || !(1..=100).contains(&input.page_size)
        || input.bucket.is_none() && input.offset != 0
    {
        return Err(422);
    }
    let preferences = preferences(tx, account.id)?;
    let boards = tx
        .query(
            &format!(
                "SELECT b.board_id,b.name,b.workspace_name,
                    ($3 AND EXISTS (SELECT 1 FROM board_groups g
                                   WHERE g.board_id=b.board_id AND g.active)
                        AND EXISTS (SELECT 1 FROM board_columns c
                                    WHERE c.board_id=b.board_id AND c.state=0 AND c.kind='people'
                                      AND c.my_work_assignment))
                 FROM ({}) b
                 ORDER BY (b.board_id=ANY($2)) DESC,b.name,b.board_id LIMIT $4",
                visible_boards()
            ),
            &[
                &account.id,
                &preferences.board_ids,
                &!account.role.is_read_only(),
                &CHOICE_LIMIT,
            ],
        )
        .map_err(unavailable)?
        .into_iter()
        .map(|row| MyWorkBoard {
            id: row.get(0),
            name: row.get(1),
            workspace_name: row.get(2),
            can_create: row.get(3),
        })
        .collect::<Vec<_>>();
    let can_create = boards.iter().any(|board| board.can_create);
    let people = tx
        .query(
            &format!(
                "WITH visible_boards AS ({}), people AS ({})
                 SELECT id::text,name FROM people
                 ORDER BY (id::text=ANY($2)) DESC,lower(name),id LIMIT $3",
                visible_boards(),
                visible_people()
            ),
            &[&account.id, &preferences.person_ids, &CHOICE_LIMIT],
        )
        .map_err(unavailable)?
        .into_iter()
        .map(|row| MyWorkPerson {
            id: row.get(0),
            name: row.get(1),
        })
        .collect();
    let buckets = buckets(tx, account.id, &preferences, input)?;
    Ok(MyWorkData {
        preferences,
        boards,
        people,
        can_create,
        buckets,
    })
}

fn buckets(
    tx: &mut Transaction<'_>,
    account: Uuid,
    preferences: &MyWorkPreferences,
    input: MyWorkInput,
) -> Result<Vec<MyWorkBucket>, u16> {
    let kinds = input
        .bucket
        .map_or_else(|| MyWorkBucketKind::ALL.to_vec(), |kind| vec![kind]);
    let requested = input.bucket.map(bucket_number);
    let offset = input.offset as i64;
    let end = offset + input.page_size as i64;
    let sql = format!(
        "WITH visible_boards AS ({}), people_choices AS ({}),
         selected_people AS (
            SELECT id FROM people_choices
            WHERE (cardinality($3::text[])=0 AND id=$1) OR id::text=ANY($3)
         ), selected_principals AS (
            SELECT id::text FROM selected_people
            UNION SELECT m.team_id::text FROM team_members m JOIN teams t ON t.id=m.team_id AND NOT t.deleted JOIN selected_people p ON p.id=m.account_id
            UNION SELECT 'team:' || m.team_id::text FROM team_members m JOIN teams t ON t.id=m.team_id AND NOT t.deleted JOIN selected_people p ON p.id=m.account_id
         ), regional AS (
            SELECT (CURRENT_TIMESTAMP AT TIME ZONE COALESCE(p.time_zone,'Australia/Brisbane'))::date AS today,
                CASE p.week_start WHEN 'sunday' THEN 0 ELSE 1 END AS first_day
            FROM accounts a LEFT JOIN personal_profiles p ON p.account_id=a.id WHERE a.id=$1
         ), bounds AS (
            SELECT today, today + (7-(extract(dow from today)::int-first_day+7)%7) AS next_week
            FROM regional
         ), fields AS (
            SELECT b.board_id,b.name,dc.id AS date_id,dc.title AS date_name,
                sc.id AS status_id,sc.title AS status_name
            FROM visible_boards b
            LEFT JOIN LATERAL (
                SELECT c.id,c.title FROM board_columns c
                WHERE c.board_id=b.board_id AND c.kind='date' AND c.state=0
                ORDER BY (c.my_work_field='due') DESC NULLS LAST,c.position,c.id LIMIT 1
            ) dc ON true
            LEFT JOIN LATERAL (
                SELECT c.id,c.title FROM board_columns c
                WHERE c.board_id=b.board_id AND c.kind='status' AND c.state=0
                ORDER BY (c.my_work_field='status') DESC NULLS LAST,c.position,c.id LIMIT 1
            ) sc ON true
            WHERE cardinality($2::uuid[])=0 OR b.board_id=ANY($2)
         ), matched AS (
            SELECT i.id,i.title,f.board_id,f.name AS board_name,g.id AS group_id,g.name AS group_name,
                i.parent_item_id,d.date_value AS due,label.key,label.label,label.color,
                f.date_id,f.date_name,f.status_id,f.status_name,COALESCE(label.is_done,false) AS is_done,
                CASE WHEN d.date_value IS NULL THEN 5
                     WHEN d.date_value < bounds.today THEN 0
                     WHEN d.date_value = bounds.today THEN 1
                     WHEN d.date_value < bounds.next_week THEN 2
                     WHEN d.date_value < bounds.next_week + 7 THEN 3 ELSE 4 END AS bucket
            FROM fields f JOIN board_items i ON i.board_id=f.board_id
            JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id AND g.active
            CROSS JOIN bounds
            LEFT JOIN item_cells d ON d.column_id=f.date_id AND d.item_id=i.id
            LEFT JOIN item_cells s ON s.column_id=f.status_id AND s.item_id=i.id
            LEFT JOIN status_labels label ON label.column_id=f.status_id AND label.key=s.value
            WHERE i.state=0 AND (NOT $4 OR NOT COALESCE(label.is_done,false))
              AND (i.parent_item_id IS NULL OR EXISTS (
                  SELECT 1 FROM board_items parent JOIN board_groups pg
                      ON pg.board_id=parent.board_id AND pg.id=parent.group_id AND pg.active
                  WHERE parent.board_id=i.board_id AND parent.id=i.parent_item_id
                    AND parent.state=0 AND parent.parent_item_id IS NULL
              ))
              AND EXISTS (
                  SELECT 1 FROM item_cells a JOIN board_columns c ON c.id=a.column_id
                  WHERE a.item_id=i.id AND c.state=0 AND c.kind='people' AND c.my_work_assignment
                    AND a.people && ARRAY(SELECT id FROM selected_principals)
              )
         ), ranked AS (
            SELECT *,count(*) OVER (PARTITION BY bucket) AS total,
                row_number() OVER (PARTITION BY bucket ORDER BY due,id) AS rank
            FROM matched WHERE $5::int IS NULL OR bucket=$5
         )
         SELECT r.*,to_char(r.due,'YYYY-MM-DD') AS due_text,
             ARRAY(SELECT principal FROM (
                SELECT DISTINCT unnest(a.people) AS principal
                FROM item_cells a JOIN board_columns c ON c.id=a.column_id
                WHERE a.item_id=r.id AND c.state=0 AND c.kind='people' AND c.my_work_assignment
             ) assignments ORDER BY principal LIMIT 24) AS principals
         FROM ranked r WHERE r.rank=1 OR r.rank>$6 AND r.rank<=$7
         ORDER BY r.bucket,r.rank",
        visible_boards(),
        visible_people()
    );
    let rows = tx
        .query(
            &sql,
            &[
                &account,
                &preferences.board_ids,
                &preferences.person_ids,
                &preferences.hide_done,
                &requested,
                &offset,
                &end,
            ],
        )
        .map_err(unavailable)?;
    let principals: Vec<String> = rows
        .iter()
        .filter(|row| row.get::<_, i64>("rank") > offset)
        .flat_map(|row| row.get::<_, Vec<String>>("principals"))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let names: std::collections::HashMap<String, String> = tx
        .query(
            &format!(
                "WITH visible_boards AS ({}), people AS ({})
                 SELECT id::text,name FROM people WHERE id::text=ANY($2)
                 UNION ALL SELECT id::text,name FROM teams WHERE id::text=ANY($2)
                 UNION ALL SELECT 'team:'||id::text,name FROM teams WHERE ('team:'||id::text)=ANY($2)",
                visible_boards(),
                visible_people()
            ),
            &[&account, &principals],
        )
        .map_err(unavailable)?
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    Ok(kinds
        .into_iter()
        .map(|kind| {
            let mut matching = rows
                .iter()
                .filter(|row| row.get::<_, i32>("bucket") == bucket_number(kind))
                .peekable();
            let total_count = matching
                .peek()
                .map_or(0, |row| row.get::<_, i64>("total") as usize);
            let items = matching
                .filter(|row| row.get::<_, i64>("rank") > offset)
                .map(|row| item(row, &names))
                .collect::<Vec<_>>();
            let next = input.offset + items.len();
            MyWorkBucket {
                kind,
                total_count,
                next_offset: (next < total_count && next <= MAX_OFFSET).then_some(next),
                items,
            }
        })
        .collect())
}

fn bucket_number(kind: MyWorkBucketKind) -> i32 {
    match kind {
        MyWorkBucketKind::PastDates => 0,
        MyWorkBucketKind::Today => 1,
        MyWorkBucketKind::ThisWeek => 2,
        MyWorkBucketKind::NextWeek => 3,
        MyWorkBucketKind::Later => 4,
        MyWorkBucketKind::NoDate => 5,
    }
}

fn item(row: &Row, names: &std::collections::HashMap<String, String>) -> MyWorkItem {
    let column = |id, title| {
        row.get::<_, Option<Uuid>>(id).map(|id| MyWorkColumn {
            id: id.to_string(),
            name: row.get(title),
        })
    };
    MyWorkItem {
        id: row.get("id"),
        name: row.get("title"),
        board_id: row.get("board_id"),
        board_name: row.get("board_name"),
        group_id: row.get("group_id"),
        group_name: row.get("group_name"),
        parent_item_id: row.get("parent_item_id"),
        due: row.get("due_text"),
        status: row.get::<_, Option<String>>("key").map(|id| MyWorkStatus {
            id,
            name: row.get("label"),
            color: row.get("color"),
        }),
        date_column: column("date_id", "date_name"),
        status_column: column("status_id", "status_name"),
        people: row
            .get::<_, Vec<String>>("principals")
            .into_iter()
            .filter_map(|id| {
                names.get(&id).map(|name| MyWorkPerson {
                    id,
                    name: name.clone(),
                })
            })
            .collect(),
        is_done: row.get("is_done"),
    }
}

fn save_preferences(
    tx: &mut Transaction<'_>,
    account: Uuid,
    input: SaveMyWorkPreferences,
) -> Result<(MyWorkPreferences, bool), u16> {
    if !(0..i64::from(i32::MAX)).contains(&input.expected_revision)
        || input.board_ids.len() > MAX_SELECTIONS
        || input.person_ids.len() > MAX_SELECTIONS
        || input.board_ids.iter().any(Uuid::is_nil)
        || input
            .person_ids
            .iter()
            .any(|id| id.trim().is_empty() || id.encode_utf16().count() > 100)
        || input.board_ids.iter().collect::<HashSet<_>>().len() != input.board_ids.len()
        || input.person_ids.iter().collect::<HashSet<_>>().len() != input.person_ids.len()
    {
        return Err(422);
    }
    tx.execute(
        "INSERT INTO personal_profiles(account_id) VALUES ($1) ON CONFLICT DO NOTHING",
        &[&account],
    )
    .map_err(unavailable)?;
    tx.query_one(
        "SELECT account_id FROM personal_profiles WHERE account_id=$1 FOR UPDATE",
        &[&account],
    )
    .map_err(unavailable)?;
    let current = preferences(tx, account)?;
    if current.revision != input.expected_revision {
        return if current.revision > input.expected_revision
            && current.board_ids == input.board_ids
            && current.person_ids == input.person_ids
            && current.hide_done == input.hide_done
        {
            Ok((current, false))
        } else {
            Err(409)
        };
    }
    let new_boards = input
        .board_ids
        .iter()
        .copied()
        .filter(|id| !current.board_ids.contains(id))
        .collect::<Vec<_>>();
    let new_people = input
        .person_ids
        .iter()
        .filter(|id| !current.person_ids.contains(id))
        .cloned()
        .collect::<Vec<_>>();
    let row = tx
        .query_one(
            &format!(
                "WITH visible_boards AS ({}), people AS ({})
             SELECT (SELECT count(*) FROM visible_boards WHERE board_id=ANY($2)),
                    (SELECT count(*) FROM people WHERE id::text=ANY($3))",
                visible_boards(),
                visible_people()
            ),
            &[&account, &new_boards, &new_people],
        )
        .map_err(unavailable)?;
    if row.get::<_, i64>(0) as usize != new_boards.len()
        || row.get::<_, i64>(1) as usize != new_people.len()
    {
        return Err(422);
    }
    tx.execute(
        "UPDATE personal_profiles SET my_work_board_ids=$2,my_work_person_ids=$3,
             my_work_hide_done=$4,revision=revision+1,updated_at=now() WHERE account_id=$1",
        &[
            &account,
            &input.board_ids,
            &input.person_ids,
            &input.hide_done,
        ],
    )
    .map_err(unavailable)?;
    Ok((preferences(tx, account)?, true))
}

fn groups(
    tx: &mut Transaction<'_>,
    account: Account,
    board: Uuid,
) -> Result<Vec<MyWorkGroup>, u16> {
    let board_id = BoardId::new(board).ok_or(422u16)?;
    access::authorize(tx, &account, board_id, access::Operation::SelectedWrite)?;
    Ok(tx
        .query(
            "SELECT g.id,g.name FROM board_groups g WHERE g.board_id=$1 AND g.active
         AND EXISTS (SELECT 1 FROM board_columns c WHERE c.board_id=$1 AND c.state=0
                     AND c.kind='people' AND c.my_work_assignment)
         ORDER BY g.position,g.id LIMIT $2",
            &[&board, &CHOICE_LIMIT],
        )
        .map_err(unavailable)?
        .into_iter()
        .map(|row| MyWorkGroup {
            id: row.get(0),
            name: row.get(1),
        })
        .collect())
}

fn create(
    tx: &mut Transaction<'_>,
    account: Account,
    input: CreateMyWorkItem,
) -> Result<(CreatedMyWorkItem, Option<Vec<Uuid>>), u16> {
    let board = BoardId::new(input.board_id).ok_or(422u16)?;
    let item = ItemId::new(input.id).ok_or(422u16)?;
    access::authorize(tx, &account, board, access::Operation::SelectedWrite)?;
    let saved = store::create_group_item(tx, board, &input.group_id, item, account.id, &input.name)
        .map_err(|err| match err {
            store::CreateError::InvalidGroup | store::CreateError::InvalidTitle => 422,
            store::CreateError::Collision => 409,
            store::CreateError::Database(err) => unavailable(err),
        })?;
    let recipients = if saved.created {
        let column: Uuid = tx
            .query_opt(
                "SELECT id FROM board_columns WHERE board_id=$1 AND state=0 AND kind='people'
             AND my_work_assignment
             ORDER BY position,id LIMIT 1 FOR SHARE",
                &[&input.board_id],
            )
            .map_err(unavailable)?
            .ok_or(422u16)?
            .get(0);
        let actor_name = crate::history_actor_name(tx, account.id).map_err(|_| 503u16)?;
        boardcraft_board::history::save_cell(
            tx,
            board,
            column,
            item,
            saved.item.revision,
            store::CellValue::People(Some(store::PeopleValue::new(vec![account.id.to_string()]))),
            account.id,
            &actor_name,
            boardcraft_board::history::CellSaveMode::Create { history: false },
        )
        .map_err(cell_save_failure)?;
        store::mark_my_work_created(tx, item).map_err(unavailable)?;
        automation::apply(tx, board, item, automation::Event::item_created(account.id))
            .map_err(crate::engine_error)?;
        Some(
            tx.query(
                &format!(
                    "SELECT a.id FROM accounts a JOIN board_policies b ON b.board_id=$1
                 JOIN workspaces w ON w.id=b.workspace_id WHERE a.active AND {} AND {}",
                    access::board_visible("").replace("$1", "a.id"),
                    access::workspace_visible("").replace("$1", "a.id")
                ),
                &[&input.board_id],
            )
            .map_err(unavailable)?
            .into_iter()
            .map(|row| row.get(0))
            .collect(),
        )
    } else {
        let is_my_work: bool = tx
            .query_one(
                "SELECT my_work_create FROM board_items WHERE id=$1",
                &[&input.id],
            )
            .map_err(unavailable)?
            .get(0);
        if !is_my_work {
            return Err(409);
        }
        None
    };
    let accepted = tx
        .query_one(
            "SELECT title,group_id,revision FROM board_items WHERE id=$1",
            &[&input.id],
        )
        .map_err(unavailable)?;
    Ok((
        CreatedMyWorkItem {
            id: input.id,
            board_id: input.board_id,
            group_id: accepted.get(1),
            name: accepted.get(0),
            revision: accepted.get(2),
        },
        recipients,
    ))
}

fn cell_save_failure(error: boardcraft_board::history::CellSaveError) -> u16 {
    match error {
        boardcraft_board::history::CellSaveError::Cell(error) => {
            crate::column_cells::error(error).wire().0
        }
        boardcraft_board::history::CellSaveError::AutomationRejected(message) => {
            log::warn!("automation rejected: {message}");
            422
        }
        boardcraft_board::history::CellSaveError::Database(error) => unavailable(error),
    }
}

fn unavailable(error: postgres::Error) -> u16 {
    log::error!("My Work unavailable sqlstate={:?}", error.code());
    503
}
