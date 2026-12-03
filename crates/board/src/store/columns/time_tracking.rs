use super::{BoardId, CellValue, ItemId, TypedCell};
use postgres::{GenericClient, Row, Transaction, types::ToSql};
use uuid::Uuid;

const PERIOD_ERROR: &str = "Choose a start and end in the past, in chronological order.";
const SESSION_CONFLICT: &str = "Review the latest completed session before changing it.";
const DATE_FORMAT: &str = r#"YYYY-MM-DD"T"HH24:MI:SS.US"Z""#;
const INSTANT_PATTERN: &str = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}([.][0-9]{1,9})?(Z|[+-][0-9]{2}:[0-9]{2})$";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeSessionAction {
    Start,
    Stop,
    Add,
    Edit,
    Remove,
}

impl TimeSessionAction {
    fn description(self) -> &'static str {
        match self {
            Self::Start => "Start time session",
            Self::Stop => "Stop time session",
            Self::Add => "Add time session",
            Self::Edit => "Edit time session",
            Self::Remove => "Remove time session",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeTimeSession {
    pub session_id: Uuid,
    pub action: TimeSessionAction,
    pub expected_revision: i64,
    pub start: Option<String>,
    pub end: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimeTrackingValue {
    pub completed_seconds: i64,
    pub running_since: Option<String>,
    pub running_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackedSession {
    pub id: Uuid,
    pub actor_id: Uuid,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub revision: i64,
    pub edited: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackedHistory {
    pub sessions: Vec<TrackedSession>,
    pub has_more: bool,
}

#[derive(Debug)]
pub enum TimeTrackingError {
    Missing(&'static str),
    Invalid(&'static str),
    Conflict(&'static str),
    Database(postgres::Error),
}

impl From<postgres::Error> for TimeTrackingError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

fn require_column(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
) -> Result<String, TimeTrackingError> {
    db.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR SHARE",
        &[&board.as_uuid()],
    )?
    .ok_or(TimeTrackingError::Missing("This board is unavailable."))?;
    Ok(db
        .query_opt(
            "SELECT title FROM board_columns WHERE board_id=$1 AND id=$2 AND kind='time_tracking' AND state=0 FOR SHARE",
            &[&board.as_uuid(), &column],
        )?
        .ok_or(TimeTrackingError::Missing(
            "This column is unavailable or has a different type. Restore it before opening its content.",
        ))?
        .get(0))
}

fn require_item(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
    write: bool,
) -> Result<i64, TimeTrackingError> {
    let lock = if write {
        "FOR UPDATE OF i FOR SHARE OF g"
    } else {
        "FOR SHARE OF i,g"
    };
    let row = db
        .query_opt(
            &format!("SELECT i.revision,i.parent_item_id IS NULL OR EXISTS(
                SELECT 1 FROM board_items parent WHERE (parent.board_id,parent.id)=(i.board_id,i.parent_item_id)
                AND parent.state=0) AS parent_available
            FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
            WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active {lock}"),
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .ok_or(TimeTrackingError::Missing(
            "This item's content is unavailable. Restore its board, group and item before opening it.",
        ))?;
    if !row.get::<_, bool>(1) {
        return Err(TimeTrackingError::Missing(
            "This item's parent is unavailable. Restore it before opening the content.",
        ));
    }
    Ok(row.get(0))
}

fn session_from_row(row: Row) -> TrackedSession {
    TrackedSession {
        id: row.get(0),
        actor_id: row.get(1),
        started_at: row.get(2),
        ended_at: row.get(3),
        revision: row.get(4),
        edited: row.get(5),
    }
}

const SESSION_FIELDS: &str = r#"id,actor_id,to_char(started_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
    to_char(ended_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),revision,edited"#;

pub fn read_time_tracking_history(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
    column: Uuid,
    offset: u32,
) -> Result<TrackedHistory, TimeTrackingError> {
    require_column(db, board, column)?;
    require_item(db, board, item, false)?;
    let rows = db.query(
        &format!("SELECT {SESSION_FIELDS} FROM time_tracking_sessions
         WHERE board_id=$1 AND item_id=$2 AND column_id=$3 ORDER BY started_at DESC,id LIMIT 51 OFFSET $4"),
        &[&board.as_uuid(), &item.as_uuid(), &column, &i64::from(offset)],
    )?;
    Ok(TrackedHistory {
        has_more: rows.len() > 50,
        sessions: rows.into_iter().take(50).map(session_from_row).collect(),
    })
}

fn manual_period(
    db: &mut impl GenericClient,
    now: &str,
    start: Option<&str>,
    end: Option<&str>,
) -> Result<(String, String), TimeTrackingError> {
    let Some((start, end)) = start.zip(end) else {
        return Err(TimeTrackingError::Invalid(PERIOD_ERROR));
    };
    if start.len() > 40 || end.len() > 40 {
        return Err(TimeTrackingError::Invalid(PERIOD_ERROR));
    }
    let row = db
        .query_opt(
            "WITH period AS (SELECT
              CASE WHEN $1~$4 AND pg_input_is_valid($1,'timestamp with time zone') THEN $1::text::timestamptz END AS lo,
              CASE WHEN $2~$4 AND pg_input_is_valid($2,'timestamp with time zone') THEN $2::text::timestamptz END AS hi)
             SELECT to_char(lo AT TIME ZONE 'UTC',$5),to_char(hi AT TIME ZONE 'UTC',$5) FROM period
             WHERE lo<=hi AND hi<=$3::text::timestamptz",
            &[&start, &end, &now, &INSTANT_PATTERN, &DATE_FORMAT],
        )?
        .ok_or(TimeTrackingError::Invalid(PERIOD_ERROR))?;
    Ok((row.get(0), row.get(1)))
}

const SUMMARY_FIELDS: &str = r#"floor(coalesce(sum(extract(epoch FROM (t.ended_at-t.started_at))),0))::bigint,
    to_char(max(t.started_at) FILTER (WHERE t.ended_at IS NULL) AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
    (array_agg(t.id) FILTER (WHERE t.ended_at IS NULL))[1]"#;

fn summary_cell(row: Row) -> TypedCell {
    TypedCell {
        column_id: row.get(0),
        item_id: row.get(1),
        revision: row.get(2),
        value: CellValue::TimeTracking(TimeTrackingValue {
            completed_seconds: row.get(3),
            running_since: row.get(4),
            running_id: row.get(5),
        }),
        stored_revision: None,
        created: false,
    }
}

pub(super) fn append_values(
    db: &mut impl GenericClient,
    row_scope: &str,
    row_params: &[&(dyn ToSql + Sync)],
    cells: &mut Vec<TypedCell>,
) -> Result<(), postgres::Error> {
    let rows = db.query(
        &format!("SELECT c.id,i.id,i.revision,{SUMMARY_FIELDS}
          FROM board_columns c JOIN board_items i ON i.board_id=c.board_id
          JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
          LEFT JOIN time_tracking_sessions t ON (t.board_id,t.item_id,t.column_id)=(i.board_id,i.id,c.id)
          WHERE c.board_id=$1 AND c.kind='time_tracking' AND c.state=0 AND {row_scope}
          GROUP BY c.id,i.id,i.revision"),
        row_params,
    )?;
    cells.extend(rows.into_iter().map(summary_cell));
    Ok(())
}

/// The caller owns board authorization. All durable effects use its transaction and the item row lock.
pub fn change_time_session(
    tx: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    column: Uuid,
    actor_id: Uuid,
    actor_name: &str,
    input: &ChangeTimeSession,
) -> Result<TypedCell, TimeTrackingError> {
    if input.session_id.is_nil() {
        return Err(TimeTrackingError::Invalid("Choose a session."));
    }
    let now: String = tx
        .query_one(
            "SELECT to_char(clock_timestamp() AT TIME ZONE 'UTC',$1)",
            &[&DATE_FORMAT],
        )?
        .get(0);
    let period = match input.action {
        TimeSessionAction::Add | TimeSessionAction::Edit => Some(manual_period(
            tx,
            &now,
            input.start.as_deref(),
            input.end.as_deref(),
        )?),
        _ => None,
    };
    let title = require_column(tx, board, column)?;
    let mut revision = require_item(tx, board, item, true)?;
    let board = board.as_uuid();
    let item = item.as_uuid();
    let session = input.session_id;
    let existing = tx
        .query_opt(
            &format!(
                "SELECT {SESSION_FIELDS} FROM time_tracking_sessions
         WHERE board_id=$1 AND item_id=$2 AND column_id=$3 AND id=$4"
            ),
            &[&board, &item, &column, &session],
        )?
        .map(session_from_row);

    let changed = match input.action {
        TimeSessionAction::Start | TimeSessionAction::Add => {
            if let Some(existing) = existing {
                let same_period = period.as_ref().is_some_and(|(start, end)| {
                    existing.started_at == *start && existing.ended_at.as_ref() == Some(end)
                });
                if existing.actor_id != actor_id
                    || (input.action != TimeSessionAction::Start && !same_period)
                {
                    return Err(TimeTrackingError::Conflict(
                        "This session identifier is already in use.",
                    ));
                }
                false
            } else {
                if input.action == TimeSessionAction::Start && tx.query_opt(
                    "SELECT id FROM time_tracking_sessions WHERE board_id=$1 AND item_id=$2 AND column_id=$3 AND ended_at IS NULL",
                    &[&board, &item, &column],
                )?.is_some() {
                    return Err(TimeTrackingError::Conflict("The timer is already running. Refresh to see it."));
                }
                let (start, end) = period
                    .as_ref()
                    .map_or((now.as_str(), None), |(start, end)| {
                        (start.as_str(), Some(end.as_str()))
                    });
                let inserted = tx.execute(
                    "INSERT INTO time_tracking_sessions(id,board_id,item_id,column_id,actor_id,started_at,ended_at,edited)
                     VALUES($1,$2,$3,$4,$5,$6::text::timestamptz,$7::text::timestamptz,$8)
                     ON CONFLICT(id) DO NOTHING",
                    &[&session,&board,&item,&column,&actor_id,&start,&end,&period.is_some()],
                )?;
                if inserted == 0 {
                    return Err(TimeTrackingError::Conflict(
                        "This session identifier is already in use.",
                    ));
                }
                true
            }
        }
        TimeSessionAction::Stop => {
            let session = existing.ok_or(TimeTrackingError::Missing(
                "The running session is unavailable.",
            ))?;
            if session.ended_at.is_some() {
                false
            } else {
                tx.execute(
                    "UPDATE time_tracking_sessions SET ended_at=greatest(started_at,$2::text::timestamptz),
                     revision=revision+1 WHERE id=$1",
                    &[&session.id,&now],
                )?;
                true
            }
        }
        TimeSessionAction::Remove if existing.is_none() => false,
        TimeSessionAction::Edit | TimeSessionAction::Remove => {
            let session = existing
                .filter(|session| {
                    session.revision == input.expected_revision && session.ended_at.is_some()
                })
                .ok_or(TimeTrackingError::Conflict(SESSION_CONFLICT))?;
            if let Some((start, end)) = &period {
                tx.execute(
                    "UPDATE time_tracking_sessions SET started_at=$2::text::timestamptz,ended_at=$3::text::timestamptz,
                     edited=true,revision=revision+1 WHERE id=$1",
                    &[&session.id,start,end],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM time_tracking_sessions WHERE id=$1",
                    &[&session.id],
                )?;
            }
            true
        }
    };

    if changed {
        revision = tx.query_one("UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2 RETURNING revision", &[&board,&item])?.get(0);
        tx.execute(
            "INSERT INTO item_field_revisions(board_id,item_id,field,revision) VALUES($1,$2,$3,$4)
         ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision",
            &[&board, &item, &format!("cell:{column}"), &revision],
        )?;
        tx.execute(
            "INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,occurred_at,field,before_value,after_value,column_id)
             VALUES($1,$2,$3,$4,$5,$6::text::timestamptz,$7,'',$8,$9)",
            &[&board,&item,&revision,&actor_id,&actor_name,&now,&title,&input.action.description(),&column],
        )?;
    }
    let row = tx.query_one(
        &format!(
            "SELECT $3::uuid,$2::uuid,$4::bigint,{SUMMARY_FIELDS}
          FROM time_tracking_sessions t WHERE t.board_id=$1 AND t.item_id=$2 AND t.column_id=$3"
        ),
        &[&board, &item, &column, &revision],
    )?;
    Ok(summary_cell(row))
}
