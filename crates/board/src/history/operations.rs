use crate::{
    BoardId, ItemId, RenameError as TitleError, automation, interactive_title,
    store::{self, StoredItem},
};
use postgres::Transaction;
use uuid::Uuid;

/// Whether a changed title also runs rules triggered by the virtual Name column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameAutomation {
    Apply,
    Skip,
}

/// The accepted row after every requested rename effect has run.
#[derive(Clone)]
pub struct RenameOutcome {
    pub item: StoredItem,
    pub changed: bool,
    pub previous_title: String,
    /// Revision at which the title was accepted, before automatic effects advanced it.
    pub revision: i64,
}

#[derive(Debug)]
pub enum RenameError {
    Rejected(TitleError),
    Conflict { current: String, revision: i64 },
    AutomationRejected(String),
    Database(postgres::Error),
}

impl From<store::SaveError> for RenameError {
    fn from(error: store::SaveError) -> Self {
        match error {
            store::SaveError::Rejected(error) => Self::Rejected(error),
            store::SaveError::Conflict { current, revision } => {
                Self::Conflict { current, revision }
            }
            store::SaveError::Database(error) => Self::Database(error),
        }
    }
}

impl From<automation::EngineError> for RenameError {
    fn from(error: automation::EngineError) -> Self {
        match error {
            automation::EngineError::Rejected(message) => Self::AutomationRejected(message),
            automation::EngineError::Database(error) => Self::Database(error),
        }
    }
}

impl From<postgres::Error> for RenameError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

/// Rename one active item in the caller's transaction.
///
/// The caller owns the outer transaction, account/access checks and post-commit
/// publication. A changed title records activity before running matching rules.
/// `Skip` is for creation flows that emit `ItemCreated` after all initial values:
/// it changes the title and records history but does not run Name rules.
#[expect(
    clippy::too_many_arguments,
    reason = "Keep actor, revision and automation policy explicit at each rename"
)]
pub fn rename_item(
    tx: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    expected_revision: i64,
    draft: &str,
    actor: Uuid,
    actor_name: &str,
    automation_mode: RenameAutomation,
) -> Result<RenameOutcome, RenameError> {
    let title = interactive_title(draft).map_err(RenameError::Rejected)?;
    tx.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR SHARE",
        &[&board.as_uuid()],
    )?;
    let row = tx
        .query_opt(
            "SELECT i.title,i.revision,i.parent_item_id,
                    coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0)
             FROM board_items i JOIN board_groups g
             ON (g.board_id,g.id)=(i.board_id,i.group_id)
             WHERE i.board_id=$1 AND i.id=$2 AND g.active AND i.state=0
             FOR UPDATE OF i FOR SHARE OF g",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .ok_or(RenameError::Rejected(TitleError::MissingItem(item)))?;
    let previous_title: String = row.try_get(0)?;
    let revision: i64 = row.try_get(1)?;
    if !(1..=revision).contains(&expected_revision) {
        return Err(RenameError::Conflict {
            current: previous_title,
            revision,
        });
    }
    let mut saved = StoredItem {
        id: item,
        title: previous_title.clone(),
        revision,
        parent_item_id: row.try_get(2)?,
        update_count: u32::try_from(row.get::<_, i32>(3)).unwrap_or(0),
    };
    let changed = title != saved.title;
    if changed {
        let updated = tx.query_one(
            "UPDATE board_items SET title=$3, revision=revision+1
             WHERE board_id=$1 AND id=$2 RETURNING title,revision",
            &[&board.as_uuid(), &item.as_uuid(), &title],
        )?;
        saved.title = updated.try_get(0)?;
        saved.revision = updated.try_get(1)?;
        let revision = saved.revision;
        tx.execute(
            "INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value)
             VALUES ($1,$2,$3,$4,$5,'name',$6,$7)",
            &[
                &board.as_uuid(),
                &item.as_uuid(),
                &saved.revision,
                &actor,
                &actor_name,
                &previous_title,
                &saved.title,
            ],
        )?;
        if automation_mode == RenameAutomation::Apply {
            automation::apply(
                tx,
                board,
                item,
                automation::Event::renamed(actor, &previous_title, &saved.title),
            )?;
            saved = store::current_item(tx, board, item)?;
        }
        return Ok(RenameOutcome {
            item: saved,
            changed,
            previous_title,
            revision,
        });
    }
    Ok(RenameOutcome {
        item: saved,
        changed,
        previous_title,
        revision,
    })
}
