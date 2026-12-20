use boardcraft_board::pal;
use boardcraft_board::store;
use boardcraft_board::{Board, BoardId, ItemId, history};
use postgres::{Client, Config, NoTls};
use uuid::Uuid;

fn test_config() -> Config {
    let url = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
        .expect("BOARDCRAFT_TEST_DATABASE_URL must name a disposable boardcraft test database");
    let config: Config = url.parse().expect("invalid PostgreSQL connection settings");
    assert_eq!(config.get_dbname(), Some("boardcraft_test"));
    config
}

struct Fixture {
    config: Config,
    schema: String,
}

impl Fixture {
    fn new() -> Self {
        let base = test_config();
        let schema = format!("pal_undo_receipts_{}", Uuid::new_v4().simple());
        let mut public = base.connect(NoTls).unwrap();
        public
            .batch_execute(&format!("CREATE SCHEMA {schema}"))
            .unwrap();
        let mut config = base;
        config.options(&format!("-c search_path={schema}"));
        let mut db = config.connect(NoTls).unwrap();
        store::migrate(&mut db).unwrap();
        for migration in [
            include_str!("../../account/migrations/0001_account_session.sql"),
            include_str!("../../account/migrations/0002_owner.sql"),
            include_str!("../../boardcraft-server/migrations/0012_pal_turns.sql"),
        ] {
            db.batch_execute(migration).unwrap();
        }
        Self { config, schema }
    }

    fn client(&self) -> Client {
        self.config.connect(NoTls).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(mut db) = test_config().connect(NoTls) {
            let _ = db.batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema));
        }
    }
}

fn account(db: &mut Client, username: &str, role: &str) -> Uuid {
    let id = Uuid::new_v4();
    db.execute(
        "INSERT INTO accounts(id,username,email,role,active) VALUES($1,$2,$3,$4,true)",
        &[
            &id,
            &username,
            &format!("{username}-{}@example.test", id.simple()),
            &role,
        ],
    )
    .unwrap();
    id
}

struct PalRename {
    activity_id: Uuid,
    tool_receipt_id: Uuid,
    revision: i64,
}

#[allow(clippy::too_many_arguments)]
fn pal_rename(
    db: &mut Client,
    board: BoardId,
    item: ItemId,
    expected_revision: i64,
    owner: Uuid,
    _execution: Uuid,
    chat: Uuid,
    turn: Uuid,
    draft: &str,
) -> PalRename {
    let mut tx = db.transaction().unwrap();
    let tool = pal::record_message(&mut tx, chat, turn, "tool", "Rename").unwrap();
    let outcome = history::rename_item(
        &mut tx,
        board,
        item,
        expected_revision,
        draft,
        owner,
        "pal-owner",
        history::RenameAutomation::Apply,
    )
    .unwrap();
    assert!(
        history::record_pal_change(&mut tx, tool, owner, board, item, outcome.revision, "name",)
            .unwrap()
    );
    let activity_id: Uuid = tx
        .query_one(
            "SELECT id FROM item_activity
             WHERE board_id=$1 AND item_id=$2 AND revision=$3 AND field='name'",
            &[&board.as_uuid(), &item.as_uuid(), &outcome.revision],
        )
        .unwrap()
        .get(0);
    tx.commit().unwrap();
    PalRename {
        activity_id,
        tool_receipt_id: tool,
        revision: outcome.revision,
    }
}

fn seed(db: &mut Client) -> (BoardId, ItemId, Uuid, Uuid, Uuid, Uuid) {
    let owner = account(db, "pal-owner", "owner");
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let item = ItemId::new(Uuid::new_v4()).unwrap();
    let mut seed = Board::new(board);
    seed.add_item(item, "Ink").unwrap();
    store::create_board(db, &seed).unwrap();
    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();
    let execution = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    pal::start_turn(&mut tx, owner, chat, turn, "", "Rename Ink").unwrap();
    assert_eq!(
        pal::claim_turn(&mut tx, turn, execution).unwrap(),
        Some(chat)
    );
    tx.commit().unwrap();
    (board, item, owner, chat, turn, execution)
}

#[test]
fn pal_undo_receipt_reads_owned_state_and_marks_the_undo_activity() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let (board, item, owner, chat, turn, execution) = seed(&mut db);
    let intruder = account(&mut db, "pal-intruder", "owner");
    let renamed = pal_rename(
        &mut db, board, item, 1, owner, execution, chat, turn, "From Pal",
    );

    let mut tx = db.transaction().unwrap();
    let receipt = pal::undo_receipt(&mut tx, renamed.activity_id, owner, board)
        .unwrap()
        .unwrap();
    assert_eq!(receipt.item_id, item.as_uuid());
    assert_eq!(receipt.revision, renamed.revision);
    assert_eq!(receipt.before_value, "Ink");
    assert_eq!(receipt.after_value, "From Pal");
    assert_eq!(receipt.undone_by, None);
    assert_eq!(receipt.owner_name, "pal-owner");
    assert_eq!(receipt.turn_state, "running");
    assert_eq!(receipt.tool_receipt_id, renamed.tool_receipt_id);
    assert!(
        pal::undo_receipt(&mut tx, renamed.activity_id, intruder, board)
            .unwrap()
            .is_none()
    );
    let other_board = BoardId::new(Uuid::new_v4()).unwrap();
    assert!(
        pal::undo_receipt(&mut tx, renamed.activity_id, owner, other_board)
            .unwrap()
            .is_none()
    );
    assert!(
        pal::undo_receipt(&mut tx, Uuid::new_v4(), owner, board)
            .unwrap()
            .is_none()
    );
    tx.commit().unwrap();

    // A running turn is not undoable until it completes.
    assert_eq!(receipt.turn_state, "running");
    let mut tx = db.transaction().unwrap();
    pal::complete_turn(&mut tx, turn, execution, chat, "Done").unwrap();
    tx.commit().unwrap();

    let mut tx = db.transaction().unwrap();
    let receipt = pal::undo_receipt(&mut tx, renamed.activity_id, owner, board)
        .unwrap()
        .unwrap();
    assert_eq!(receipt.turn_state, "completed");
    assert!(
        !pal::undo_conflict(&mut tx, board, receipt.tool_receipt_id, renamed.activity_id).unwrap()
    );
    assert_eq!(
        pal::undo_current_title(&mut tx, board, item.as_uuid())
            .unwrap()
            .as_deref(),
        Some("From Pal")
    );
    pal::lock_undo_board(&mut tx, board).unwrap();

    // Rolling back the rename and receipt marker leaves both untouched.
    let outcome = history::rename_item(
        &mut tx,
        board,
        item,
        renamed.revision,
        "Ink",
        owner,
        "pal-owner",
        history::RenameAutomation::Apply,
    )
    .unwrap();
    assert!(outcome.changed);
    assert_eq!(outcome.previous_title, "From Pal");
    pal::mark_undone(
        &mut tx,
        renamed.activity_id,
        board,
        item.as_uuid(),
        outcome.revision,
    )
    .unwrap();
    tx.rollback().unwrap();

    let mut tx = db.transaction().unwrap();
    let receipt = pal::undo_receipt(&mut tx, renamed.activity_id, owner, board)
        .unwrap()
        .unwrap();
    assert_eq!(receipt.undone_by, None);
    assert_eq!(
        pal::undo_current_title(&mut tx, board, item.as_uuid())
            .unwrap()
            .as_deref(),
        Some("From Pal")
    );
    tx.commit().unwrap();

    // Commit the undo rename, mark the receipt and verify the idempotent read.
    let mut tx = db.transaction().unwrap();
    let outcome = history::rename_item(
        &mut tx,
        board,
        item,
        renamed.revision,
        "Ink",
        owner,
        "pal-owner",
        history::RenameAutomation::Apply,
    )
    .unwrap();
    assert!(outcome.changed);
    assert_eq!(outcome.previous_title, "From Pal");
    assert_eq!(outcome.revision, renamed.revision + 1);
    pal::mark_undone(
        &mut tx,
        renamed.activity_id,
        board,
        item.as_uuid(),
        outcome.revision,
    )
    .unwrap();
    tx.commit().unwrap();

    let mut tx = db.transaction().unwrap();
    let receipt = pal::undo_receipt(&mut tx, renamed.activity_id, owner, board)
        .unwrap()
        .unwrap();
    assert!(receipt.undone_by.is_some());
    assert_eq!(receipt.revision, renamed.revision);
    assert_eq!(receipt.before_value, "Ink");
    assert_eq!(receipt.after_value, "From Pal");
    assert_eq!(
        pal::undo_current_title(&mut tx, board, item.as_uuid())
            .unwrap()
            .as_deref(),
        Some("Ink")
    );
    tx.commit().unwrap();
}

#[test]
fn pal_undo_conflicts_cover_automations_competing_receipts_and_archived_items() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let (board, item, owner, chat, turn, execution) = seed(&mut db);
    let renamed = pal_rename(
        &mut db, board, item, 1, owner, execution, chat, turn, "From Pal",
    );
    let mut tx = db.transaction().unwrap();
    pal::complete_turn(&mut tx, turn, execution, chat, "Done").unwrap();
    tx.commit().unwrap();

    let mut tx = db.transaction().unwrap();
    assert!(
        !pal::undo_conflict(&mut tx, board, renamed.tool_receipt_id, renamed.activity_id).unwrap()
    );
    tx.commit().unwrap();

    // A live automation blocks the undo; disabling it clears the conflict.
    let automation = Uuid::new_v4();
    db.execute(
        "INSERT INTO automations(id,board_id,name,trigger,action,enabled,created_by,definition)
         VALUES($1,$2,'Undo conflict','item_renamed','record',true,$3,'{}'::jsonb)",
        &[&automation, &board.as_uuid(), &owner],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        pal::undo_conflict(&mut tx, board, renamed.tool_receipt_id, renamed.activity_id).unwrap()
    );
    tx.execute(
        "UPDATE automations SET enabled=false WHERE id=$1",
        &[&automation],
    )
    .unwrap();
    assert!(
        !pal::undo_conflict(&mut tx, board, renamed.tool_receipt_id, renamed.activity_id).unwrap()
    );
    tx.commit().unwrap();

    // Another receipt of the same tool call is a conflict; removing it clears it.
    let competing_activity = Uuid::new_v4();
    db.execute(
        "INSERT INTO item_activity(id,board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value)
         VALUES($1,$2,$3,99,$4,'pal-owner','name','A','B')",
        &[
            &competing_activity,
            &board.as_uuid(),
            &item.as_uuid(),
            &owner,
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO pal_activity_receipts(activity_id,turn_id,tool_receipt_id,owner_id)
         VALUES($1,$2,$3,$4)",
        &[&competing_activity, &turn, &renamed.tool_receipt_id, &owner],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        pal::undo_conflict(&mut tx, board, renamed.tool_receipt_id, renamed.activity_id).unwrap()
    );
    tx.execute(
        "DELETE FROM pal_activity_receipts WHERE activity_id=$1",
        &[&competing_activity],
    )
    .unwrap();
    assert!(
        !pal::undo_conflict(&mut tx, board, renamed.tool_receipt_id, renamed.activity_id).unwrap()
    );
    tx.rollback().unwrap();

    // The current title is only available while the item is live in an active group.
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        pal::undo_current_title(&mut tx, board, item.as_uuid())
            .unwrap()
            .as_deref(),
        Some("From Pal")
    );
    tx.execute(
        "UPDATE board_items SET state=1 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &item.as_uuid()],
    )
    .unwrap();
    assert_eq!(
        pal::undo_current_title(&mut tx, board, item.as_uuid()).unwrap(),
        None
    );
    tx.rollback().unwrap();
}
