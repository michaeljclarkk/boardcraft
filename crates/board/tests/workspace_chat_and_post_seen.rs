use boardcraft_board::store;
use boardcraft_board::store::conversations::receipts::{self, ReceiptError};
use boardcraft_board::workspace_chat::{self, ChatMessage, LatestMessage, WorkspaceChatError};
use boardcraft_board::{Board, BoardId, ItemId};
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
        let schema = format!("workspace_chat_receipts_{}", Uuid::new_v4().simple());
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
            include_str!("../../boardcraft-server/migrations/0001_private_board_access.sql"),
            include_str!("../../boardcraft-server/migrations/0002_navigation.sql"),
            include_str!("../../boardcraft-server/migrations/0014_workspace_chats.sql"),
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

fn workspace(db: &mut Client, creator: Uuid, name: &str, position: i32) -> Uuid {
    let id = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,$3,$4,true,true)",
        &[&id, &creator, &name, &position],
    )
    .unwrap();
    id
}

fn send(
    db: &mut Client,
    workspace_id: Uuid,
    id: Uuid,
    author_id: Uuid,
    text: &str,
) -> Result<ChatMessage, WorkspaceChatError> {
    let mut tx = db.transaction().unwrap();
    workspace_chat::lock_message_identity(&mut tx, id).unwrap();
    match workspace_chat::send_message(&mut tx, workspace_id, id, author_id, text) {
        Ok(message) => {
            tx.commit().unwrap();
            Ok(message)
        }
        Err(error) => {
            tx.rollback().unwrap();
            Err(error)
        }
    }
}

#[test]
fn workspace_chat_replays_conflicts_tombstones_and_pages() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = account(&mut db, "chat-owner", "owner");
    let member = account(&mut db, "chat-member", "member");
    let workspace_a = workspace(&mut db, owner, "Shared chat", 0);
    let workspace_b = workspace(&mut db, owner, "Other chat", 1);

    let first_id = Uuid::new_v4();
    let first = send(&mut db, workspace_a, first_id, member, "Hello team").unwrap();
    assert_eq!(first.id, first_id);
    assert_eq!(first.workspace_id, workspace_a);
    assert_eq!(first.sequence, 1);
    assert_eq!(first.author_id, member);
    assert_eq!(first.author_name, "chat-member");
    assert_eq!(first.body, "Hello team");
    assert_eq!(first.deleted_at, None);
    let stored: String = db
        .query_one(
            r#"SELECT to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
               FROM workspace_chat_messages WHERE id=$1"#,
            &[&first_id],
        )
        .unwrap()
        .get(0);
    assert_eq!(first.created_at, stored);

    // Same identity, workspace, author and content replays the accepted row.
    assert_eq!(
        send(&mut db, workspace_a, first_id, member, "Hello team").unwrap(),
        first
    );
    assert!(matches!(
        send(&mut db, workspace_a, first_id, member, "Changed"),
        Err(WorkspaceChatError::Conflict)
    ));
    assert!(matches!(
        send(&mut db, workspace_a, first_id, owner, "Hello team"),
        Err(WorkspaceChatError::Conflict)
    ));
    assert!(matches!(
        send(&mut db, workspace_b, first_id, member, "Hello team"),
        Err(WorkspaceChatError::Conflict)
    ));

    let mut tx = db.transaction().unwrap();
    assert_eq!(
        workspace_chat::message_author(&mut tx, workspace_a, first_id).unwrap(),
        Some(member)
    );
    assert_eq!(
        workspace_chat::message_author(&mut tx, workspace_b, first_id).unwrap(),
        None
    );
    tx.commit().unwrap();

    // A rolled back send leaves no message and no sequence gap.
    let mut tx = db.transaction().unwrap();
    let rolled =
        workspace_chat::send_message(&mut tx, workspace_a, Uuid::new_v4(), member, "Rolled back")
            .unwrap();
    assert_eq!(rolled.sequence, 2);
    tx.rollback().unwrap();
    let count: i64 = db
        .query_one(
            "SELECT count(*) FROM workspace_chat_messages WHERE workspace_id=$1",
            &[&workspace_a],
        )
        .unwrap()
        .get(0);
    assert_eq!(count, 1);

    // Deletion is an idempotent tombstone; an accepted retry does not revive it.
    let mut tx = db.transaction().unwrap();
    let tomb = workspace_chat::soft_delete_message(&mut tx, workspace_a, first_id).unwrap();
    tx.commit().unwrap();
    assert_eq!(tomb.body, "");
    assert!(tomb.deleted_at.is_some());
    let mut tx = db.transaction().unwrap();
    let again = workspace_chat::soft_delete_message(&mut tx, workspace_a, first_id).unwrap();
    tx.commit().unwrap();
    assert_eq!(again, tomb);
    assert_eq!(
        send(&mut db, workspace_a, first_id, member, "Hello team").unwrap(),
        tomb
    );

    let second_id = Uuid::new_v4();
    let second = send(&mut db, workspace_a, second_id, owner, "Second").unwrap();
    assert_eq!(second.sequence, 2);
    let mut tx = db.transaction().unwrap();
    workspace_chat::soft_delete_message(&mut tx, workspace_a, second_id).unwrap();
    tx.rollback().unwrap();
    let unchanged = db
        .query_one(
            "SELECT body,deleted_at IS NOT NULL FROM workspace_chat_messages WHERE id=$1",
            &[&second_id],
        )
        .unwrap();
    assert_eq!(unchanged.get::<_, String>(0), "Second");
    assert!(!unchanged.get::<_, bool>(1));

    for sequence in 3..=7 {
        let sent = send(
            &mut db,
            workspace_a,
            Uuid::new_v4(),
            member,
            &format!("Message {sequence}"),
        )
        .unwrap();
        assert_eq!(sent.sequence, sequence);
    }

    let mut tx = db.transaction().unwrap();
    let newest = workspace_chat::message_page(&mut tx, workspace_a, None, 3).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        newest
            .messages
            .iter()
            .map(|message| message.sequence)
            .collect::<Vec<_>>(),
        [5, 6, 7]
    );
    assert!(newest.has_more);
    assert_eq!(newest.next_before_sequence, Some(5));

    let mut tx = db.transaction().unwrap();
    let older = workspace_chat::message_page(&mut tx, workspace_a, Some(5), 3).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        older
            .messages
            .iter()
            .map(|message| message.sequence)
            .collect::<Vec<_>>(),
        [2, 3, 4]
    );
    assert!(older.has_more);
    assert_eq!(older.next_before_sequence, Some(2));

    let mut tx = db.transaction().unwrap();
    let oldest = workspace_chat::message_page(&mut tx, workspace_a, Some(2), 3).unwrap();
    tx.commit().unwrap();
    assert_eq!(oldest.messages.len(), 1);
    assert_eq!(oldest.messages[0].sequence, 1);
    assert_eq!(oldest.messages[0].body, "");
    assert!(oldest.messages[0].deleted_at.is_some());
    assert!(!oldest.has_more);
    assert_eq!(oldest.next_before_sequence, None);

    let mut tx = db.transaction().unwrap();
    let latest = workspace_chat::latest_messages(&mut tx, &[workspace_a, workspace_b]).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        latest,
        vec![LatestMessage {
            workspace_id: workspace_a,
            text: "Message 7".into(),
            created_at: newest.messages[2].created_at.clone(),
        }]
    );

    let mut tx = db.transaction().unwrap();
    workspace_chat::soft_delete_message(&mut tx, workspace_a, newest.messages[2].id).unwrap();
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let latest = workspace_chat::latest_messages(&mut tx, &[workspace_a]).unwrap();
    tx.commit().unwrap();
    assert_eq!(latest[0].text, "Message 6");

    // Latest-message text is projected to 160 characters by the board read.
    let long_text = "é".repeat(170);
    let long_message = send(&mut db, workspace_b, Uuid::new_v4(), owner, &long_text).unwrap();
    let mut tx = db.transaction().unwrap();
    let latest = workspace_chat::latest_messages(&mut tx, &[workspace_b]).unwrap();
    tx.commit().unwrap();
    assert_eq!(latest.len(), 1);
    assert_eq!(latest[0].workspace_id, workspace_b);
    assert_eq!(latest[0].text, "é".repeat(160));
    assert_eq!(latest[0].created_at, long_message.created_at);
}

#[test]
fn post_seen_validates_availability_marks_idempotently_and_pages() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = account(&mut db, "seen-owner", "owner");
    let member = account(&mut db, "seen-member", "member");
    let other = account(&mut db, "seen-other", "member");
    let board_id = BoardId::new(Uuid::new_v4()).unwrap();
    let item_id = ItemId::new(Uuid::new_v4()).unwrap();
    let mut seed = Board::new(board_id);
    seed.add_item(item_id, "Item").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let post_id = Uuid::new_v4();
    db.execute(
        "INSERT INTO item_updates(id,board_id,item_id,author_id,body) VALUES($1,$2,$3,$4,'Update')",
        &[&post_id, &board_id.as_uuid(), &item_id.as_uuid(), &owner],
    )
    .unwrap();

    let mut tx = db.transaction().unwrap();
    let empty = receipts::post_seen(
        &mut tx,
        board_id,
        item_id.as_uuid(),
        post_id,
        member,
        0,
        false,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(empty.count, 0);
    assert!(empty.readers.is_empty());
    assert!(!empty.has_more);

    // A rolled back mark leaves no receipt.
    let mut tx = db.transaction().unwrap();
    let rolled = receipts::post_seen(
        &mut tx,
        board_id,
        item_id.as_uuid(),
        post_id,
        member,
        0,
        true,
    )
    .unwrap();
    assert_eq!(rolled.count, 1);
    tx.rollback().unwrap();
    let count: i32 = db
        .query_one(
            "SELECT count(*)::int FROM item_update_seen WHERE post_id=$1",
            &[&post_id],
        )
        .unwrap()
        .get(0);
    assert_eq!(count, 0);

    let mut tx = db.transaction().unwrap();
    let marked = receipts::post_seen(
        &mut tx,
        board_id,
        item_id.as_uuid(),
        post_id,
        member,
        0,
        true,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(marked.count, 1);
    assert_eq!(marked.readers.len(), 1);
    assert_eq!(marked.readers[0].person_id, member);
    assert_eq!(marked.readers[0].display_name, "seen-member");
    let stored: String = db
        .query_one(
            r#"SELECT to_char(seen_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
               FROM item_update_seen WHERE post_id=$1 AND person_id=$2"#,
            &[&post_id, &member],
        )
        .unwrap()
        .get(0);
    assert_eq!(marked.readers[0].seen_at, stored);

    // Marking the same person again does not move or duplicate the receipt.
    for _ in 0..2 {
        let mut tx = db.transaction().unwrap();
        let again = receipts::post_seen(
            &mut tx,
            board_id,
            item_id.as_uuid(),
            post_id,
            member,
            0,
            true,
        )
        .unwrap();
        tx.commit().unwrap();
        assert_eq!(again.count, 1);
        assert_eq!(again.readers, marked.readers);
    }

    let mut tx = db.transaction().unwrap();
    let two = receipts::post_seen(
        &mut tx,
        board_id,
        item_id.as_uuid(),
        post_id,
        other,
        0,
        true,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(two.count, 2);
    assert_eq!(two.readers.len(), 2);

    db.execute(
        "UPDATE item_update_seen SET seen_at='2026-01-01T00:00:02Z'
         WHERE post_id=$1 AND person_id=$2",
        &[&post_id, &member],
    )
    .unwrap();
    db.execute(
        "UPDATE item_update_seen SET seen_at='2026-01-01T00:00:01Z'
         WHERE post_id=$1 AND person_id=$2",
        &[&post_id, &other],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let ordered = receipts::post_seen(
        &mut tx,
        board_id,
        item_id.as_uuid(),
        post_id,
        member,
        0,
        false,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(
        ordered
            .readers
            .iter()
            .map(|reader| reader.person_id)
            .collect::<Vec<_>>(),
        [other, member]
    );

    // Readers page by 50 with an exact count and has_more.
    let post_two = Uuid::new_v4();
    db.execute(
        "INSERT INTO item_updates(id,board_id,item_id,author_id,body) VALUES($1,$2,$3,$4,'Many')",
        &[&post_two, &board_id.as_uuid(), &item_id.as_uuid(), &owner],
    )
    .unwrap();
    let readers: Vec<Uuid> = (0..52)
        .map(|n| account(&mut db, &format!("reader-{n:02}"), "member"))
        .collect();
    for (n, reader) in readers.iter().enumerate() {
        db.execute(
            "INSERT INTO item_update_seen(post_id,person_id,seen_at)
             VALUES($1,$2,timestamptz '2026-01-01 00:00:00+00' + make_interval(secs => $3::double precision))",
            &[&post_two, reader, &(n as f64)],
        )
        .unwrap();
    }
    let mut tx = db.transaction().unwrap();
    let first_page = receipts::post_seen(
        &mut tx,
        board_id,
        item_id.as_uuid(),
        post_two,
        member,
        0,
        false,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(first_page.count, 52);
    assert_eq!(first_page.readers.len(), 50);
    assert!(first_page.has_more);
    assert_eq!(first_page.readers[0].person_id, readers[0]);
    assert_eq!(first_page.readers[49].person_id, readers[49]);
    let mut tx = db.transaction().unwrap();
    let second_page = receipts::post_seen(
        &mut tx,
        board_id,
        item_id.as_uuid(),
        post_two,
        member,
        50,
        false,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(second_page.count, 52);
    assert_eq!(second_page.readers.len(), 2);
    assert!(!second_page.has_more);
    assert_eq!(second_page.readers[0].person_id, readers[50]);
    assert_eq!(second_page.readers[1].person_id, readers[51]);

    // A missing or deleted post and an inactive item or group are unavailable.
    let unavailable = |db: &mut Client, post: Uuid| {
        let mut tx = db.transaction().unwrap();
        let result =
            receipts::post_seen(&mut tx, board_id, item_id.as_uuid(), post, member, 0, false);
        tx.rollback().unwrap();
        matches!(result, Err(ReceiptError::Missing))
    };
    assert!(unavailable(&mut db, Uuid::new_v4()));
    db.execute(
        "UPDATE item_updates SET deleted=true WHERE id=$1",
        &[&post_id],
    )
    .unwrap();
    assert!(unavailable(&mut db, post_id));
    db.execute(
        "UPDATE item_updates SET deleted=false WHERE id=$1",
        &[&post_id],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET state=1 WHERE board_id=$1 AND id=$2",
        &[&board_id.as_uuid(), &item_id.as_uuid()],
    )
    .unwrap();
    assert!(unavailable(&mut db, post_id));
    db.execute(
        "UPDATE board_items SET state=0 WHERE board_id=$1 AND id=$2",
        &[&board_id.as_uuid(), &item_id.as_uuid()],
    )
    .unwrap();
    db.execute(
        "UPDATE board_groups SET active=false WHERE board_id=$1 AND id='main'",
        &[&board_id.as_uuid()],
    )
    .unwrap();
    assert!(unavailable(&mut db, post_id));
    db.execute(
        "UPDATE board_groups SET active=true WHERE board_id=$1 AND id='main'",
        &[&board_id.as_uuid()],
    )
    .unwrap();

    // A live child post requires its parent item and parent group to be active.
    let child = Uuid::new_v4();
    let child_post = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_items(board_id,id,title,position,parent_item_id,state)
         VALUES($1,$2,'Child',1,$3,0)",
        &[&board_id.as_uuid(), &child, &item_id.as_uuid()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_updates(id,board_id,item_id,author_id,body) VALUES($1,$2,$3,$4,'Child update')",
        &[&child_post, &board_id.as_uuid(), &child, &owner],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        receipts::post_seen(&mut tx, board_id, child, child_post, member, 0, false)
            .unwrap()
            .count,
        0
    );
    tx.rollback().unwrap();
    db.execute(
        "UPDATE board_items SET state=1 WHERE board_id=$1 AND id=$2",
        &[&board_id.as_uuid(), &item_id.as_uuid()],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        receipts::post_seen(&mut tx, board_id, child, child_post, member, 0, false),
        Err(ReceiptError::Missing)
    ));
    tx.rollback().unwrap();
}
