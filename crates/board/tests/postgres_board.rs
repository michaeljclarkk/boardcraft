use boardcraft_board::{Board, BoardId, ItemId, RenameError, automation, history, store};
use postgres::{Client, Config, NoTls, error::SqlState};
use uuid::Uuid;

fn test_config() -> Config {
    let url = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
        .expect("BOARDCRAFT_TEST_DATABASE_URL must name a disposable boardcraft test database");
    let config: Config = url.parse().expect("invalid PostgreSQL connection settings");
    assert!(
        config.get_dbname() == Some("boardcraft_test"),
        "expected explicit boardcraft_test database"
    );
    config
}

// Compare against the whole supported chain. Version 53 moved to account
// storage and is intentionally absent from newly upgraded board schemas.
fn assert_current_migrations(db: &mut postgres::Client) {
    let versions: Vec<i32> = db
        .query(
            "SELECT version FROM boardcraft_migrations WHERE version <> 53 ORDER BY version",
            &[],
        )
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(versions, (1..=92).filter(|&n| n != 53).collect::<Vec<_>>());
}
#[test]
fn conversations_preserve_retries_direct_replies_revision_conflicts_and_ownership() {
    use store::conversations::{
        self as posts, Change, ConversationError, PostAttachment, SavePost,
    };
    let config = test_config();
    let schema = format!("conversation_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute("CREATE TABLE accounts(id uuid PRIMARY KEY,username text NOT NULL,email text NOT NULL,role text NOT NULL,active boolean NOT NULL)").unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let item = ItemId::new(Uuid::new_v4()).unwrap();
    let author = Uuid::new_v4();
    let peer = Uuid::new_v4();
    let mut seed = Board::new(board);
    seed.add_item(item, "Conversation").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let mut tx = db.transaction().unwrap();
    tx.execute("INSERT INTO accounts(id,username,email,role,active) VALUES($1,'Conversation author','conversation-author@example.test','member',true),($2,'Conversation peer','conversation-peer@example.test','member',true)", &[&author, &peer]).unwrap();
    let assigned = Uuid::new_v4();
    tx.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position,width,legacy_field)
         VALUES($1,$2,'Assigned','people',1,160,'assigned')",
        &[&board.as_uuid(), &assigned],
    )
    .unwrap();
    tx.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,people,revision)
         VALUES($1,$2,$3,'people',$4,1)",
        &[
            &board.as_uuid(),
            &assigned,
            &item.as_uuid(),
            &vec![author.to_string(), peer.to_string()],
        ],
    )
    .unwrap();
    let mut input = SavePost {
        id: Uuid::new_v4(),
        parent_id: None,
        item_revision: 1,
        body: "First **update**".into(),
        body_format: "markdown".into(),
        attachments: vec![PostAttachment {
            id: Uuid::new_v4(),
            name: "atomic.txt".into(),
            content: b"Accepted with the update".to_vec(),
        }],
    };
    posts::save(&mut tx, board, item, author, false, &input).unwrap();
    posts::save(&mut tx, board, item, author, false, &input).unwrap();
    let accepted = posts::read(&mut tx, board, item, author, 0).unwrap();
    assert_eq!(accepted.posts[0].files.len(), 1);
    assert_eq!(accepted.posts[0].files[0].post_id, Some(input.id));
    let original_bytes = input.attachments[0].content.clone();
    input.attachments[0].content.push(b'!');
    assert!(matches!(
        posts::save(&mut tx, board, item, author, false, &input),
        Err(ConversationError::Conflict)
    ));
    input.attachments[0].content = original_bytes;
    assert_eq!(
        posts::read(&mut tx, board, item, author, 0)
            .unwrap()
            .item_revision,
        2
    );
    assert!(matches!(
        posts::save(&mut tx, board, item, peer, false, &input),
        Err(ConversationError::Forbidden)
    ));
    input.body = "Stale replacement".into();
    assert!(matches!(
        posts::save(&mut tx, board, item, author, false, &input),
        Err(ConversationError::Conflict)
    ));
    input.item_revision = 2;
    posts::save(&mut tx, board, item, author, false, &input).unwrap();
    let reply = SavePost {
        id: Uuid::new_v4(),
        parent_id: Some(input.id),
        item_revision: 1,
        body: String::new(),
        body_format: "markdown".into(),
        attachments: vec![PostAttachment {
            id: Uuid::new_v4(),
            name: "reply-only.txt".into(),
            content: b"Attachment-only reply".to_vec(),
        }],
    };
    posts::save(&mut tx, board, item, peer, false, &reply).unwrap();
    let deliveries: i64 = tx.query_one("SELECT count(*) FROM notification_deliveries WHERE item_id=$1 AND recipient_id=$2 AND kind='reply'", &[&item.as_uuid(), &author]).unwrap().get(0);
    assert_eq!(deliveries, 1);
    posts::save(&mut tx, board, item, peer, false, &reply).unwrap();
    let deliveries: i64 = tx.query_one("SELECT count(*) FROM notification_deliveries WHERE item_id=$1 AND recipient_id=$2 AND kind='reply'", &[&item.as_uuid(), &author]).unwrap().get(0);
    assert_eq!(deliveries, 1, "retry must not enqueue another reply notice");
    let accepted = posts::read(&mut tx, board, item, peer, 0).unwrap();
    let attached_reply = accepted
        .posts
        .iter()
        .find(|post| post.id == reply.id)
        .unwrap();
    assert!(attached_reply.body.contains("data-reference-attachment"));
    assert_eq!(attached_reply.files.len(), 1);
    assert!(matches!(
        posts::save(
            &mut tx,
            board,
            item,
            peer,
            false,
            &SavePost {
                id: Uuid::new_v4(),
                parent_id: Some(reply.id),
                item_revision: 4,
                body: "nested".into(),
                body_format: "markdown".into(),
                attachments: Vec::new(),
            }
        ),
        Err(ConversationError::Invalid)
    ));
    assert!(matches!(
        posts::change(
            &mut tx,
            board,
            item,
            peer,
            false,
            input.id,
            4,
            Change::Pin(true)
        ),
        Err(ConversationError::Forbidden)
    ));
    posts::change(
        &mut tx,
        board,
        item,
        author,
        false,
        input.id,
        4,
        Change::Pin(true),
    )
    .unwrap();
    posts::change(
        &mut tx,
        board,
        item,
        peer,
        false,
        input.id,
        5,
        Change::React {
            kind: "like".into(),
            value: true,
        },
    )
    .unwrap();
    posts::change(
        &mut tx,
        board,
        item,
        peer,
        false,
        input.id,
        6,
        Change::React {
            kind: "like".into(),
            value: true,
        },
    )
    .unwrap();
    let page = posts::read(&mut tx, board, item, peer, 0).unwrap();
    assert_eq!(
        (page.item_revision, page.total_count, page.posts.len()),
        (6, 1, 2)
    );
    assert!(page.posts[0].pinned && page.posts[0].edited);
    assert_eq!(page.posts[1].parent_id, Some(input.id));
    assert_eq!(
        (
            page.posts[0].reactions[0].count,
            page.posts[0].reactions[0].selected
        ),
        (1, true)
    );
    assert!(!posts::read(&mut tx, board, item, author, 0).unwrap().posts[0].reactions[0].selected);
    assert!(matches!(
        posts::read(&mut tx, board, item, author, 1),
        Err(ConversationError::Invalid)
    ));
    let recipients: Vec<(String, Uuid)> = tx
        .query(
            "SELECT kind,recipient_id FROM notification_deliveries WHERE item_id=$1 ORDER BY kind",
            &[&item.as_uuid()],
        )
        .unwrap()
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    assert_eq!(
        recipients,
        vec![
            ("owned_item_update".into(), peer),
            ("reaction".into(), author),
            ("reply".into(), author),
        ]
    );
    // A delete, its replies and reactions share the item's transaction.
    posts::change(
        &mut tx,
        board,
        item,
        peer,
        true,
        input.id,
        6,
        Change::Delete,
    )
    .unwrap();
    assert!(
        posts::read(&mut tx, board, item, author, 0)
            .unwrap()
            .posts
            .is_empty()
    );
    assert!(matches!(
        posts::save(&mut tx, board, item, author, false, &input),
        Err(ConversationError::Conflict)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        posts::read(&mut tx, board, item, author, 0)
            .unwrap()
            .item_revision,
        1
    );
    assert_eq!(
        posts::read(&mut tx, board, item, author, 0)
            .unwrap()
            .total_count,
        0
    );
    // Page roots independently of replies and keep a pinned old root on page zero.
    let first_root = Uuid::new_v4();
    for n in 0..101 {
        posts::save(
            &mut tx,
            board,
            item,
            author,
            false,
            &SavePost {
                id: if n == 0 { first_root } else { Uuid::new_v4() },
                parent_id: None,
                item_revision: 1,
                body: format!("Update {n}"),
                body_format: "markdown".into(),
                attachments: Vec::new(),
            },
        )
        .unwrap();
    }
    posts::change(
        &mut tx,
        board,
        item,
        author,
        false,
        first_root,
        102,
        Change::Pin(true),
    )
    .unwrap();
    posts::save(
        &mut tx,
        board,
        item,
        peer,
        false,
        &SavePost {
            id: Uuid::new_v4(),
            parent_id: Some(first_root),
            item_revision: 1,
            body: "Paged reply".into(),
            body_format: "markdown".into(),
            attachments: Vec::new(),
        },
    )
    .unwrap();
    let first_page = posts::read(&mut tx, board, item, author, 0).unwrap();
    assert_eq!(first_page.total_count, 101);
    assert_eq!(first_page.posts.len(), 101);
    assert!(first_page.has_more);
    assert_eq!(first_page.posts[0].id, first_root);
    assert_eq!(first_page.posts[1].parent_id, Some(first_root));
    let last_page = posts::read(&mut tx, board, item, author, 100).unwrap();
    assert_eq!(last_page.posts.len(), 1);
    assert!(!last_page.has_more);
    tx.rollback().unwrap();
    // Editing post content does not delete its associated attachments.
    let mut tx = db.transaction().unwrap();
    let media = Uuid::new_v4();
    let ordinary = Uuid::new_v4();
    let mut rich = SavePost {
        id: Uuid::new_v4(),
        parent_id: None,
        item_revision: 1,
        body: format!("<p>Retained text</p><a data-reference-attachment=\"{media}\">file</a>"),
        body_format: "editor".into(),
        attachments: vec![
            PostAttachment {
                id: media,
                name: "inline.txt".into(),
                content: b"Inline attachment".to_vec(),
            },
            PostAttachment {
                id: ordinary,
                name: "ordinary.txt".into(),
                content: b"Ordinary attachment".to_vec(),
            },
        ],
    };
    posts::save(&mut tx, board, item, author, false, &rich).unwrap();
    rich.attachments.clear();
    rich.body =
        format!("<p>Retained text changed</p><a data-reference-attachment=\"{media}\">file</a>");
    assert!(matches!(
        posts::save(&mut tx, board, item, author, false, &rich),
        Err(ConversationError::Conflict)
    ));
    assert_eq!(
        posts::read(&mut tx, board, item, author, 0).unwrap().posts[0]
            .files
            .len(),
        2
    );
    rich.item_revision = 2;
    posts::save(&mut tx, board, item, author, false, &rich).unwrap();
    rich.item_revision = 3;
    rich.body = "<p>Retained text</p>".into();
    posts::save(&mut tx, board, item, author, false, &rich).unwrap();
    let page = posts::read(&mut tx, board, item, author, 0).unwrap();
    assert_eq!(page.posts[0].files.len(), 2);
    assert!(page.posts[0].files.iter().any(|file| file.id == ordinary));
    assert_eq!(page.item_revision, 4);
    posts::save(&mut tx, board, item, author, false, &rich).unwrap();
    tx.rollback().unwrap();
    // One accepted post evaluates mention and creation rules in order, and a
    // canonical configured mention replaces the fallback receipt.
    let mut tx = db.transaction().unwrap();
    tx.execute("INSERT INTO accounts(id,username,email,role,active) VALUES($1,'Conversation author','conversation-author@example.test','member',true),($2,'Conversation peer','conversation-peer@example.test','member',true)", &[&author, &peer]).unwrap();
    let assigned_column = Uuid::new_v4();
    tx.execute("INSERT INTO board_columns(id,board_id,title,kind,position,legacy_field) VALUES($1,$2,'Assigned','people',1,'assigned')", &[&assigned_column,&board.as_uuid()]).unwrap();
    tx.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,people) VALUES($1,$2,$3,'people',1,$4)", &[&board.as_uuid(),&assigned_column,&item.as_uuid(),&vec![peer.to_string(),author.to_string()]]).unwrap();
    for (kind, title, message) in [
        (
            automation::TriggerKind::PersonMentioned,
            "You were mentioned",
            "You were mentioned in a local item update or reply.",
        ),
        (
            automation::TriggerKind::UpdatePosted,
            "Posted",
            "A new update",
        ),
        (
            automation::TriggerKind::ReplyPosted,
            "Reply",
            "New reply to an update",
        ),
        (
            automation::TriggerKind::ReactionAdded,
            "Reaction",
            "{actor.name} {reaction.type} {post.id} {post.url}",
        ),
    ] {
        let input = automation::SaveInput {
            id: format!("custom-{}", Uuid::new_v4().simple()),
            expected_revision: 0,
            name: title.into(),
            enabled: true,
            definition: automation::Definition {
                trigger: automation::Trigger {
                    kind,
                    column_id: None,
                    value: None,
                    previous_value: None,
                },
                conditions: Vec::new(),
                conditions_mode: automation::ConditionMode::All,
                action_groups: Vec::new(),
                actions: vec![automation::Action {
                    kind: automation::ActionKind::Notify,
                    column_id: None,
                    value: None,
                    person_ids: vec![peer.to_string()],
                    days: 0,
                    recipient: Some(if kind == automation::TriggerKind::PersonMentioned {
                        automation::Recipient::TriggerPeople
                    } else {
                        automation::Recipient::People
                    }),
                    title: Some(title.into()),
                    message: Some(message.into()),
                    date_basis: None,
                }],
            },
        };
        automation::save(&mut tx, board.as_uuid(), &input, author).unwrap();
    }
    let mut consequence = SavePost {
        id: Uuid::new_v4(),
        parent_id: None,
        item_revision: 1,
        body: format!(
            "<p>Mention <span data-type=\"\"mention\"\" data-id=\"\"{peer}\"\">@peer</span></p>"
        )
        .replace("\"\"", "\""),
        body_format: "html".into(),
        attachments: Vec::new(),
    };
    posts::save(&mut tx, board, item, author, false, &consequence).unwrap();
    posts::save(&mut tx, board, item, author, false, &consequence).unwrap();
    let counts = |tx: &mut postgres::Transaction<'_>| -> (i64, i64, i64) {
        let row = tx.query_one("SELECT (SELECT count(*) FROM automation_runs WHERE item_id=$1), (SELECT count(*) FROM notification_deliveries WHERE item_id=$1 AND kind='mention'), (SELECT count(*) FROM notification_deliveries WHERE item_id=$1 AND title='Posted')", &[&item.as_uuid()]).unwrap();
        (row.get(0), row.get(1), row.get(2))
    };
    assert_eq!(counts(&mut tx), (2, 1, 1));
    let owner_notices: i64 = tx.query_one("SELECT count(*) FROM notification_deliveries WHERE item_id=$1 AND recipient_id=$2 AND kind='owned_item_update'", &[&item.as_uuid(),&peer]).unwrap().get(0);
    assert_eq!(
        owner_notices, 1,
        "mapped assigned owner receives one notice across replay"
    );
    consequence.item_revision = 2;
    consequence.body = format!(
        "<p>Edited <span data-type=\"\"mention\"\" data-id=\"\"{peer}\"\">@peer</span></p>"
    )
    .replace("\"\"", "\"");
    posts::save(&mut tx, board, item, author, false, &consequence).unwrap();
    assert_eq!(counts(&mut tx), (2, 1, 1));
    let third = Uuid::new_v4();
    tx.execute("INSERT INTO accounts(id,username,email,role,active) VALUES($1,'Third','conversation-third@example.test','member',true)", &[&third]).unwrap();
    consequence.item_revision = 3;
    consequence.body = format!("<p><span data-type=\"\"mention\"\" data-id=\"\"{peer}\"\">@peer</span> <span data-type=\"\"mention\"\" data-id=\"\"{third}\"\">@third</span></p>").replace("\"\"", "\"");
    posts::save(&mut tx, board, item, author, false, &consequence).unwrap();
    assert_eq!(counts(&mut tx), (3, 2, 1));
    for (revision, kind, value, runs) in [
        (4, "like", true, 4),
        (5, "like", true, 4),
        (5, "heart", true, 5),
        (6, "heart", false, 5),
    ] {
        posts::change(
            &mut tx,
            board,
            item,
            peer,
            false,
            consequence.id,
            revision,
            Change::React {
                kind: kind.into(),
                value,
            },
        )
        .unwrap();
        assert_eq!(counts(&mut tx), (runs, 2, 1));
    }
    let message = format!(
        "Conversation peer heart {} /boards/{}/pulses/{}/updates/{}",
        consequence.id,
        board.as_uuid(),
        item.as_uuid(),
        consequence.id
    );
    assert!(tx.query_opt("SELECT 1 FROM notification_deliveries WHERE item_id=$1 AND title='Reaction' AND message=$2", &[&item.as_uuid(),&message]).unwrap().is_some());
    let reply = SavePost {
        id: Uuid::new_v4(),
        parent_id: Some(consequence.id),
        item_revision: 7,
        body: "A reply".into(),
        body_format: "markdown".into(),
        attachments: vec![],
    };
    for _ in 0..2 {
        posts::save(&mut tx, board, item, author, false, &reply).unwrap();
        assert_eq!(counts(&mut tx), (6, 2, 1));
    }
    tx.rollback().unwrap();
    // Pre-renderer source still supplies the one-for-one accepted-token baseline
    // when a now-unavailable team is retained by an explicit edit.
    let mut tx = db.transaction().unwrap();
    tx.execute("INSERT INTO accounts(id,username,email,role,active) VALUES($1,'Conversation author','conversation-author@example.test','member',true)", &[&author]).unwrap();
    tx.batch_execute("CREATE TABLE teams(id uuid PRIMARY KEY,name text NOT NULL,deleted boolean NOT NULL DEFAULT false);CREATE TABLE team_members(team_id uuid,account_id uuid)").unwrap();
    let legacy_id = Uuid::new_v4();
    let unavailable_team = format!("team:{}", Uuid::new_v4());
    let token = format!(
        "<span data-type=\"mention\" data-id=\"{unavailable_team}\" data-label=\"Former team\">@Former team</span>"
    );
    let prior = format!("<p>Before {token}</p>");
    tx.execute("INSERT INTO item_updates(id,board_id,item_id,author_id,body,body_format) VALUES($1,$2,$3,$4,$5,'html')", &[&legacy_id,&board.as_uuid(),&item.as_uuid(),&author,&prior]).unwrap();
    let mut retained = SavePost {
        id: legacy_id,
        parent_id: None,
        item_revision: 1,
        body: format!("<p>After {token}</p>"),
        body_format: "html".into(),
        attachments: Vec::new(),
    };
    posts::save(&mut tx, board, item, author, false, &retained).unwrap();
    let row = tx
        .query_one(
            "SELECT rendered_html FROM item_updates WHERE id=$1",
            &[&legacy_id],
        )
        .unwrap();
    assert!(row.get::<_, String>(0).contains("@Former team"));
    retained.item_revision = 2;
    retained.body = format!("<p>{token} {token}</p>");
    assert!(matches!(
        posts::save(&mut tx, board, item, author, false, &retained),
        Err(ConversationError::Content(
            posts::content::RenderError::MentionUnavailable
        ))
    ));
    tx.rollback().unwrap();
    db.batch_execute(&format!(
        "SET search_path TO public; DROP SCHEMA {schema} CASCADE"
    ))
    .unwrap();
}

#[test]
fn captured_item_activity_indexes_the_owned_archive_filters_and_pages_without_replaying_changes() {
    use serde_json::json;
    use store::conversations::activity;
    let config = test_config();
    let schema = format!("captured_activity_{}", Uuid::new_v4().simple());
    let path = std::env::temp_dir().join(format!(
        "boardcraft-captured-activity-{}.zip",
        Uuid::new_v4().simple()
    ));
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema};SET search_path TO {schema}"
    ))
    .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store::migrate(&mut db).unwrap();
        store::migrate(&mut db).unwrap();
        let board = BoardId::new(Uuid::new_v4()).unwrap();
        let item = ItemId::new(Uuid::new_v4()).unwrap();
        let mut seed = Board::new(board);
        seed.add_item(item, "Captured log").unwrap();
        store::create_board(&mut db, &seed).unwrap();
        let mut tx = db.transaction().unwrap();
        let empty = activity::read(&mut tx, board, item, 0, "").unwrap();
        assert_eq!(empty.total_count, 0);
        assert_eq!(
            empty.notice,
            "No imported activity history is available for this item."
        );
        tx.commit().unwrap();
        let logs:Vec<_> = (0..51).map(|index|json!({"id":format!("event-{index:03}"),"user_id":"7","event":"update_column_value","created_at":((index+1)*10_000_000i64).to_string(),"data":{"board_id":"source","pulse_id":"12","column_title":"Status","previous_value":{"label":{"text":"Before"}},"value":{"label":{"text":format!("Value {index}")}}}})).collect();
        let manifest = json!({"sourceBoardId":"source","capturedAt":"2026-12-13T01:00:00Z","coverage":[{"area":"activity-logs","details":"Captured source period."}],"people":[{"id":"7","name":"Alex"}],"activityLogs":logs});
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("snapshot.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        serde_json::to_writer(&mut zip, &manifest).unwrap();
        drop(zip.finish().unwrap());
        let archive = path.to_str().unwrap();
        use sha2::{Digest, Sha256};
        let hash = format!("{:x}", Sha256::digest(std::fs::read(&path).unwrap()));
        let import = Uuid::new_v4();
        let owner = Uuid::new_v4();
        db.execute(
            "UPDATE board_items SET source_id='12' WHERE board_id=$1 AND id=$2",
            &[&board.as_uuid(), &item.as_uuid()],
        )
        .unwrap();
        db.execute("INSERT INTO board_item_imports(id,board_id,owner_id,file_name,content,format,state,receipt,source_archive_path,content_hash,source_board_id) VALUES($1,$2,$3,'source.zip',''::bytea,1,5,'{}',$4,$5,'source')", &[&import,&board.as_uuid(),&owner,&archive,&hash]).unwrap();
        let mut tx = db.transaction().unwrap();
        let page = activity::read(&mut tx, board, item, 0, "").unwrap();
        assert_eq!(page.total_count, 51);
        assert_eq!(page.entries.len(), 50);
        assert!(page.has_more);
        assert_eq!(page.entries[0].id, "event-050");
        assert_eq!(page.entries[0].actor_name, "Alex");
        assert_eq!(
            page.entries[0].occurred_at.as_deref(),
            Some("1970-01-01T00:00:51.000000Z")
        );
        assert_eq!(page.entries[0].previous_value, "Before");
        assert!(page.notice.contains("2026-12-13"));
        let tail = activity::read(&mut tx, board, item, 50, "").unwrap();
        assert_eq!(tail.entries.len(), 1);
        assert!(!tail.has_more);
        assert_eq!(tail.entries[0].id, "event-000");
        let found = activity::read(&mut tx, board, item, 0, " value 50 ").unwrap();
        assert_eq!(found.total_count, 1);
        assert_eq!(found.entries[0].id, "event-050");
        assert_eq!(found.entries[0].event, "update_column_value");
        assert_eq!(
            activity::read(&mut tx, board, item, 0, "%")
                .unwrap()
                .total_count,
            0
        );
        assert_eq!(
            tx.query_one("SELECT count(*) FROM item_activity", &[])
                .unwrap()
                .get::<_, i64>(0),
            0
        );
        assert_eq!(
            tx.query_one(
                "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
                &[&board.as_uuid(), &item.as_uuid()]
            )
            .unwrap()
            .get::<_, i64>(0),
            1
        );
        tx.commit().unwrap();
        std::fs::remove_file(&path).unwrap();
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            activity::read(&mut tx, board, item, 0, "Alex")
                .unwrap()
                .total_count,
            51,
            "accepted index remains readable if source archive is offline"
        );
        tx.commit().unwrap();
    }));
    drop(db);
    let _ = std::fs::remove_file(&path);
    reconnect(&config, "public")
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

fn reconnect(config: &Config, schema: &str) -> Client {
    let mut client = config.connect(NoTls).unwrap();
    client
        .batch_execute(&format!("SET search_path TO {schema}"))
        .unwrap();
    client
}

#[test]
fn main_table_summaries_aggregate_matching_roots() {
    let schema = format!("table_summary_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&test_config(), "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let [first, second, child, archived] = std::array::from_fn(|_| Uuid::new_v4());
    let mut seed = Board::new(board);
    for (id, name) in [
        (first, "Report one"),
        (second, "Notes"),
        (child, "Report subitem"),
        (archived, "Report archived"),
    ] {
        seed.add_item(ItemId::new(id).unwrap(), name).unwrap();
    }
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "UPDATE board_items SET parent_item_id=$1 WHERE id=$2",
        &[&first, &child],
    )
    .unwrap();
    db.execute("UPDATE board_items SET state=1 WHERE id=$1", &[&archived])
        .unwrap();
    let board_id = board.as_uuid();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board_id],
        )
        .unwrap()
        .get(0);
    db.execute(
        "UPDATE status_labels SET is_done=true WHERE column_id=$1 AND key='done'",
        &[&status],
    )
    .unwrap();
    let [number, date, week, vote, progress] = std::array::from_fn(|_| Uuid::new_v4());
    for (position, (id, kind)) in [
        (number, "number"),
        (date, "date"),
        (week, "week"),
        (vote, "vote"),
    ]
    .into_iter()
    .enumerate()
    {
        db.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES ($1,$2,$3,$3,$4)",
            &[&board_id, &id, &kind, &((position + 1) as i64)],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position,progress_sources,progress_weights)
         VALUES ($1,$2,'Progress','progress_tracking',5,ARRAY[$3::uuid],ARRAY[10000::smallint])",
        &[&board_id, &progress, &status],
    )
    .unwrap();
    let voters = [Uuid::new_v4().to_string(), Uuid::new_v4().to_string()];
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value,number_value,date_value,people) VALUES
            ($1,$2,$3,'status',1,'done',NULL,NULL,NULL),
            ($1,$4,$3,'number',1,NULL,2.50,NULL,NULL),
            ($1,$4,$5,'number',1,NULL,-0.125,NULL,NULL),
            ($1,$4,$6,'number',1,NULL,999,NULL,NULL),
            ($1,$4,$7,'number',1,NULL,999,NULL,NULL),
            ($1,$8,$3,'date',1,NULL,NULL,'2026-12-03',NULL),
            ($1,$8,$5,'date',1,NULL,NULL,'2026-12-09',NULL),
            ($1,$9,$3,'week',1,NULL,NULL,'2026-12-07',NULL),
            ($1,$9,$5,'week',1,NULL,NULL,'2026-11-30',NULL),
            ($1,$10,$3,'vote',1,NULL,NULL,NULL,ARRAY[$11::text,$12::text]),
            ($1,$10,$5,'vote',1,NULL,NULL,NULL,ARRAY[$11::text])",
        &[&board_id,&status,&first,&number,&second,&child,&archived,&date,&week,&vote,&voters[0],&voters[1]],
    )
    .unwrap();

    let filters = boardcraft_board::views::ViewFilters::default();
    let summaries = store::load_main_table_summaries(&mut db, board, "", &filters).unwrap();
    assert!(summaries.iter().all(|summary| summary.group_id == "main"));
    let lookup = |column| {
        summaries
            .iter()
            .find(|summary| summary.column_id == column)
            .unwrap()
    };
    assert_eq!(lookup(number).value.as_deref(), Some("2.375"));
    assert_eq!(lookup(date).start.as_deref(), Some("2026-12-03"));
    assert_eq!(lookup(date).end.as_deref(), Some("2026-12-09"));
    assert_eq!(lookup(week).start.as_deref(), Some("2026-11-30"));
    assert_eq!(lookup(progress).value.as_deref(), Some("5000"));
    assert_eq!(
        (lookup(vote).count, lookup(vote).value.as_deref()),
        (3, Some("2"))
    );
    let labels: Vec<_> = summaries
        .iter()
        .filter(|summary| summary.column_id == status)
        .map(|summary| (summary.label_id.as_deref(), summary.count))
        .collect();
    assert_eq!(labels, [(Some("done"), 1), (None, 1)]);

    // The paged structure read carries those same totals in one statement.
    let (revision, view_revision, groups, fused) =
        store::load_main_table_structure_summaries(&mut db, board, "", &filters)
            .unwrap_or_else(|_| panic!("fused structure read"));
    let (structure_revision, structure_view, structure_groups) =
        store::load_main_table_structure_with_filters(&mut db, board, "", &filters)
            .unwrap_or_else(|_| panic!("structure read"));
    assert_eq!(
        (revision, view_revision),
        (structure_revision, structure_view)
    );
    assert_eq!(
        groups
            .iter()
            .map(|group| (group.id.as_str(), group.item_count, group.subitem_count))
            .collect::<Vec<_>>(),
        structure_groups
            .iter()
            .map(|group| (group.id.as_str(), group.item_count, group.subitem_count))
            .collect::<Vec<_>>()
    );
    assert_eq!(fused, summaries);

    let filters = boardcraft_board::views::ViewFilters {
        status_values: vec!["done".into()],
        group_ids: vec!["main".into()],
        ..filters
    };
    let filtered = store::load_main_table_summaries(&mut db, board, "Report", &filters).unwrap();
    assert_eq!(
        filtered
            .iter()
            .find(|summary| summary.column_id == number)
            .unwrap()
            .value
            .as_deref(),
        Some("2.50")
    );
    let (_, _, filtered_groups, fused) =
        store::load_main_table_structure_summaries(&mut db, board, "Report", &filters)
            .unwrap_or_else(|_| panic!("fused filtered structure read"));
    assert_eq!(filtered_groups.len(), 1);
    // The matching root keeps its child, and the summary still aggregates the
    // matched root only.
    assert_eq!(filtered_groups[0].item_count, 2);
    assert_eq!(filtered_groups[0].subitem_count, 1);
    assert_eq!(fused, filtered);
}

#[test]
fn item_import_keeps_reviews_and_replays_a_duplicate_only_receipt() {
    use store::item_import::{
        self, ItemImportConfig, ItemImportDuplicates, ItemImportError, ItemImportReceipt,
        ItemImportState,
    };

    let config = test_config();
    let schema = format!("item_import_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let mut seed = Board::new(board);
    for name in ["Kickoff survey sent to team", "Collect vendor quotes"] {
        seed.add_item(ItemId::new(Uuid::new_v4()).unwrap(), name)
            .unwrap();
    }
    store::create_board(&mut db, &seed).unwrap();
    let actor = Uuid::new_v4();
    let import = Uuid::new_v4();
    let bytes = b"Item,Notes\r\nKickoff survey sent to team,\"42 responses, confirmed\"\r\nCollect vendor quotes,Three quotes minimum";
    let baseline = store::read_column_structure(&mut db, board)
        .unwrap()
        .board_revision;

    let mut tx = db.transaction().unwrap();
    let uploaded = item_import::upload(&mut tx, board, actor, import, "items.csv", bytes).unwrap();
    let preview = uploaded.preview.unwrap();
    assert_eq!(preview.headers, ["Item", "Notes"]);
    assert_eq!(preview.total_rows, 2);
    assert_eq!(preview.rows[0][1], "42 responses, confirmed");
    tx.commit().unwrap();

    let mut reopened = reconnect(&config, &schema);
    let mut tx = reopened.transaction().unwrap();
    assert!(matches!(
        item_import::read(&mut tx, board, Uuid::new_v4(), import, 1),
        Err(ItemImportError::Missing)
    ));
    assert_eq!(item_import::recent(&mut tx, board, actor).unwrap().len(), 1);
    let ready = item_import::validate(
        &mut tx,
        board,
        actor,
        import,
        uploaded.revision,
        ItemImportConfig {
            sheet: None,
            board_revision: baseline,
            group_id: None,
            header_row: 1,
            item_name_index: 0,
            duplicates: ItemImportDuplicates::Skip,
            match_column_id: "$name".into(),
            columns: vec![],
        },
    )
    .unwrap();
    assert_eq!(ready.state, ItemImportState::Ready);
    tx.commit().unwrap();

    let mut tx = reopened.transaction().unwrap();
    let completed =
        item_import::apply_now(&mut tx, board, actor, "Owner", import, ready.revision).unwrap();
    assert_eq!(completed.state, ItemImportState::Completed);
    assert_eq!(
        completed.receipt,
        Some(ItemImportReceipt {
            added: 0,
            updated: 0,
            skipped: 2,
            updated_item: None,
        })
    );
    tx.commit().unwrap();

    let mut tx = db.transaction().unwrap();
    let replayed =
        item_import::apply_now(&mut tx, board, actor, "Owner", import, ready.revision).unwrap();
    assert_eq!(replayed.revision, completed.revision);
    assert_eq!(replayed.receipt, completed.receipt);
    assert_eq!(
        store::read_column_structure(&mut tx, board)
            .unwrap()
            .board_revision,
        baseline
    );
    let counts: (i64, i64) = tx
        .query_one(
            "SELECT (SELECT count(*) FROM board_items WHERE board_id=$1),
                (SELECT count(*) FROM board_groups WHERE board_id=$1)",
            &[&board.as_uuid()],
        )
        .map(|row| (row.get(0), row.get(1)))
        .unwrap();
    assert_eq!(counts, (2, 1));
    tx.commit().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn file_purge_is_scoped_idempotent_and_caller_transactional() {
    let config = test_config();
    let schema = format!("purge_files_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(301)).unwrap();
    let item = ItemId::new(Uuid::from_u128(302)).unwrap();
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let column: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 LIMIT 1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    let owner = Uuid::from_u128(303);
    let insert = |db: &mut Client, id: Uuid, deleted: bool, content: &[u8]| {
        db.execute(
            "INSERT INTO column_files
             (id,board_id,item_id,column_id,original_column_id,owner_id,name,size,
              content_type,content,deleted,created_at)
             VALUES($1,$2,$3,NULL,$4,$5,'asset',$6,'application/octet-stream',$7,$8,clock_timestamp())",
            &[
                &id,
                &board.as_uuid(),
                &item.as_uuid(),
                &column,
                &owner,
                &(content.len() as i64),
                &content.to_vec(),
                &deleted,
            ],
        )
        .unwrap();
    };
    let first = Uuid::from_u128(304);
    let second = Uuid::from_u128(305);
    let live = Uuid::from_u128(306);
    insert(&mut db, first, true, b"one");
    insert(&mut db, second, true, b"two");
    insert(&mut db, live, false, b"live");

    let mut tx = db.transaction().unwrap();
    assert_eq!(store::purge_deleted_files(&mut tx, Some(live)).unwrap(), 0);
    assert_eq!(store::purge_deleted_files(&mut tx, Some(first)).unwrap(), 1);
    assert_eq!(store::purge_deleted_files(&mut tx, Some(first)).unwrap(), 0);
    assert_eq!(store::purge_deleted_files(&mut tx, None).unwrap(), 1);
    tx.commit().unwrap();

    for (id, empty, purged) in [
        (first, true, true),
        (second, true, true),
        (live, false, false),
    ] {
        let row = db
            .query_one(
                "SELECT content,content_purged_at IS NOT NULL FROM column_files WHERE id=$1",
                &[&id],
            )
            .unwrap();
        assert_eq!(row.get::<_, Vec<u8>>(0).is_empty(), empty);
        assert_eq!(row.get::<_, bool>(1), purged);
    }

    let rolled_back = Uuid::from_u128(307);
    insert(&mut db, rolled_back, true, b"keep");
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        store::purge_deleted_files(&mut tx, Some(rolled_back)).unwrap(),
        1
    );
    tx.rollback().unwrap();
    let row = db
        .query_one(
            "SELECT content,content_purged_at FROM column_files WHERE id=$1",
            &[&rolled_back],
        )
        .unwrap();
    assert_eq!(row.get::<_, Vec<u8>>(0), b"keep");
    assert!(row.get::<_, Option<std::time::SystemTime>>(1).is_none());
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn selection_rehome_and_receipt_are_board_owned_operations() {
    let config = test_config();
    let schema = format!("selection_ownership_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let source = BoardId::new(Uuid::from_u128(401)).unwrap();
    let destination = BoardId::new(Uuid::from_u128(402)).unwrap();
    let moved_item = ItemId::new(Uuid::from_u128(403)).unwrap();
    let kept_item = ItemId::new(Uuid::from_u128(404)).unwrap();
    let mut source_seed = Board::new(source);
    source_seed.add_item(moved_item, "Move me").unwrap();
    source_seed.add_item(kept_item, "Keep me").unwrap();
    store::create_board(&mut db, &source_seed).unwrap();
    store::create_board(&mut db, &Board::new(destination)).unwrap();
    db.batch_execute(
        "CREATE TABLE scheduled_updates(
             id uuid PRIMARY KEY,
             board_id uuid NOT NULL,
             item_id uuid NOT NULL
         )",
    )
    .unwrap();
    let actor = Uuid::from_u128(406);
    let moved_post = Uuid::from_u128(407);
    let kept_post = Uuid::from_u128(408);
    for (id, item) in [(moved_post, moved_item), (kept_post, kept_item)] {
        db.execute(
            "INSERT INTO item_updates(id,board_id,item_id,author_id,body)
             VALUES($1,$2,$3,$4,'Update')",
            &[&id, &source.as_uuid(), &item.as_uuid(), &actor],
        )
        .unwrap();
        db.execute(
            "INSERT INTO scheduled_updates(id,board_id,item_id) VALUES($1,$2,$3)",
            &[&Uuid::new_v4(), &source.as_uuid(), &item.as_uuid()],
        )
        .unwrap();
    }
    let mut tx = db.transaction().unwrap();
    tx.batch_execute("SET CONSTRAINTS item_updates_board_id_item_id_fkey DEFERRED")
        .unwrap();
    assert_eq!(
        store::rehome_transferred_items(&mut tx, source, destination, &[moved_item.as_uuid()],)
            .unwrap(),
        (1, 1)
    );
    assert_eq!(
        store::rehome_transferred_items(&mut tx, source, destination, &[moved_item.as_uuid()],)
            .unwrap(),
        (0, 0)
    );
    tx.execute(
        "UPDATE board_items SET board_id=$1 WHERE board_id=$2 AND id=$3",
        &[
            &destination.as_uuid(),
            &source.as_uuid(),
            &moved_item.as_uuid(),
        ],
    )
    .unwrap();
    let selected = [moved_item.as_uuid()];
    let revisions = [1_i64];
    let operation = Uuid::from_u128(409);
    let receipt = store::SelectionReceipt {
        operation,
        actor,
        board: source,
        board_revision: 1,
        selected_ids: &selected,
        selected_revisions: &revisions,
        selection_payload: r#"{"kind":"transfer"}"#,
        affected_ids: &selected,
    };
    assert!(store::record_selection_receipt(&mut tx, &receipt).unwrap());
    assert!(!store::record_selection_receipt(&mut tx, &receipt).unwrap());
    tx.commit().unwrap();

    let row = db
        .query_one(
            "SELECT board_id FROM item_updates WHERE id=$1",
            &[&moved_post],
        )
        .unwrap();
    assert_eq!(row.get::<_, Uuid>(0), destination.as_uuid());
    let row = db
        .query_one(
            "SELECT board_id FROM item_updates WHERE id=$1",
            &[&kept_post],
        )
        .unwrap();
    assert_eq!(row.get::<_, Uuid>(0), source.as_uuid());
    let row = db
        .query_one(
            "SELECT count(*) FROM scheduled_updates WHERE board_id=$1 AND item_id=$2",
            &[&destination.as_uuid(), &moved_item.as_uuid()],
        )
        .unwrap();
    assert_eq!(row.get::<_, i64>(0), 1);
    let row = db
        .query_one(
            "SELECT group_id,selected_ids,selected_revisions,affected_ids,selection_payload
             FROM group_reorder_receipts WHERE operation_id=$1",
            &[&operation],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "selection");
    assert_eq!(row.get::<_, Vec<Uuid>>(1), selected);
    assert_eq!(row.get::<_, Vec<i64>>(2), revisions);
    assert_eq!(row.get::<_, Vec<Uuid>>(3), selected);
    assert_eq!(row.get::<_, String>(4), r#"{"kind":"transfer"}"#);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn my_work_flag_and_inbound_mail_source_use_board_operations() {
    let config = test_config();
    let schema = format!("item_ownership_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute(
        "ALTER TABLE board_items ADD COLUMN my_work_create boolean NOT NULL DEFAULT false",
    )
    .unwrap();
    let board = BoardId::new(Uuid::from_u128(501)).unwrap();
    let item = ItemId::new(Uuid::from_u128(502)).unwrap();
    let author = Uuid::from_u128(503);
    let post = Uuid::from_u128(504);
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "INSERT INTO item_updates(id,board_id,item_id,author_id,body)
         VALUES($1,$2,$3,$4,'Mail update')",
        &[&post, &board.as_uuid(), &item.as_uuid(), &author],
    )
    .unwrap();

    let mut tx = db.transaction().unwrap();
    store::mark_my_work_created(&mut tx, item).unwrap();
    store::conversations::mark_inbound_email_source(&mut tx, post).unwrap();
    tx.commit().unwrap();
    let row = db
        .query_one(
            "SELECT my_work_create FROM board_items WHERE id=$1",
            &[&item.as_uuid()],
        )
        .unwrap();
    assert!(row.get::<_, bool>(0));
    let row = db
        .query_one("SELECT source_id FROM item_updates WHERE id=$1", &[&post])
        .unwrap();
    assert_eq!(
        row.get::<_, Option<String>>(0).as_deref(),
        Some("inbound-email")
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn legacy_migration_metadata_is_renamed_without_replaying_applied_versions() {
    let config = test_config();
    let schema = format!("migration_rename_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema};
         SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let applied: i64 = db
        .query_one("SELECT count(*) FROM boardcraft_migrations", &[])
        .unwrap()
        .get(0);
    db.batch_execute("ALTER TABLE boardcraft_migrations RENAME TO rustday_migrations")
        .unwrap();
    store::migrate(&mut db).unwrap();
    let (old, current): (Option<String>, Option<String>) = db
        .query_one(
            "SELECT to_regclass('rustday_migrations')::text,
                    to_regclass('boardcraft_migrations')::text",
            &[],
        )
        .map(|row| (row.get(0), row.get(1)))
        .unwrap();
    assert_eq!(old, None);
    assert_eq!(current.as_deref(), Some("boardcraft_migrations"));
    let retained: i64 = db
        .query_one("SELECT count(*) FROM boardcraft_migrations", &[])
        .unwrap()
        .get(0);
    assert_eq!(
        retained, applied,
        "applied versions remain recorded after the rename"
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn item_import_queue_claims_a_lease_and_completes_once() {
    use store::item_import::{self, ItemImportConfig, ItemImportDuplicates, ItemImportState};

    let config = test_config();
    let schema = format!("item_import_queue_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let mut seed = Board::new(board);
    for name in ["Kickoff survey sent to team", "Collect vendor quotes"] {
        seed.add_item(ItemId::new(Uuid::new_v4()).unwrap(), name)
            .unwrap();
    }
    store::create_board(&mut db, &seed).unwrap();
    let actor = Uuid::new_v4();
    let import = Uuid::new_v4();
    let bytes = b"Item,Notes\r\nKickoff survey sent to team,First\r\nCollect vendor quotes,Second";
    let baseline = store::read_column_structure(&mut db, board)
        .unwrap()
        .board_revision;
    let mut tx = db.transaction().unwrap();
    let uploaded = item_import::upload(&mut tx, board, actor, import, "items.csv", bytes).unwrap();
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let ready = item_import::validate(
        &mut tx,
        board,
        actor,
        import,
        uploaded.revision,
        ItemImportConfig {
            sheet: None,
            board_revision: baseline,
            group_id: None,
            header_row: 1,
            item_name_index: 0,
            duplicates: ItemImportDuplicates::Skip,
            match_column_id: "$name".into(),
            columns: vec![],
        },
    )
    .unwrap();
    assert_eq!(ready.state, ItemImportState::Ready);
    let queued = item_import::queue(&mut tx, board, actor, import, ready.revision).unwrap();
    assert_eq!(queued.state, ItemImportState::Queued);
    tx.commit().unwrap();

    let claim = item_import::claim_one(&mut db, Some(import))
        .unwrap()
        .unwrap();
    assert_eq!(claim.id, import);
    assert_eq!(claim.revision, queued.revision + 1);
    let row = db
        .query_one(
            "SELECT state,lease_id,lease_until > now(),progress_stage,processed_rows
             FROM board_item_imports WHERE id=$1",
            &[&import],
        )
        .unwrap();
    assert_eq!(row.get::<_, i16>(0), 4);
    assert_eq!(row.get::<_, Uuid>(1), claim.lease_id);
    assert!(row.get::<_, bool>(2));
    assert_eq!(row.get::<_, String>(3), "Importing items");
    assert_eq!(row.get::<_, i32>(4), 0);

    // A stopped worker leaves an expired lease; the next sweep reclaims it.
    db.execute(
        "UPDATE board_item_imports SET lease_until=now()-interval '1 minute' WHERE id=$1",
        &[&import],
    )
    .unwrap();
    let reclaimed = item_import::claim_one(&mut db, Some(import))
        .unwrap()
        .unwrap();
    assert_ne!(claim.lease_id, reclaimed.lease_id);
    item_import::process_claimed(&mut db, reclaimed).unwrap();

    let mut tx = db.transaction().unwrap();
    let completed = item_import::read(&mut tx, board, actor, import, 1).unwrap();
    assert_eq!(
        completed.state,
        ItemImportState::Completed,
        "error={:?}",
        completed.error
    );
    assert_eq!(
        completed.receipt.as_ref().map(|receipt| receipt.skipped),
        Some(2)
    );
    let row = tx
        .query_one(
            "SELECT lease_id,lease_until IS NULL,progress_stage,processed_rows,error_text
             FROM board_item_imports WHERE id=$1",
            &[&import],
        )
        .unwrap();
    assert_eq!(row.get::<_, Option<Uuid>>(0), None);
    assert!(row.get::<_, bool>(1));
    assert_eq!(row.get::<_, String>(2), "Complete");
    assert_eq!(row.get::<_, i32>(3), 2);
    assert_eq!(row.get::<_, Option<String>>(4), None);
    tx.commit().unwrap();

    assert!(!item_import::process_one(&mut db, import).unwrap());
    assert_eq!(item_import::process_due(&mut db, 4).unwrap(), 0);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn item_import_worker_marks_a_stale_import_failed_and_retries_after_review() {
    use store::item_import::{self, ItemImportConfig, ItemImportDuplicates, ItemImportState};

    let config = test_config();
    let schema = format!("item_import_retry_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let mut seed = Board::new(board);
    seed.add_item(ItemId::new(Uuid::new_v4()).unwrap(), "Existing")
        .unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let actor = Uuid::new_v4();
    db.batch_execute("CREATE TABLE accounts(id uuid PRIMARY KEY,username text NOT NULL,email text NOT NULL,role text NOT NULL,active boolean NOT NULL)").unwrap();
    db.execute(
        "INSERT INTO accounts VALUES($1,'Owner','owner@example.invalid','owner',true)",
        &[&actor],
    )
    .unwrap();
    let import = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    let uploaded = item_import::upload(
        &mut tx,
        board,
        actor,
        import,
        "items.csv",
        b"Item\nImported",
    )
    .unwrap();
    tx.commit().unwrap();
    let baseline = store::read_column_structure(&mut db, board)
        .unwrap()
        .board_revision;
    let mut config = ItemImportConfig {
        sheet: None,
        board_revision: baseline,
        group_id: None,
        header_row: 1,
        item_name_index: 0,
        duplicates: ItemImportDuplicates::Add,
        match_column_id: "$name".into(),
        columns: vec![],
    };
    let mut tx = db.transaction().unwrap();
    let ready = item_import::validate(
        &mut tx,
        board,
        actor,
        import,
        uploaded.revision,
        config.clone(),
    )
    .unwrap();
    item_import::queue(&mut tx, board, actor, import, ready.revision).unwrap();
    tx.commit().unwrap();
    let claim = item_import::claim_one(&mut db, Some(import))
        .unwrap()
        .unwrap();
    db.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )
    .unwrap();
    item_import::process_claimed(&mut db, claim).unwrap();
    let mut tx = db.transaction().unwrap();
    let failed = item_import::read(&mut tx, board, actor, import, 1).unwrap();
    assert_eq!(failed.state, ItemImportState::Failed);
    assert!(
        failed
            .error
            .as_deref()
            .unwrap()
            .contains("board structure changed")
    );
    assert_eq!(
        tx.query_one(
            "SELECT lease_id FROM board_item_imports WHERE id=$1",
            &[&import]
        )
        .unwrap()
        .get::<_, Option<Uuid>>(0),
        None
    );
    assert_eq!(
        tx.query_one(
            "SELECT count(*) FROM board_items WHERE board_id=$1",
            &[&board.as_uuid()]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    let current = tx
        .query_one(
            "SELECT revision FROM boards WHERE id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get::<_, i64>(0);
    config.board_revision = current;
    let reviewed =
        item_import::validate(&mut tx, board, actor, import, failed.revision, config).unwrap();
    assert_eq!(reviewed.state, ItemImportState::Ready);
    let queued = item_import::queue(&mut tx, board, actor, import, reviewed.revision).unwrap();
    assert_eq!(queued.state, ItemImportState::Queued);
    tx.commit().unwrap();
    assert!(item_import::process_one(&mut db, import).unwrap());
    let completed =
        item_import::read(&mut db.transaction().unwrap(), board, actor, import, 1).unwrap();
    assert_eq!(completed.state, ItemImportState::Completed);
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_items WHERE board_id=$1",
            &[&board.as_uuid()]
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn item_import_validates_exact_cells_and_commits_one_batch_with_durable_identity() {
    use store::item_import::{
        self, ItemImportColumn, ItemImportConfig, ItemImportDuplicates, ItemImportError,
        ItemImportReceipt, ItemImportState,
    };

    let config = test_config();
    let schema = format!("item_import_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    store::create_board(&mut db, &Board::new(board)).unwrap();
    let actor = Uuid::new_v4();
    db.batch_execute("CREATE TABLE accounts(id uuid PRIMARY KEY,username text NOT NULL,email text NOT NULL,role text NOT NULL,active boolean NOT NULL)").unwrap();
    db.execute(
        "INSERT INTO accounts VALUES($1,'Owner','owner@example.invalid','owner',true)",
        &[&actor],
    )
    .unwrap();
    let estimate = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    let baseline = store::read_column_structure(&mut tx, board)
        .unwrap()
        .board_revision;
    store::create_column(
        &mut tx,
        board,
        &store::CreateColumn {
            id: estimate,
            board_revision: baseline,
            column_revision: 0,
            title: "Estimate".into(),
            kind: store::ColumnKind::Number,
            position: 1,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        },
    )
    .unwrap();
    let current = store::read_column_structure(&mut tx, board)
        .unwrap()
        .board_revision;
    let map = |source_index, column_id, create_column| ItemImportColumn {
        source_index,
        column_id,
        create_column,
        date_format: "iso".into(),
        number_format: "dot".into(),
        people: vec![],
    };
    let settings = ItemImportConfig {
        sheet: None,
        board_revision: current,
        group_id: None,
        header_row: 1,
        item_name_index: 0,
        duplicates: ItemImportDuplicates::Add,
        match_column_id: "$name".into(),
        columns: vec![
            map(1, Some(estimate.to_string()), false),
            map(2, None, true),
        ],
    };
    let invalid = Uuid::new_v4();
    item_import::upload(
        &mut tx,
        board,
        actor,
        invalid,
        "bad.tsv",
        b"Item\tEstimate\tNotes\nBad number\t1.234.56\tKeep none",
    )
    .unwrap();
    let rejected =
        item_import::validate(&mut tx, board, actor, invalid, 1, settings.clone()).unwrap();
    assert_eq!(rejected.state, ItemImportState::Invalid);
    assert_eq!(rejected.issues[0].row, 2);
    assert!(matches!(
        item_import::apply_now(&mut tx, board, actor, "Owner", invalid, rejected.revision),
        Err(ItemImportError::Rejected(_))
    ));
    assert!(
        store::load_items(&mut tx, board)
            .unwrap()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store::read_column_structure(&mut tx, board)
            .unwrap()
            .board_revision,
        current
    );
    tx.commit().unwrap();

    let good = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    item_import::upload(&mut tx, board, actor, good, "good.tsv",
        b"Item\tEstimate\tNotes\nNew survey\t1,234.5600\t\"First line\nSecond line\"\nNew brief\t2\tKeep this").unwrap();
    let mut stale = settings.clone();
    stale.board_revision -= 1;
    assert!(matches!(
        item_import::validate(&mut tx, board, actor, good, 1, stale),
        Err(ItemImportError::Conflict(_))
    ));
    let ready = item_import::validate(&mut tx, board, actor, good, 1, settings).unwrap();
    tx.commit().unwrap();

    let mut tx = db.transaction().unwrap();
    let saved =
        item_import::apply_now(&mut tx, board, actor, "Owner", good, ready.revision).unwrap();
    assert_eq!(
        saved.receipt,
        Some(ItemImportReceipt {
            added: 2,
            updated: 0,
            skipped: 0,
            updated_item: None,
        })
    );
    tx.commit().unwrap();

    let mut db = reconnect(&config, &schema);
    let mut tx = db.transaction().unwrap();
    let review = item_import::read(&mut tx, board, actor, good, 1).unwrap();
    assert_eq!(review.state, ItemImportState::Completed);
    assert_eq!(review.receipt, saved.receipt);
    let replay =
        item_import::apply_now(&mut tx, board, actor, "Owner", good, ready.revision).unwrap();
    assert_eq!(replay.revision, review.revision);
    let data = store::load_items(&mut tx, board).unwrap().unwrap();
    assert_eq!(data.len(), 2);
    let survey = data.iter().find(|item| item.title == "New survey").unwrap();
    for (excel, name) in [(false, "board.csv"), (true, "board.xlsx")] {
        let bytes = store::export_board_file(&mut tx, board, &Default::default(), excel).unwrap();
        let preview = item_import::upload(&mut tx, board, actor, Uuid::new_v4(), name, &bytes)
            .unwrap()
            .preview
            .unwrap();
        assert_eq!(preview.rows.len(), 2);
        let notes = preview.headers.iter().position(|h| h == "Notes").unwrap();
        let row = preview.rows.iter().find(|r| r[2] == "New survey").unwrap();
        assert_eq!(row[0], survey.id.as_uuid().to_string());
        assert_eq!(row[notes], "First line\nSecond line");
    }
    let table = store::read_column_structure(&mut tx, board).unwrap();
    let notes = table
        .columns
        .iter()
        .find(|column| column.title == "Notes")
        .unwrap();
    assert_eq!(
        store::current_cell(&mut tx, board, notes.id, survey.id)
            .unwrap()
            .value
            .content(),
        Some("First line\nSecond line")
    );
    assert!(
        tx.query_one(
            "SELECT number_value=1234.56 FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&estimate, &survey.id.as_uuid()]
        )
        .unwrap()
        .get::<_, bool>(0)
    );

    let update_settings = ItemImportConfig {
        sheet: None,
        board_revision: table.board_revision,
        group_id: None,
        header_row: 1,
        item_name_index: 0,
        duplicates: ItemImportDuplicates::Update,
        match_column_id: estimate.to_string(),
        columns: vec![
            map(1, Some(estimate.to_string()), false),
            map(2, Some(notes.id.to_string()), false),
        ],
    };
    let ambiguous = Uuid::new_v4();
    item_import::upload(
        &mut tx,
        board,
        actor,
        ambiguous,
        "matches.csv",
        b"Item,Estimate,Notes\nFirst rename,1234.56,One\nSecond rename,1234.5600,Two",
    )
    .unwrap();
    let ready = item_import::validate(&mut tx, board, actor, ambiguous, 1, update_settings.clone())
        .unwrap();
    assert!(matches!(
        item_import::apply_now(&mut tx, board, actor, "Owner", ambiguous, ready.revision),
        Err(ItemImportError::Rejected(ref message)) if message.starts_with("More than one row")
    ));
    assert_eq!(
        store::current_item(&mut tx, board, survey.id)
            .unwrap()
            .title,
        "New survey"
    );

    let update = Uuid::new_v4();
    item_import::upload(
        &mut tx,
        board,
        actor,
        update,
        "update.csv",
        b"Item,Estimate,Notes\nReviewed survey,1234.56,Updated through exact match",
    )
    .unwrap();
    let ready =
        item_import::validate(&mut tx, board, actor, update, 1, update_settings.clone()).unwrap();
    let accepted =
        item_import::apply_now(&mut tx, board, actor, "Owner", update, ready.revision).unwrap();
    assert_eq!(
        accepted.receipt,
        Some(ItemImportReceipt {
            added: 0,
            updated: 1,
            skipped: 0,
            updated_item: Some(survey.id.as_uuid()),
        })
    );
    let saved_item = store::current_item(&mut tx, board, survey.id).unwrap();
    assert_eq!(saved_item.title, "Reviewed survey");
    assert_eq!(
        store::read_column_structure(&mut tx, board)
            .unwrap()
            .board_revision,
        table.board_revision
    );
    assert_eq!(
        store::current_cell(&mut tx, board, notes.id, survey.id)
            .unwrap()
            .value
            .content(),
        Some("Updated through exact match")
    );
    assert_eq!(store::load_items(&mut tx, board).unwrap().unwrap().len(), 2);
    let activity_count = |db: &mut Client| -> i64 {
        db.query_one(
            "SELECT count(*) FROM item_activity WHERE board_id=$1 AND item_id=$2",
            &[&board.as_uuid(), &survey.id.as_uuid()],
        )
        .unwrap()
        .get(0)
    };
    tx.commit().unwrap();
    let count = activity_count(&mut db);

    let mut reopened = reconnect(&config, &schema);
    let mut tx = reopened.transaction().unwrap();
    let reviewed = item_import::read(&mut tx, board, actor, update, 1).unwrap();
    assert_eq!(reviewed.receipt, accepted.receipt);
    let replayed =
        item_import::apply_now(&mut tx, board, actor, "Owner", update, ready.revision).unwrap();
    assert_eq!(replayed.revision, reviewed.revision);
    assert_eq!(replayed.receipt, reviewed.receipt);
    assert_eq!(
        store::current_item(&mut tx, board, survey.id)
            .unwrap()
            .revision,
        saved_item.revision
    );
    tx.commit().unwrap();
    assert_eq!(activity_count(&mut reopened), count);

    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'reviewed','Reviewed',10,true)",
        &[&board.as_uuid()],
    )
    .unwrap();
    automation::save(
        &mut db,
        board.as_uuid(),
        &automation::SaveInput {
            id: format!("custom-{}", Uuid::new_v4().simple()),
            expected_revision: 0,
            name: "Move reviewed survey".into(),
            enabled: true,
            definition: serde_json::from_value(serde_json::json!({
                "trigger": {"kind": "column_changed", "column_id": "Name"},
                "actions": [{"kind": "move_to_group", "value": "reviewed"}]
            }))
            .unwrap(),
        },
        actor,
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let moved = Uuid::new_v4();
    item_import::upload(
        &mut tx,
        board,
        actor,
        moved,
        "move.csv",
        b"Item,Estimate,Notes\nFinal survey,1234.56,Updated through exact match",
    )
    .unwrap();
    let ready = item_import::validate(&mut tx, board, actor, moved, 1, update_settings).unwrap();
    let completed =
        item_import::apply_now(&mut tx, board, actor, "Owner", moved, ready.revision).unwrap();
    assert_eq!(completed.receipt.unwrap().updated_item, None);
    assert_eq!(
        tx.query_one(
            "SELECT group_id FROM board_items WHERE board_id=$1 AND id=$2",
            &[&board.as_uuid(), &survey.id.as_uuid()]
        )
        .unwrap()
        .get::<_, String>(0),
        "reviewed"
    );
    assert_eq!(
        store::read_column_structure(&mut tx, board)
            .unwrap()
            .board_revision,
        table.board_revision + 1
    );
    tx.commit().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn extraction_suggests_without_writing_and_requires_current_revisions_to_save() {
    use store::{CellValue, ColumnKind, ExtractionError, ExtractionMode, ExtractionSettings};

    let config = test_config();
    let schema = format!("extraction_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let item = ItemId::new(Uuid::new_v4()).unwrap();
    let source = Uuid::new_v4();
    let result = Uuid::new_v4();
    let mut seed = Board::new(board);
    seed.add_item(item, "Survey item 42").unwrap();
    store::create_board(&mut db, &seed).unwrap();

    let mut tx = db.transaction().unwrap();
    let revision = store::read_column_structure(&mut tx, board)
        .unwrap()
        .board_revision;
    let notes = store::CreateColumn {
        id: source,
        board_revision: revision,
        column_revision: 0,
        title: "Notes".into(),
        kind: ColumnKind::Text,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    store::create_column(&mut tx, board, &notes).unwrap();
    let mut extract = store::CreateColumn {
        id: result,
        board_revision: revision + 1,
        title: "Extract info".into(),
        position: 2,
        kind: ColumnKind::ExtractInfo,
        extraction: Some(ExtractionSettings {
            source_column_id: source,
            mode: ExtractionMode::Number,
            instructions: String::new(),
        }),
        ..notes
    };
    store::create_column(&mut tx, board, &extract).unwrap();
    let (saved_notes, _) = store::save_cell(
        &mut tx,
        board,
        source,
        item,
        1,
        CellValue::Text(Some(
            "42 responses, 42 verified, 24h, 1,234.50 and -7".into(),
        )),
    )
    .unwrap();
    tx.commit().unwrap();

    let mut reopened = reconnect(&config, &schema);
    let definition = store::read_column_structure(&mut reopened, board).unwrap();
    assert_eq!(
        definition
            .columns
            .iter()
            .find(|column| column.id == result)
            .unwrap()
            .extraction,
        extract.extraction,
    );
    let suggestion =
        store::run_extraction(&mut reopened, board, item, result, saved_notes.revision, 1).unwrap();
    assert_eq!(suggestion.text, "42, 1,234.50, -7");
    assert!(suggestion.found);
    assert_eq!(suggestion.source_name, "Notes");
    let empty = store::current_cell(&mut reopened, board, result, item).unwrap();
    assert_eq!(empty.value, CellValue::ExtractInfo(None));
    assert_eq!(empty.revision, saved_notes.revision);

    let mut tx = reopened.transaction().unwrap();
    let (saved, previous) = store::save_extracted_value(
        &mut tx,
        board,
        item,
        result,
        suggestion.item_revision,
        suggestion.column_revision,
        "42 responses",
    )
    .unwrap();
    assert_eq!(previous, CellValue::ExtractInfo(None));
    assert_eq!(
        saved.value,
        CellValue::ExtractInfo(Some("42 responses".into()))
    );
    assert!(matches!(
        store::save_extracted_value(
            &mut tx,
            board,
            item,
            result,
            suggestion.item_revision,
            1,
            "Stale"
        ),
        Err(ExtractionError::Conflict(_))
    ));
    let (changed_notes, _) = store::save_cell(
        &mut tx,
        board,
        source,
        item,
        saved.revision,
        CellValue::Text(Some("No number".into())),
    )
    .unwrap();
    let no_match =
        store::run_extraction(&mut tx, board, item, result, changed_notes.revision, 1).unwrap();
    assert!(!no_match.found);
    assert_eq!(
        store::current_cell(&mut tx, board, result, item)
            .unwrap()
            .value,
        saved.value
    );
    tx.commit().unwrap();

    let mut tx = reopened.transaction().unwrap();
    extract.board_revision = definition.board_revision;
    extract.column_revision = 1;
    extract.extraction.as_mut().unwrap().source_column_id = Uuid::nil();
    store::create_column(&mut tx, board, &extract).unwrap();
    assert!(matches!(
        store::save_extracted_value(
            &mut tx,
            board,
            item,
            result,
            changed_notes.revision,
            1,
            "Old settings"
        ),
        Err(ExtractionError::Conflict(_))
    ));
    let named_source =
        store::run_extraction(&mut tx, board, item, result, changed_notes.revision, 2).unwrap();
    assert_eq!(
        (
            named_source.source_name.as_str(),
            named_source.text.as_str()
        ),
        ("Item", "42")
    );
    tx.commit().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn extraction_reads_doc_blocks_and_text_files_and_reports_unconfigured_ai() {
    use store::{
        CellValue, ColumnKind, DocValue, EXTRACTION_NOT_CONFIGURED_MESSAGE, ExtractionError,
        ExtractionMode, ExtractionSettings, UploadColumnFile,
    };

    let config = test_config();
    let schema = format!("extraction_sources_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let item = ItemId::new(Uuid::new_v4()).unwrap();
    let actor = Uuid::new_v4();
    let doc = Uuid::new_v4();
    let files = Uuid::new_v4();
    let result = Uuid::new_v4();
    let mut seed = Board::new(board);
    seed.add_item(item, "Invoices").unwrap();
    store::create_board(&mut db, &seed).unwrap();

    let mut tx = db.transaction().unwrap();
    let revision = store::read_column_structure(&mut tx, board)
        .unwrap()
        .board_revision;
    let create = |id, kind, title: &str, position, board_revision| store::CreateColumn {
        id,
        kind,
        title: title.into(),
        position,
        board_revision,
        column_revision: 0,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    store::create_column(
        &mut tx,
        board,
        &create(doc, ColumnKind::Doc, "Document", 1, revision),
    )
    .unwrap();
    store::create_column(
        &mut tx,
        board,
        &create(files, ColumnKind::Files, "Files", 2, revision + 1),
    )
    .unwrap();
    let mut extraction = create(
        result,
        ColumnKind::ExtractInfo,
        "Extract info",
        3,
        revision + 2,
    );
    extraction.extraction = Some(ExtractionSettings {
        source_column_id: doc,
        mode: ExtractionMode::NamedField,
        instructions: "Invoice number".into(),
    });
    store::create_column(&mut tx, board, &extraction).unwrap();
    let (saved_doc, _) = store::save_cell(
        &mut tx, board, doc, item, 1,
        CellValue::Doc(Some(DocValue::new("Invoice".into(),
            "<section><p>Invoice <b>number</b>: A&amp;9</p><p>Invoice number: a&amp;9</p><style>Invoice number: hidden</style><p>Invoice number=B&#x32;</p></section>".into()
        ))),
    ).unwrap();
    let from_doc =
        store::run_extraction(&mut tx, board, item, result, saved_doc.revision, 1).unwrap();
    assert_eq!(
        (from_doc.source_name.as_str(), from_doc.text.as_str()),
        ("Document", "A&9, B2")
    );

    extraction.board_revision += 1;
    extraction.column_revision = 1;
    extraction.extraction = Some(ExtractionSettings {
        source_column_id: files,
        mode: ExtractionMode::Email,
        instructions: String::new(),
    });
    store::create_column(&mut tx, board, &extraction).unwrap();
    store::upload_file(
        &mut tx,
        board,
        files,
        item,
        actor,
        &UploadColumnFile::new(
            Uuid::new_v4(),
            "messages.csv".into(),
            b"Billing@Example.com,billing@example.com, other@example.net".to_vec(),
            saved_doc.revision,
            1,
        ),
    )
    .unwrap();
    let from_files =
        store::run_extraction(&mut tx, board, item, result, saved_doc.revision + 1, 2).unwrap();
    assert_eq!(
        (from_files.source_name.as_str(), from_files.text.as_str()),
        ("Files", "Billing@Example.com, other@example.net")
    );

    store::upload_file(
        &mut tx,
        board,
        files,
        item,
        actor,
        &UploadColumnFile::new(
            Uuid::new_v4(),
            "report.pdf".into(),
            b"%PDF-local fixture".to_vec(),
            saved_doc.revision + 1,
            1,
        ),
    )
    .unwrap();
    assert!(matches!(
        store::run_extraction(&mut tx, board, item, result, saved_doc.revision + 2, 2),
        Err(ExtractionError::Invalid(message)) if message.starts_with("Local extraction reads text")
    ));
    extraction.board_revision += 1;
    extraction.column_revision = 2;
    extraction.extraction.as_mut().unwrap().mode = ExtractionMode::Ai;
    extraction.extraction.as_mut().unwrap().instructions = "Invoice number".into();
    store::create_column(&mut tx, board, &extraction).unwrap();
    assert!(matches!(
        store::run_extraction(&mut tx, board, item, result, saved_doc.revision + 2, 3),
        Err(ExtractionError::Unavailable(
            EXTRACTION_NOT_CONFIGURED_MESSAGE
        ))
    ));
    assert_eq!(
        store::current_cell(&mut tx, board, result, item)
            .unwrap()
            .value,
        CellValue::ExtractInfo(None)
    );
    tx.commit().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn time_tracking_sums_fractional_periods_before_rounding_after_reconnect() {
    use store::{CellValue, ChangeTimeSession, ColumnKind, TimeSessionAction};

    let config = test_config();
    let schema = format!("time_tracking_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let item = ItemId::new(Uuid::new_v4()).unwrap();
    let column = Uuid::new_v4();
    let actor = Uuid::new_v4();
    let mut seed = Board::new(board);
    seed.add_item(item, "Timed work").unwrap();
    store::create_board(&mut db, &seed).unwrap();

    let mut tx = db.transaction().unwrap();
    let structure = store::read_column_structure(&mut tx, board).unwrap();
    store::create_column(
        &mut tx,
        board,
        &store::CreateColumn {
            id: column,
            board_revision: structure.board_revision,
            column_revision: 0,
            title: "Time tracking".into(),
            kind: ColumnKind::TimeTracking,
            position: 1,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        },
    )
    .unwrap();
    for second in ["00", "01"] {
        let input = ChangeTimeSession {
            session_id: Uuid::new_v4(),
            action: TimeSessionAction::Add,
            expected_revision: 0,
            start: Some(format!("2020-04-01T12:00:{second}+10:00")),
            end: Some(format!("2020-04-01T12:00:{second}.600+10:00")),
        };
        store::change_time_session(&mut tx, board, item, column, actor, "Owner", &input).unwrap();
    }
    tx.commit().unwrap();

    let mut reopened = reconnect(&config, &schema);
    let window = store::read_column_window(&mut reopened, board, &[item.as_uuid()]).unwrap();
    let cell = window
        .cells
        .iter()
        .find(|cell| cell.column_id == column)
        .unwrap();
    assert_eq!(cell.revision, 3);
    let CellValue::TimeTracking(value) = &cell.value else {
        panic!("expected timer summary")
    };
    assert_eq!(value.completed_seconds, 1);
    assert_eq!(value.running_id, None);
    let history = store::read_time_tracking_history(&mut reopened, board, item, column, 0).unwrap();
    assert_eq!(history.sessions.len(), 2);
    assert!(!history.has_more);
    assert_eq!(
        history.sessions[0].started_at,
        "2020-04-01T02:00:01.000000Z"
    );
    assert_eq!(
        history.sessions[0].ended_at.as_deref(),
        Some("2020-04-01T02:00:01.600000Z")
    );
    assert_eq!(history.sessions[0].actor_id, actor);
    assert!(history.sessions[0].edited);
    assert_eq!(
        reopened
            .query_one(
                "SELECT count(*) FROM item_cells WHERE column_id=$1",
                &[&column]
            )
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn dependency_edges_reject_transitive_and_concurrent_cycles() {
    use std::sync::Barrier;
    use store::{
        CellValue, ColumnError, ColumnKind, ColumnState, ConnectionError, SaveBoardConnections,
    };

    let config = test_config();
    let schema = format!("dependency_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();

    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let column = Uuid::new_v4();
    let [first, middle, last, left, right] =
        std::array::from_fn(|_| ItemId::new(Uuid::new_v4()).unwrap());
    let mut seed = Board::new(board);
    for (item, title) in [
        (first, "First"),
        (middle, "Middle"),
        (last, "Last"),
        (left, "Left"),
        (right, "Right"),
    ] {
        seed.add_item(item, title).unwrap();
    }
    store::create_board(&mut db, &seed).unwrap();

    let mut tx = db.transaction().unwrap();
    let board_revision = store::read_column_structure(&mut tx, board)
        .unwrap()
        .board_revision;
    let new_dependency = |id, board_revision| store::CreateColumn {
        id,
        board_revision,
        column_revision: 0,
        title: "Dependency".into(),
        kind: ColumnKind::Dependency,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    store::create_column(&mut tx, board, &new_dependency(column, board_revision)).unwrap();
    tx.commit().unwrap();

    let allowed = [board.as_uuid()];
    let mut tx = db.transaction().unwrap();
    for (item, predecessor) in [(first, middle), (middle, last)] {
        let input = SaveBoardConnections::new(1, 1, vec![predecessor.as_uuid()]);
        store::save_board_connections(&mut tx, board, column, item, &input, &allowed).unwrap();
    }
    for rejected in [first, last] {
        let input = SaveBoardConnections::new(1, 1, vec![rejected.as_uuid()]);
        assert!(matches!(
            store::save_board_connections(&mut tx, board, column, last, &input, &allowed),
            Err(ConnectionError::DependencyCycle)
        ));
    }
    tx.commit().unwrap();

    let ready = Barrier::new(2);
    let race = |item: ItemId, predecessor: ItemId| {
        let mut client = reconnect(&config, &schema);
        let mut tx = client.transaction().unwrap();
        ready.wait();
        let input = SaveBoardConnections::new(1, 1, vec![predecessor.as_uuid()]);
        match store::save_board_connections(&mut tx, board, column, item, &input, &allowed) {
            Ok(cell) => {
                assert_eq!(cell.item_revision, 2);
                tx.commit().unwrap();
                true
            }
            Err(ConnectionError::DependencyCycle) => false,
            error => panic!("expected one cycle rejection, got {error:?}"),
        }
    };
    let (left_saved, right_saved) = std::thread::scope(|scope| {
        let opposite = scope.spawn(|| race(right, left));
        (race(left, right), opposite.join().unwrap())
    });
    assert_ne!(left_saved, right_saved);

    let mut reopened = reconnect(&config, &schema);
    let grid = store::read_columns(&mut reopened, board).unwrap();
    let dependency = grid
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    assert_eq!(
        dependency.connection_config,
        Some(store::ConnectionConfig::new(allowed.to_vec(), true))
    );
    let upstream_count = [1, 1, 0, u64::from(left_saved), u64::from(right_saved)];
    for (item, expected_count) in [first, middle, last, left, right]
        .into_iter()
        .zip(upstream_count)
    {
        let value = grid
            .cells
            .iter()
            .find(|cell| cell.item_id == item.as_uuid() && cell.column_id == column)
            .unwrap();
        assert_eq!(value.revision, 1 + expected_count as i64);
        assert!(
            matches!(&value.value, CellValue::Dependency(cell) if cell.total_count == expected_count)
        );
    }
    assert_eq!(
        reopened
            .query_one(
                "SELECT count(*) FROM item_cells WHERE column_id=$1",
                &[&column]
            )
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    let mut tx = reopened.transaction().unwrap();
    let revision = grid.board_revision;
    let replacement = Uuid::new_v4();
    store::change_column_state(&mut tx, board, column, revision, ColumnState::Hidden).unwrap();
    assert!(matches!(
        store::create_column(&mut tx, board, &new_dependency(replacement, revision + 1)),
        Err(ColumnError::DependencyExists)
    ));
    store::change_column_state(&mut tx, board, column, revision + 1, ColumnState::Active).unwrap();
    store::change_column_state(&mut tx, board, column, revision + 2, ColumnState::Deleted).unwrap();
    store::create_column(&mut tx, board, &new_dependency(replacement, revision + 3)).unwrap();
    assert!(matches!(
        store::change_column_state(&mut tx, board, column, revision + 4, ColumnState::Active),
        Err(ColumnError::DependencyExists)
    ));
    assert_eq!(
        tx.query_one(
            "SELECT count(*) FROM item_connections WHERE column_id=$1",
            &[&column],
        )
        .unwrap()
        .get::<_, i64>(0),
        3
    );
    tx.commit().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn connections_settings_selection_noops_conflicts_unavailable_and_rollback() {
    use store::{ConnectionConfig, ConnectionError, SaveBoardConnections};
    let config = test_config();
    let schema = format!("connections_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(9501)).unwrap();
    let other = BoardId::new(Uuid::from_u128(9502)).unwrap();
    let item = ItemId::new(Uuid::from_u128(9510)).unwrap();
    let first = ItemId::new(Uuid::from_u128(9511)).unwrap();
    let second = ItemId::new(Uuid::from_u128(9512)).unwrap();
    let column = Uuid::from_u128(9520);
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let mut targets = Board::new(other);
    targets.add_item(first, "Ink").unwrap();
    targets.add_item(second, "Paint").unwrap();
    store::create_board(&mut db, &targets).unwrap();
    let revision: i64 = db
        .query_one(
            "SELECT revision FROM boards WHERE id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    let mut definition = store::CreateColumn {
        id: column,
        board_revision: revision,
        column_revision: 0,
        title: "Connect boards".into(),
        kind: store::ColumnKind::ConnectBoards,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let allowed = [board.as_uuid(), other.as_uuid()];
    let mut rejected = db.transaction().unwrap();
    assert!(matches!(
        store::configure_connections(
            &mut rejected,
            board,
            &definition,
            &ConnectionConfig::new(vec![other.as_uuid(), other.as_uuid()], true),
            false
        ),
        Err(store::ColumnError::Invalid)
    ));
    assert!(matches!(
        store::configure_connections(
            &mut rejected,
            board,
            &definition,
            &ConnectionConfig::new(vec![Uuid::from_u128(999999)], true),
            false
        ),
        Err(store::ColumnError::Invalid)
    ));
    rejected.rollback().unwrap();
    assert_eq!(
        db.query_one("SELECT count(*) FROM board_columns WHERE id=$1", &[&column])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    assert_eq!(
        db.query_one(
            "SELECT revision FROM boards WHERE id=$1",
            &[&board.as_uuid()]
        )
        .unwrap()
        .get::<_, i64>(0),
        revision
    );
    let mut tx = db.transaction().unwrap();
    store::configure_connections(
        &mut tx,
        board,
        &definition,
        &ConnectionConfig::new(allowed.to_vec(), true),
        false,
    )
    .unwrap();
    // Lost create acknowledgement cannot change accepted settings on UUID replay.
    store::configure_connections(
        &mut tx,
        board,
        &definition,
        &ConnectionConfig::new(Vec::new(), false),
        false,
    )
    .unwrap();
    let table = store::read_columns(&mut tx, board).unwrap();
    assert_eq!(
        table
            .columns
            .iter()
            .find(|c| c.id == column)
            .unwrap()
            .connection_config,
        Some(ConnectionConfig::new(allowed.to_vec(), true))
    );
    assert!(
        matches!(&table.cells.iter().find(|c| c.column_id==column).unwrap().value, store::CellValue::ConnectBoards(cell) if cell.total_count==0)
    );
    assert!(matches!(
        store::save_board_connections(
            &mut tx,
            board,
            column,
            item,
            &SaveBoardConnections::new(1, 1, vec![first.as_uuid()]),
            &[]
        ),
        Err(ConnectionError::Invalid)
    ));
    let accepted = store::save_board_connections(
        &mut tx,
        board,
        column,
        item,
        &SaveBoardConnections::new(
            1,
            1,
            vec![second.as_uuid(), first.as_uuid(), item.as_uuid()],
        ),
        &allowed,
    )
    .unwrap();
    assert_eq!((accepted.item_revision, accepted.total_count), (2, 3));
    // Cold projection has UUID order, not submission order, and self-links are valid.
    assert_eq!(
        accepted.links.iter().map(|l| l.item_id).collect::<Vec<_>>(),
        vec![item.as_uuid(), first.as_uuid(), second.as_uuid()]
    );
    let reordered = store::save_board_connections(
        &mut tx,
        board,
        column,
        item,
        &SaveBoardConnections::new(
            2,
            1,
            vec![item.as_uuid(), second.as_uuid(), first.as_uuid()],
        ),
        &allowed,
    )
    .unwrap();
    assert_eq!(reordered.item_revision, 2);
    assert!(matches!(
        store::save_board_connections(
            &mut tx,
            board,
            column,
            item,
            &SaveBoardConnections::new(1, 1, Vec::new()),
            &allowed
        ),
        Err(ConnectionError::Conflict)
    ));
    assert!(matches!(
        store::save_board_connections(
            &mut tx,
            board,
            column,
            item,
            &SaveBoardConnections::new(2, 1, vec![first.as_uuid(), first.as_uuid()]),
            &allowed
        ),
        Err(ConnectionError::Invalid)
    ));
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            column,
            item,
            2,
            store::CellValue::ConnectBoards(accepted.clone())
        ),
        Err(store::ColumnError::Invalid)
    ));
    tx.commit().unwrap();
    // An unrelated accepted name write need not invalidate this field's baseline.
    db.execute(
        "UPDATE board_items SET title='Sketch renamed',revision=revision+1 WHERE id=$1",
        &[&item.as_uuid()],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let accepted = store::save_board_connections(
        &mut tx,
        board,
        column,
        item,
        &SaveBoardConnections::new(2, 1, vec![first.as_uuid()]),
        &allowed,
    )
    .unwrap();
    assert_eq!(accepted.item_revision, 4);
    tx.commit().unwrap();
    // Removing a board setting preserves existing edges and does not bump the item.
    definition.board_revision = revision + 1;
    definition.column_revision = 1;
    let mut tx = db.transaction().unwrap();
    store::configure_connections(
        &mut tx,
        board,
        &definition,
        &ConnectionConfig::new(vec![board.as_uuid()], false),
        false,
    )
    .unwrap();
    assert_eq!(
        store::read_connection_cell(&mut tx, board, column, item)
            .unwrap()
            .total_count,
        1
    );
    tx.commit().unwrap();
    db.execute(
        "UPDATE board_items SET state=1 WHERE id=$1",
        &[&first.as_uuid()],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let unavailable = store::read_connection_cell(&mut tx, board, column, item).unwrap();
    assert_eq!(unavailable.links[0].item_name, "Unavailable item");
    assert!(!unavailable.links[0].available);
    // Retain an unavailable, no-longer-configured selection; only additions are checked.
    assert_eq!(
        store::save_board_connections(
            &mut tx,
            board,
            column,
            item,
            &SaveBoardConnections::new(4, 2, vec![first.as_uuid()]),
            &[]
        )
        .unwrap()
        .item_revision,
        4
    );
    assert!(matches!(
        store::save_board_connections(
            &mut tx,
            board,
            column,
            item,
            &SaveBoardConnections::new(4, 2, vec![first.as_uuid(), item.as_uuid()]),
            &allowed
        ),
        Err(ConnectionError::Invalid)
    ));
    assert!(matches!(
        store::save_board_connections(
            &mut tx,
            board,
            column,
            item,
            &SaveBoardConnections::new(4, 1, Vec::new()),
            &allowed
        ),
        Err(ConnectionError::Conflict)
    ));
    let clear = store::save_board_connections(
        &mut tx,
        board,
        column,
        item,
        &SaveBoardConnections::new(4, 2, Vec::new()),
        &[],
    )
    .unwrap();
    assert_eq!((clear.total_count, clear.item_revision), (0, 5));
    tx.rollback().unwrap();
    assert_eq!(
        store::read_connection_cell(&mut db, board, column, item)
            .unwrap()
            .total_count,
        1
    );
    // Replacing with a self-link is permitted in single mode; another board is not configured.
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_board_connections(
            &mut tx,
            board,
            column,
            item,
            &SaveBoardConnections::new(4, 2, vec![second.as_uuid()]),
            &allowed
        ),
        Err(ConnectionError::Invalid)
    ));
    let replace = store::save_board_connections(
        &mut tx,
        board,
        column,
        item,
        &SaveBoardConnections::new(4, 2, vec![item.as_uuid()]),
        &allowed,
    )
    .unwrap();
    assert_eq!(replace.links[0].item_id, item.as_uuid());
    tx.commit().unwrap();
    // Commit-time rejection must roll back the new edge AND item/field stamps.
    db.batch_execute("CREATE FUNCTION reject_connection_commit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic commit rejection'; END $$;
        CREATE CONSTRAINT TRIGGER reject_connection_commit AFTER INSERT ON item_connections DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION reject_connection_commit()").unwrap();
    db.execute(
        "UPDATE board_columns SET connected_board_ids=$2 WHERE id=$1",
        &[&column, &allowed.to_vec()],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    store::save_board_connections(
        &mut tx,
        board,
        column,
        item,
        &SaveBoardConnections::new(5, 2, vec![second.as_uuid()]),
        &allowed,
    )
    .unwrap();
    assert!(tx.commit().is_err());
    let after = store::read_connection_cell(&mut db, board, column, item).unwrap();
    assert_eq!(
        (after.item_revision, after.links[0].item_id),
        (5, item.as_uuid())
    );
    assert_eq!(
        db.query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&item.as_uuid(), &format!("cell:{column}")]
        )
        .unwrap()
        .get::<_, i64>(0),
        5
    );
    db.batch_execute("DROP TRIGGER reject_connection_commit ON item_connections; DROP FUNCTION reject_connection_commit()").unwrap();
    // Bounded grid/full-cell projections retain counts when old data exceeds the edit limit.
    db.execute("UPDATE board_columns SET allow_multiple_connections=true,connected_board_ids=$2 WHERE id=$1", &[&column,&allowed.to_vec()]).unwrap();
    for index in 0..101u128 {
        let target = Uuid::from_u128(9600 + index);
        db.execute(
            "INSERT INTO board_items(id,board_id,position,title) VALUES($1,$2,$3,'page')",
            &[&target, &other.as_uuid(), &(index as i64 + 10)],
        )
        .unwrap();
        db.execute("INSERT INTO item_connections(board_id,column_id,item_id,target_item_id) VALUES($1,$2,$3,$4)", &[&board.as_uuid(),&column,&item.as_uuid(),&target]).unwrap();
    }
    let full = store::read_connection_cell(&mut db, board, column, item).unwrap();
    assert_eq!(
        (full.links.len(), full.total_count, full.has_more),
        (100, 102, true)
    );
    let grid = store::read_columns(&mut db, board).unwrap();
    assert!(
        matches!(&grid.cells.iter().find(|c| c.column_id==column).unwrap().value,store::CellValue::ConnectBoards(cell) if cell.links.len()==5 && cell.total_count==102 && cell.has_more)
    );
    assert_eq!(
        db.query_one(
            "SELECT revision FROM board_items WHERE id=$1",
            &[&item.as_uuid()]
        )
        .unwrap()
        .get::<_, i64>(0),
        5
    );
    let mut tx = db.transaction().unwrap();
    let baseline = store::read_columns(&mut tx, board).unwrap().board_revision;
    store::change_column_state(&mut tx, board, column, baseline, store::ColumnState::Hidden)
        .unwrap();
    assert!(matches!(
        store::read_connection_cell(&mut tx, board, column, item),
        Err(ConnectionError::Missing)
    ));
    let hidden = store::read_columns(&mut tx, board).unwrap();
    assert!(hidden.cells.iter().all(|cell| cell.column_id != column));
    assert!(
        hidden
            .hidden_columns
            .iter()
            .any(|entry| entry.id == column && entry.connection_config.is_some())
    );
    store::change_column_state(
        &mut tx,
        board,
        column,
        hidden.board_revision,
        store::ColumnState::Active,
    )
    .unwrap();
    assert_eq!(
        store::read_connection_cell(&mut tx, board, column, item)
            .unwrap()
            .total_count,
        102
    );
    tx.commit().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn files_assets_replay_revisions_owner_paging_lifecycle_and_rollback() {
    use store::{CellValue, FileError, RemoveColumnFile, UploadColumnFile};
    let config = test_config();
    let schema = format!("files_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(9101)).unwrap();
    let item = ItemId::new(Uuid::from_u128(9102)).unwrap();
    let column = Uuid::from_u128(9103);
    let actor = Uuid::from_u128(9104);
    let other = Uuid::from_u128(9105);
    let mut seed = Board::new(board);
    seed.add_item(item, "Review").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute("INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,'Files','files',1)",&[&column,&board.as_uuid()]).unwrap();
    let id = Uuid::from_u128(9110);
    let upload = UploadColumnFile::new(
        id,
        "C:\\selected\\raw\r\n.pdf".into(),
        b"%PDF-original".to_vec(),
        1,
        1,
    );
    let mut tx = db.transaction().unwrap();
    let accepted = store::upload_file(&mut tx, board, column, item, actor, &upload).unwrap();
    assert_eq!(accepted.name, "raw__.pdf");
    assert_eq!(accepted.content_type, "application/pdf");
    assert_eq!(
        store::upload_file(&mut tx, board, column, item, actor, &upload).unwrap(),
        accepted
    );
    let page = store::read_files(&mut tx, board, column, item, 0).unwrap();
    assert_eq!(
        (page.total_count, page.item_revision, page.column_revision),
        (1, 2, Some(1))
    );
    assert_eq!(
        store::current_cell(&mut tx, board, column, item)
            .unwrap()
            .value,
        CellValue::Files(1)
    );
    assert_eq!(
        store::read_file(&mut tx, board, column, item, id).unwrap(),
        upload.content
    );
    assert!(matches!(
        store::save_cell(&mut tx, board, column, item, 2, CellValue::Files(0)),
        Err(store::ColumnError::Invalid)
    ));
    assert!(matches!(
        store::remove_file(
            &mut tx,
            board,
            column,
            item,
            id,
            other,
            false,
            RemoveColumnFile::new(2, 1)
        ),
        Err(FileError::Forbidden)
    ));
    assert!(matches!(
        store::remove_file(
            &mut tx,
            board,
            column,
            item,
            id,
            actor,
            false,
            RemoveColumnFile::new(1, 1)
        ),
        Err(FileError::Conflict)
    ));
    let mut wrong = upload.clone();
    wrong.content.push(0);
    assert!(matches!(
        store::upload_file(&mut tx, board, column, item, actor, &wrong),
        Err(FileError::Conflict)
    ));
    wrong = upload.clone();
    wrong.column_revision = 2;
    assert!(matches!(
        store::upload_file(&mut tx, board, column, item, actor, &wrong),
        Err(FileError::Conflict)
    ));
    assert!(matches!(
        store::upload_file(&mut tx, board, column, item, other, &upload),
        Err(FileError::Conflict)
    ));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    store::remove_file(
        &mut tx,
        board,
        column,
        item,
        id,
        other,
        true,
        RemoveColumnFile::new(2, 1),
    )
    .unwrap();
    // Removal replay is idempotent, but a deleted upload identity is never reusable.
    store::remove_file(
        &mut tx,
        board,
        column,
        item,
        id,
        other,
        true,
        RemoveColumnFile::new(2, 1),
    )
    .unwrap();
    assert!(matches!(
        store::upload_file(&mut tx, board, column, item, actor, &upload),
        Err(FileError::Conflict)
    ));
    assert!(matches!(
        store::read_file(&mut tx, board, column, item, id),
        Err(FileError::Missing)
    ));
    assert_eq!(
        store::read_files(&mut tx, board, column, item, 0)
            .unwrap()
            .item_revision,
        3
    );
    tx.commit().unwrap();
    assert_eq!(
        db.query_one("SELECT content FROM column_files WHERE id=$1", &[&id])
            .unwrap()
            .get::<_, Vec<u8>>(0),
        upload.content
    );
    // An imported post-associated asset is detached, not deleted or destroyed.
    let shared = Uuid::from_u128(9111);
    db.execute("INSERT INTO column_files(id,board_id,item_id,column_id,original_column_id,owner_id,name,size,content_type,content,post_id)
        VALUES($1,$2,$3,$4,$4,$5,'shared',3,'application/octet-stream',$6,$7)",&[&shared,&board.as_uuid(),&item.as_uuid(),&column,&actor,&vec![1u8,2,3],&Uuid::from_u128(9199)]).unwrap();
    let mut tx = db.transaction().unwrap();
    store::remove_file(
        &mut tx,
        board,
        column,
        item,
        shared,
        actor,
        false,
        RemoveColumnFile::new(3, 1),
    )
    .unwrap();
    tx.commit().unwrap();
    let row = db
        .query_one(
            "SELECT column_id,deleted,content FROM column_files WHERE id=$1",
            &[&shared],
        )
        .unwrap();
    assert_eq!(row.get::<_, Option<Uuid>>(0), None);
    assert!(!row.get::<_, bool>(1));
    assert_eq!(row.get::<_, Vec<u8>>(2), [1, 2, 3]);
    // Rollback retains neither bytes, count nor the item/field revision advance.
    let abandoned = Uuid::from_u128(9112);
    let mut tx = db.transaction().unwrap();
    store::upload_file(
        &mut tx,
        board,
        column,
        item,
        actor,
        &UploadColumnFile::new(abandoned, "rollback".into(), vec![1], 4, 1),
    )
    .unwrap();
    tx.rollback().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM column_files WHERE id=$1",
            &[&abandoned]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    assert_eq!(
        db.query_one(
            "SELECT revision FROM board_items WHERE id=$1",
            &[&item.as_uuid()]
        )
        .unwrap()
        .get::<_, i64>(0),
        4
    );
    assert_eq!(
        db.query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&item.as_uuid(), &format!("cell:{column}")]
        )
        .unwrap()
        .get::<_, i64>(0),
        4
    );
    // Fixed-size pages have newest-first ordering and UUID ties, never OFFSET ambiguity.
    let mut ids = Vec::new();
    for index in 0..52u128 {
        let file = Uuid::from_u128(9200 + index);
        ids.push(file);
        db.execute("INSERT INTO column_files(id,board_id,item_id,column_id,original_column_id,owner_id,name,size,content_type,content,created_at)
            VALUES($1,$2,$3,$4,$4,$5,'page',1,'application/octet-stream',$6,'2026-11-30T00:00:00Z')",&[&file,&board.as_uuid(),&item.as_uuid(),&column,&actor,&vec![1u8]]).unwrap();
    }
    let mut tx = db.transaction().unwrap();
    let first = store::read_files(&mut tx, board, column, item, 0).unwrap();
    let second = store::read_files(&mut tx, board, column, item, 50).unwrap();
    assert_eq!(
        first.files.iter().map(|file| file.id).collect::<Vec<_>>(),
        ids[..50]
    );
    assert_eq!(
        second.files.iter().map(|file| file.id).collect::<Vec<_>>(),
        ids[50..]
    );
    assert_eq!(
        (first.total_count, first.has_more, second.has_more),
        (52, true, false)
    );
    assert!(matches!(
        store::read_files(&mut tx, board, column, item, 1),
        Err(FileError::Invalid)
    ));
    let columns = store::read_columns(&mut tx, board).unwrap();
    assert!(
        columns
            .cells
            .iter()
            .any(|cell| cell.column_id == column && cell.value == CellValue::Files(52))
    );
    tx.commit().unwrap();
    for sql in [
        "UPDATE board_columns SET state=1 WHERE kind='files'",
        "UPDATE board_items SET state=1",
        "UPDATE board_groups SET active=false",
    ] {
        db.batch_execute(sql).unwrap();
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            store::read_files(&mut tx, board, column, item, 0),
            Err(FileError::Missing)
        ));
        tx.rollback().unwrap();
        db.batch_execute("UPDATE board_columns SET state=0; UPDATE board_items SET state=0; UPDATE board_groups SET active=true")
            .unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        store::read_files(&mut tx, board, column, item, 0)
            .unwrap()
            .total_count,
        52
    );
    tx.commit().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn hour_upgrade_preserves_minute_text_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("hour_upgrade_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    for (index, migration) in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
        include_str!("../migrations/0022_shared_cell_revision.sql"),
        include_str!("../migrations/0023_columns_and_cells.sql"),
        include_str!("../migrations/0024_number_cells.sql"),
        include_str!("../migrations/0025_checkbox_cells.sql"),
        include_str!("../migrations/0026_date_cells.sql"),
        include_str!("../migrations/0027_personal_date_presentation.sql"),
        include_str!("../migrations/0028_long_text_cells.sql"),
        include_str!("../migrations/0029_rating_cells.sql"),
        include_str!("../migrations/0030_color_picker_cells.sql"),
        include_str!("../migrations/0031_link_cells.sql"),
        include_str!("../migrations/0032_email_cells.sql"),
        include_str!("../migrations/0033_phone_cells.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(1_481)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(1_482)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_483)).unwrap();
    let actor = Uuid::from_u128(1_485);
    let hour = Uuid::from_u128(1_499);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&board.as_uuid(),&status,&sketch.as_uuid()]).unwrap();
    for (position, kind) in [
        "text",
        "number",
        "checkbox",
        "date",
        "long_text",
        "rating",
        "color_picker",
        "link",
        "email",
        "phone",
    ]
    .into_iter()
    .enumerate()
    {
        let column = Uuid::from_u128(1_486 + position as u128);
        db.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,$3,$3,$4)",
            &[&board.as_uuid(), &column, &kind, &(position as i64 + 1)],
        )
        .unwrap();
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,number_value,checked_value,date_value,time_value,link_url,link_text,revision) VALUES($1,$2,$3,$4,CASE WHEN $4 IN ('text','long_text') THEN E'  keep\\r\\nmultiline\\t  ' WHEN $4='color_picker' THEN '#aBcD09' WHEN $4='email' THEN 'Review+Tag@Example.INVALID' WHEN $4='phone' THEN '  +61 (0)7 5550 0100 #*  ' END,CASE WHEN $4='number' THEN 12.50 WHEN $4='rating' THEN 3.00 END,CASE WHEN $4='checkbox' THEN true END,CASE WHEN $4='date' THEN DATE '2026-11-22' END,CASE WHEN $4='date' THEN TIME '13:15:07' END,CASE WHEN $4='link' THEN '  www.Example.COM/raw  ' END,CASE WHEN $4='link' THEN ' Caption ' WHEN $4='email' THEN '' WHEN $4='phone' THEN 'AU' END,1)", &[&board.as_uuid(),&column,&sketch.as_uuid(),&kind]).unwrap();
    }
    db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value) VALUES($1,$2,1,$3,'Review','name','Before','Sketch')", &[&board.as_uuid(),&sketch.as_uuid(),&actor]).unwrap();
    let old_rows = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_agg(jsonb_strip_nulls(to_jsonb(c))||jsonb_build_object('xmin',c.xmin::text,'number_text',c.number_value::text) ORDER BY column_id,item_id)::text FROM item_cells c WHERE board_id=$1 AND column_id<>$2", &[&board.as_uuid(),&hour]).unwrap().get(0)
    };
    let original_rows = old_rows(&mut db);
    let original_history: Uuid = db
        .query_one("SELECT id FROM item_activity", &[])
        .unwrap()
        .get(0);
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    assert_eq!(old_rows(&mut db), original_rows);
    assert_current_migrations(&mut db);
    let definition = CreateColumn {
        id: hour,
        board_revision: 1,
        column_revision: 0,
        title: "Hour".into(),
        kind: ColumnKind::Hour,
        position: 11,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) = store::save_cell(tx, board, hour, item, 1, CellValue::Hour(value))?;
        let durable = store::current_cell(tx, board, hour, item)?;
        history::record_cell_change(
            tx,
            board,
            hour,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some("01:00".into()))
            .unwrap()
            .revision,
        2
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, hour, sketch)
            .unwrap()
            .value,
        CellValue::Hour(Some("01:00".into()))
    );
    let mut tx = db.transaction().unwrap();
    let entries = history::entries(&mut tx, board, sketch).unwrap();
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().any(|entry| entry.id == original_history));
    assert_eq!(history::entries(&mut tx, board, ink).unwrap().len(), 2);
    tx.rollback().unwrap();
    let snapshot = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_build_object('items',(SELECT jsonb_agg(to_jsonb(i)||jsonb_build_object('xmin',i.xmin::text) ORDER BY id) FROM board_items i),'cells',(SELECT jsonb_agg(to_jsonb(c)||jsonb_build_object('xmin',c.xmin::text,'number_text',c.number_value::text) ORDER BY column_id,item_id) FROM item_cells c),'stamps',(SELECT jsonb_agg(to_jsonb(s) ORDER BY item_id,field) FROM item_field_revisions s),'activity',(SELECT jsonb_agg(to_jsonb(a) ORDER BY id) FROM item_activity a))::text",&[]).unwrap().get(0)
    };
    let stable = snapshot(&mut db);
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some("01:00".into()))
            .unwrap()
            .revision,
        2
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    for accepted in ["00:00", "23:59", "09:07", "13:42"] {
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            write(&mut tx, sketch, Some(accepted.into())).unwrap().value,
            CellValue::Hour(Some(accepted.into()))
        );
        tx.rollback().unwrap();
    }
    for invalid in [
        "",
        " ",
        "1:00",
        "01:0",
        "24:00",
        "23:60",
        "-1:00",
        "+1:00",
        "13:42:00",
        "00:00:01",
        " 13:42",
        "13:42 ",
        "13:42\n",
        "13:42\0",
        "01.00",
        "01：00",
        "０１:００",
        "١٣:٤٢",
        "\u{200e}13:42",
        "13:42Z",
        "1 PM",
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(
            matches!(
                write(&mut tx, sketch, Some(invalid.into())),
                Err(ColumnError::HourFormat)
            ),
            "{invalid:?}"
        );
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(&mut tx, sketch, Some("1".repeat(100_001))),
        Err(ColumnError::HourFormat)
    ));
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            hour,
            sketch,
            1,
            CellValue::Text(Some("13:42".into()))
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    for sql in [
        "UPDATE item_cells SET link_text='label' WHERE kind='hour'",
        "UPDATE item_cells SET number_value=1 WHERE kind='hour'",
        "UPDATE item_cells SET time_value=TIME '13:42' WHERE kind='hour'",
        "UPDATE item_cells SET link_url='mixed' WHERE kind='phone'",
        "UPDATE item_cells SET number_value=6 WHERE kind='rating'",
        "UPDATE item_cells SET text_value='#abc' WHERE kind='color_picker'",
    ] {
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            tx.batch_execute(sql).unwrap_err().code(),
            Some(&SqlState::CHECK_VIOLATION)
        );
        tx.rollback().unwrap();
    }
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_hour_review CHECK(kind<>'hour' OR text_value IS DISTINCT FROM '13:42')").unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        matches!(write(&mut tx,sketch,Some("13:42".into())),Err(ColumnError::Database(error)) if error.code()==Some(&SqlState::CHECK_VIOLATION))
    );
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT hour_commit_failure UNIQUE(column_id,text_value) DEFERRABLE INITIALLY DEFERRED").unwrap();
    let mut tx = db.transaction().unwrap();
    write(&mut tx, sketch, Some("12:15".into())).unwrap();
    write(&mut tx, ink, Some("12:15".into())).unwrap();
    assert_eq!(
        tx.commit().unwrap_err().code(),
        Some(&SqlState::UNIQUE_VIOLATION)
    );
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells DROP CONSTRAINT reject_hour_review; ALTER TABLE item_cells DROP CONSTRAINT hour_commit_failure").unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some("13:42".into()))
            .unwrap()
            .revision,
        3
    );
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 4);
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 4);
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(
        store::current_cell(&mut db, board, hour, sketch)
            .unwrap()
            .value,
        CellValue::Hour(None)
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        6
    );
    assert_eq!(old_rows(&mut db), original_rows);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn phone_upgrade_keeps_raw_number_country_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, PhoneValue};
    let config = test_config();
    let schema = format!("phone_upgrade_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    for (index, migration) in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
        include_str!("../migrations/0022_shared_cell_revision.sql"),
        include_str!("../migrations/0023_columns_and_cells.sql"),
        include_str!("../migrations/0024_number_cells.sql"),
        include_str!("../migrations/0025_checkbox_cells.sql"),
        include_str!("../migrations/0026_date_cells.sql"),
        include_str!("../migrations/0027_personal_date_presentation.sql"),
        include_str!("../migrations/0028_long_text_cells.sql"),
        include_str!("../migrations/0029_rating_cells.sql"),
        include_str!("../migrations/0030_color_picker_cells.sql"),
        include_str!("../migrations/0031_link_cells.sql"),
        include_str!("../migrations/0032_email_cells.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(1_281)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(1_282)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_283)).unwrap();
    let actor = Uuid::from_u128(1_285);
    let phone = Uuid::from_u128(1_295);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&board.as_uuid(),&status,&sketch.as_uuid()]).unwrap();
    for (position, kind) in [
        "text",
        "number",
        "checkbox",
        "date",
        "long_text",
        "rating",
        "color_picker",
        "link",
        "email",
    ]
    .into_iter()
    .enumerate()
    {
        let column = Uuid::from_u128(1_286 + position as u128);
        db.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,$3,$3,$4)",
            &[&board.as_uuid(), &column, &kind, &(position as i64 + 1)],
        )
        .unwrap();
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,number_value,checked_value,date_value,time_value,link_url,link_text,revision) VALUES($1,$2,$3,$4,CASE WHEN $4 IN ('text','long_text') THEN E'  keep\\r\\nmultiline\\t  ' WHEN $4='color_picker' THEN '#aBcD09' WHEN $4='email' THEN 'Review+Tag@Example.INVALID' END,CASE WHEN $4='number' THEN 12.50 WHEN $4='rating' THEN 3.00 END,CASE WHEN $4='checkbox' THEN true END,CASE WHEN $4='date' THEN DATE '2026-11-22' END,CASE WHEN $4='date' THEN TIME '13:15:07' END,CASE WHEN $4='link' THEN '  www.Example.COM/raw  ' END,CASE WHEN $4='link' THEN ' Caption ' WHEN $4='email' THEN '' END,1)", &[&board.as_uuid(),&column,&sketch.as_uuid(),&kind]).unwrap();
    }
    db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value) VALUES($1,$2,1,$3,'Review','name','Before','Sketch')", &[&board.as_uuid(),&sketch.as_uuid(),&actor]).unwrap();
    let other_rows = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_agg(jsonb_strip_nulls(to_jsonb(c))||jsonb_build_object('xmin',c.xmin::text,'number_text',c.number_value::text) ORDER BY column_id,item_id)::text FROM item_cells c WHERE board_id=$1 AND column_id<>$2", &[&board.as_uuid(),&phone]).unwrap().get(0)
    };
    let original_rows = other_rows(&mut db);
    let original_history: Uuid = db
        .query_one("SELECT id FROM item_activity", &[])
        .unwrap()
        .get(0);
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    assert_eq!(other_rows(&mut db), original_rows);
    assert_current_migrations(&mut db);
    let definition = CreateColumn {
        id: phone,
        board_revision: 1,
        column_revision: 0,
        title: "Phone".into(),
        kind: ColumnKind::Phone,
        position: 10,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) =
            store::save_cell(tx, board, phone, item, 1, CellValue::Phone(value))?;
        let durable = store::current_cell(tx, board, phone, item)?;
        history::record_cell_change(
            tx,
            board,
            phone,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let number = "  +61 (0)7 5550 0100 #*  ";
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(
            &mut tx,
            sketch,
            Some(PhoneValue::new(number.into(), Some("AU".into())))
        )
        .unwrap()
        .revision,
        2
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, phone, sketch)
            .unwrap()
            .value,
        CellValue::Phone(Some(PhoneValue::new(number.into(), Some("AU".into()))))
    );
    let mut tx = db.transaction().unwrap();
    let entries = history::entries(&mut tx, board, sketch).unwrap();
    assert_eq!(entries.len(), 5);
    assert!(entries.iter().any(|entry| entry.id == original_history));
    assert_eq!(history::entries(&mut tx, board, ink).unwrap().len(), 2);
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some(PhoneValue::new(number.into(), None)))
            .unwrap()
            .revision,
        3
    );
    tx.commit().unwrap();
    let snapshot = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_build_object('items',(SELECT jsonb_agg(to_jsonb(i)||jsonb_build_object('xmin',i.xmin::text) ORDER BY id) FROM board_items i),'cells',(SELECT jsonb_agg(to_jsonb(c)||jsonb_build_object('xmin',c.xmin::text,'number_text',c.number_value::text) ORDER BY column_id,item_id) FROM item_cells c),'stamps',(SELECT jsonb_agg(to_jsonb(s) ORDER BY item_id,field) FROM item_field_revisions s),'activity',(SELECT jsonb_agg(to_jsonb(a) ORDER BY id) FROM item_activity a))::text",&[]).unwrap().get(0)
    };
    let stable = snapshot(&mut db);
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some(PhoneValue::new(number.into(), None)))
            .unwrap()
            .revision,
        3
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    for invalid in [
        "",
        "  ",
        "ABC",
        "１２３",
        "١٢٣",
        "1\n",
        "1\r",
        "1\t",
        "1\0",
        "1\u{0080}",
        "1\u{009f}",
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(
            matches!(
                write(
                    &mut tx,
                    sketch,
                    Some(PhoneValue::new(invalid.into(), Some("AU".into())))
                ),
                Err(ColumnError::PhoneFormat)
            ),
            "{invalid:?}"
        );
        tx.rollback().unwrap();
    }
    for country in ["", "au", "A", "AUS", "ÄU", "A😀", " AU", "AU "] {
        let mut tx = db.transaction().unwrap();
        assert!(
            matches!(
                write(
                    &mut tx,
                    sketch,
                    Some(PhoneValue::new(number.into(), Some(country.into())))
                ),
                Err(ColumnError::PhoneCountry)
            ),
            "{country:?}"
        );
        tx.rollback().unwrap();
    }
    for accepted in [" 1é😀 ", "1\u{200b}", "1\u{00a0}", "e\u{0301}1", "☎1*#"] {
        let mut tx = db.transaction().unwrap();
        let value = PhoneValue::new(accepted.into(), Some("ZZ".into()));
        assert_eq!(
            write(&mut tx, sketch, Some(value.clone())).unwrap().value,
            CellValue::Phone(Some(value))
        );
        tx.rollback().unwrap();
    }
    let full = "1".repeat(100_000);
    let mut tx = db.transaction().unwrap();
    assert!(
        write(
            &mut tx,
            sketch,
            Some(PhoneValue::new(full.clone(), Some("AU".into())))
        )
        .is_ok()
    );
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(
            &mut tx,
            sketch,
            Some(PhoneValue::new(format!("1{full}"), None))
        ),
        Err(ColumnError::TextLimit)
    ));
    tx.rollback().unwrap();
    for (raw, country, error) in [
        (number.to_owned(), "A".repeat(1_001), 0),
        ("bad".into(), "A".repeat(1_001), 1),
        (format!("1{full}"), "AUS".into(), 2),
    ] {
        let mut tx = db.transaction().unwrap();
        let rejected = write(&mut tx, sketch, Some(PhoneValue::new(raw, Some(country))));
        assert!(match error {
            0 => matches!(rejected, Err(ColumnError::LinkFormat)),
            1 => matches!(rejected, Err(ColumnError::PhoneFormat)),
            _ => matches!(rejected, Err(ColumnError::PhoneCountry)),
        });
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(
            &mut tx,
            sketch,
            Some(PhoneValue::new(format!("{}😀", "1".repeat(999)), None))
        ),
        Err(ColumnError::HistoryEncoding)
    ));
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    for sql in [
        "UPDATE item_cells SET link_url='mixed' WHERE kind='phone'",
        "UPDATE item_cells SET link_text='AU' WHERE kind='phone' AND text_value IS NULL",
        "UPDATE item_cells SET number_value=6 WHERE kind='rating'",
        "UPDATE item_cells SET text_value='#abc' WHERE kind='color_picker'",
    ] {
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            tx.batch_execute(sql).unwrap_err().code(),
            Some(&SqlState::CHECK_VIOLATION)
        );
        tx.rollback().unwrap();
    }
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_phone_review CHECK(kind<>'phone' OR text_value IS DISTINCT FROM 'blocked1')").unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        matches!(write(&mut tx,sketch,Some(PhoneValue::new("blocked1".into(),None))),Err(ColumnError::Database(error)) if error.code()==Some(&SqlState::CHECK_VIOLATION))
    );
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT phone_commit_failure UNIQUE(column_id,text_value) DEFERRABLE INITIALLY DEFERRED").unwrap();
    let mut tx = db.transaction().unwrap();
    write(
        &mut tx,
        sketch,
        Some(PhoneValue::new("same1".into(), Some("AU".into()))),
    )
    .unwrap();
    write(&mut tx, ink, Some(PhoneValue::new("same1".into(), None))).unwrap();
    assert_eq!(
        tx.commit().unwrap_err().code(),
        Some(&SqlState::UNIQUE_VIOLATION)
    );
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells DROP CONSTRAINT reject_phone_review; ALTER TABLE item_cells DROP CONSTRAINT phone_commit_failure").unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(
            &mut tx,
            sketch,
            Some(PhoneValue::new("blocked1".into(), Some("AU".into())))
        )
        .unwrap()
        .revision,
        4
    );
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 5);
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 5);
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(
        store::current_cell(&mut db, board, phone, sketch)
            .unwrap()
            .value,
        CellValue::Phone(None)
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        10
    );
    assert_eq!(other_rows(&mut db), original_rows);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn email_upgrade_preserves_nullable_labels_nfc_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, EmailValue};
    let config = test_config();
    let schema = format!("email_upgrade_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    for (index, migration) in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
        include_str!("../migrations/0022_shared_cell_revision.sql"),
        include_str!("../migrations/0023_columns_and_cells.sql"),
        include_str!("../migrations/0024_number_cells.sql"),
        include_str!("../migrations/0025_checkbox_cells.sql"),
        include_str!("../migrations/0026_date_cells.sql"),
        include_str!("../migrations/0027_personal_date_presentation.sql"),
        include_str!("../migrations/0028_long_text_cells.sql"),
        include_str!("../migrations/0029_rating_cells.sql"),
        include_str!("../migrations/0030_color_picker_cells.sql"),
        include_str!("../migrations/0031_link_cells.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(1_181)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(1_182)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_183)).unwrap();
    let plain = ItemId::new(Uuid::from_u128(1_184)).unwrap();
    let actor = Uuid::from_u128(1_185);
    let email = Uuid::from_u128(1_194);
    let mut seed = Board::new(board);
    for (id, title) in [(sketch, "Sketch"), (ink, "Ink"), (plain, "Plain")] {
        seed.add_item(id, title).unwrap();
    }
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&board.as_uuid(),&status,&sketch.as_uuid()]).unwrap();
    for (position, kind) in [
        "text",
        "number",
        "checkbox",
        "date",
        "long_text",
        "rating",
        "color_picker",
        "link",
    ]
    .into_iter()
    .enumerate()
    {
        let column = Uuid::from_u128(1_186 + position as u128);
        db.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,$3,$3,$4)",
            &[&board.as_uuid(), &column, &kind, &(position as i64 + 1)],
        )
        .unwrap();
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,number_value,checked_value,date_value,time_value,link_url,link_text,revision) VALUES($1,$2,$3,$4,CASE WHEN $4 IN ('text','long_text') THEN E'  keep\\r\\nmultiline\\t  ' WHEN $4='color_picker' THEN '#aBcD09' END,CASE WHEN $4='number' THEN 12.50 WHEN $4='rating' THEN 3.00 END,CASE WHEN $4='checkbox' THEN true END,CASE WHEN $4='date' THEN DATE '2026-11-22' END,CASE WHEN $4='date' THEN TIME '13:15:07' END,CASE WHEN $4='link' THEN '  www.Example.COM/raw  ' END,CASE WHEN $4='link' THEN ' Caption ' END,1)", &[&board.as_uuid(),&column,&sketch.as_uuid(),&kind]).unwrap();
    }
    db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value) VALUES($1,$2,1,$3,'Review','name','Before','Sketch')", &[&board.as_uuid(),&sketch.as_uuid(),&actor]).unwrap();
    let other_rows = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_agg(jsonb_strip_nulls(to_jsonb(c))||jsonb_build_object('xmin',c.xmin::text,'number_text',c.number_value::text) ORDER BY column_id,item_id)::text FROM item_cells c WHERE board_id=$1 AND column_id<>$2", &[&board.as_uuid(),&email]).unwrap().get(0)
    };
    let original_rows = other_rows(&mut db);
    let original_history: Uuid = db
        .query_one("SELECT id FROM item_activity", &[])
        .unwrap()
        .get(0);
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    assert_eq!(other_rows(&mut db), original_rows);
    assert_current_migrations(&mut db);
    let definition = CreateColumn {
        id: email,
        board_revision: 1,
        column_revision: 0,
        title: "Email".into(),
        kind: ColumnKind::Email,
        position: 9,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) =
            store::save_cell(tx, board, email, item, 1, CellValue::Email(value))?;
        let durable = store::current_cell(tx, board, email, item)?;
        history::record_cell_change(
            tx,
            board,
            email,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let address = "Review+Tag@Example.INVALID";
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some(EmailValue::new(address.into(), None)))
            .unwrap()
            .revision,
        2
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    assert_eq!(
        write(
            &mut tx,
            plain,
            Some(EmailValue::new(
                "plain@example.invalid".into(),
                Some(String::new())
            ))
        )
        .unwrap()
        .revision,
        2
    );
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let entries = history::entries(&mut tx, board, sketch).unwrap();
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().any(|entry| entry.id == original_history));
    assert_eq!(history::entries(&mut tx, board, ink).unwrap().len(), 2);
    assert_eq!(history::entries(&mut tx, board, plain).unwrap().len(), 4);
    tx.rollback().unwrap();
    // Email's one-element versus two-element scalar values distinguish null
    // from an explicit empty label, unlike Link's coalescing comparison.
    for (label, revision) in [(Some(String::new()), 3), (None, 4)] {
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            write(
                &mut tx,
                sketch,
                Some(EmailValue::new(address.into(), label))
            )
            .unwrap()
            .revision,
            revision
        );
        tx.commit().unwrap();
    }
    let entries = history::entries(&mut db.transaction().unwrap(), board, sketch).unwrap();
    assert_eq!(entries.len(), 6);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.revision > 2 && entry.before.is_empty() && entry.after.is_empty())
            .count(),
        2
    );
    let snapshot = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_build_object('items',(SELECT jsonb_agg(to_jsonb(i)||jsonb_build_object('xmin',i.xmin::text) ORDER BY id) FROM board_items i),'cells',(SELECT jsonb_agg(to_jsonb(c)||jsonb_build_object('xmin',c.xmin::text,'number_text',c.number_value::text) ORDER BY column_id,item_id) FROM item_cells c),'stamps',(SELECT jsonb_agg(to_jsonb(s) ORDER BY item_id,field) FROM item_field_revisions s),'activity',(SELECT jsonb_agg(to_jsonb(a) ORDER BY id) FROM item_activity a))::text", &[]).unwrap().get(0)
    };
    let stable = snapshot(&mut db);
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some(EmailValue::new(address.into(), None)))
            .unwrap()
            .revision,
        4
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    for invalid in [
        "",
        " a@example.invalid",
        "a@example.invalid ",
        "Display <a@b>",
        ".a@b",
        "a..b@c",
        "a@b..c",
        "a\r\n@b",
        "e\u{301}@example.invalid",
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(
            matches!(
                write(&mut tx, sketch, Some(EmailValue::new(invalid.into(), None))),
                Err(ColumnError::EmailFormat)
            ),
            "{invalid:?}"
        );
        tx.rollback().unwrap();
    }
    for accepted in [
        "é@example.invalid",
        "\"quoted local\"@example.invalid",
        "x@[domain]",
        "a.@b.",
    ] {
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            write(
                &mut tx,
                sketch,
                Some(EmailValue::new(accepted.into(), None))
            )
            .unwrap()
            .value,
            CellValue::Email(Some(EmailValue::new(accepted.into(), None)))
        );
        tx.rollback().unwrap();
    }
    let full = format!("{}@b", "a".repeat(99_998));
    let mut tx = db.transaction().unwrap();
    assert!(
        write(
            &mut tx,
            sketch,
            Some(EmailValue::new(full.clone(), Some("😀".repeat(500))))
        )
        .is_ok()
    );
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(
            &mut tx,
            sketch,
            Some(EmailValue::new(format!("a{full}"), None))
        ),
        Err(ColumnError::TextLimit)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(
            &mut tx,
            sketch,
            Some(EmailValue::new(address.into(), Some("😀".repeat(501))))
        ),
        Err(ColumnError::LinkFormat)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(
            &mut tx,
            sketch,
            Some(EmailValue::new(format!("a{full}"), Some("a".repeat(1_001))))
        ),
        Err(ColumnError::LinkFormat)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(
            &mut tx,
            sketch,
            Some(EmailValue::new(
                format!("{}😀@example.invalid", "a".repeat(999)),
                None
            ))
        ),
        Err(ColumnError::HistoryEncoding)
    ));
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    for sql in [
        "UPDATE item_cells SET link_url='mixed' WHERE kind='email'",
        "UPDATE item_cells SET link_text='label only' WHERE kind='email' AND text_value IS NULL",
        "UPDATE item_cells SET number_value=6 WHERE kind='rating'",
        "UPDATE item_cells SET text_value='#abc' WHERE kind='color_picker'",
    ] {
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            tx.batch_execute(sql).unwrap_err().code(),
            Some(&SqlState::CHECK_VIOLATION)
        );
        tx.rollback().unwrap();
    }
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_email_review CHECK(kind<>'email' OR text_value IS DISTINCT FROM 'rejected@example.invalid')").unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        matches!(write(&mut tx, sketch, Some(EmailValue::new("rejected@example.invalid".into(), None))), Err(ColumnError::Database(error)) if error.code()==Some(&SqlState::CHECK_VIOLATION))
    );
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT email_commit_failure UNIQUE(column_id,text_value) DEFERRABLE INITIALLY DEFERRED").unwrap();
    let mut tx = db.transaction().unwrap();
    write(
        &mut tx,
        sketch,
        Some(EmailValue::new(
            "duplicate@example.invalid".into(),
            Some("Changed".into()),
        )),
    )
    .unwrap();
    write(
        &mut tx,
        ink,
        Some(EmailValue::new("duplicate@example.invalid".into(), None)),
    )
    .unwrap();
    assert_eq!(
        tx.commit().unwrap_err().code(),
        Some(&SqlState::UNIQUE_VIOLATION)
    );
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells DROP CONSTRAINT reject_email_review; ALTER TABLE item_cells DROP CONSTRAINT email_commit_failure").unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(
            &mut tx,
            sketch,
            Some(EmailValue::new(
                "rejected@example.invalid".into(),
                Some(" Caption ".into())
            ))
        )
        .unwrap()
        .revision,
        5
    );
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 6);
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 6);
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(
        store::current_cell(&mut db, board, email, sketch)
            .unwrap()
            .value,
        CellValue::Email(None)
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        10
    );
    assert_eq!(other_rows(&mut db), original_rows);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn link_upgrade_retains_exact_pairs_nullable_history_and_atomic_recovery() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, LinkValue};
    let config = test_config();
    let schema = format!("link_upgrade_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    for (index, migration) in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
        include_str!("../migrations/0022_shared_cell_revision.sql"),
        include_str!("../migrations/0023_columns_and_cells.sql"),
        include_str!("../migrations/0024_number_cells.sql"),
        include_str!("../migrations/0025_checkbox_cells.sql"),
        include_str!("../migrations/0026_date_cells.sql"),
        include_str!("../migrations/0027_personal_date_presentation.sql"),
        include_str!("../migrations/0028_long_text_cells.sql"),
        include_str!("../migrations/0029_rating_cells.sql"),
        include_str!("../migrations/0030_color_picker_cells.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(1_081)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(1_082)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_083)).unwrap();
    let plain = ItemId::new(Uuid::from_u128(1_084)).unwrap();
    let actor = Uuid::from_u128(1_085);
    let link = Uuid::from_u128(1_093);
    let mut seed = Board::new(board);
    for (id, title) in [(sketch, "Sketch"), (ink, "Ink"), (plain, "Plain")] {
        seed.add_item(id, title).unwrap();
    }
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&board.as_uuid(),&status,&sketch.as_uuid()]).unwrap();
    for (position, kind) in [
        "text",
        "number",
        "checkbox",
        "date",
        "long_text",
        "rating",
        "color_picker",
    ]
    .into_iter()
    .enumerate()
    {
        let column = Uuid::from_u128(1_086 + position as u128);
        db.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,$3,$3,$4)",
            &[&board.as_uuid(), &column, &kind, &(position as i64 + 1)],
        )
        .unwrap();
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,number_value,checked_value,date_value,time_value,revision) VALUES($1,$2,$3,$4,CASE WHEN $4 IN ('text','long_text') THEN E'  keep\\r\\nmultiline\\t  ' WHEN $4='color_picker' THEN '#aBcD09' END,CASE WHEN $4='number' THEN 12.50 WHEN $4='rating' THEN 3.00 END,CASE WHEN $4='checkbox' THEN true END,CASE WHEN $4='date' THEN DATE '2026-11-22' END,CASE WHEN $4='date' THEN TIME '13:15:07' END,1)", &[&board.as_uuid(),&column,&sketch.as_uuid(),&kind]).unwrap();
    }
    db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value) VALUES($1,$2,1,$3,'Review','name','Before','Sketch')", &[&board.as_uuid(),&sketch.as_uuid(),&actor]).unwrap();
    // Compare the pre-existing physical payload and row versions independently
    // of the new nullable columns that the migration necessarily adds.
    let other_rows = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_agg((jsonb_strip_nulls(to_jsonb(c))-'link_url'-'link_text')||jsonb_build_object('row_version',c.xmin::text,'exact_number',c.number_value::text) ORDER BY column_id,item_id)::text FROM item_cells c WHERE board_id=$1 AND column_id<>$2", &[&board.as_uuid(),&link]).unwrap().get(0)
    };
    let original_rows = other_rows(&mut db);
    let original_history: Uuid = db
        .query_one("SELECT id FROM item_activity", &[])
        .unwrap()
        .get(0);
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    assert_eq!(other_rows(&mut db), original_rows);
    assert_current_migrations(&mut db);
    let definition = CreateColumn {
        id: link,
        board_revision: 1,
        column_revision: 0,
        title: "Link".into(),
        kind: ColumnKind::Link,
        position: 8,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    let column = read
        .columns
        .iter()
        .find(|column| column.id == link)
        .unwrap();
    assert_eq!(
        (
            &*column.title,
            column.kind,
            column.width,
            column.revision,
            read.board_revision
        ),
        ("Link", ColumnKind::Link, 160, 1, 2)
    );
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) = store::save_cell(tx, board, link, item, 1, CellValue::Link(value))?;
        let durable = store::current_cell(tx, board, link, item)?;
        history::record_cell_change(
            tx,
            board,
            link,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let raw = "  www.Example.COM/Path  ";
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some(LinkValue::new(raw.into(), None)))
            .unwrap()
            .revision,
        2
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    assert_eq!(
        write(
            &mut tx,
            plain,
            Some(LinkValue::new(
                "ftp://example.invalid/plain".into(),
                Some("".into())
            ))
        )
        .unwrap()
        .revision,
        2
    );
    tx.commit().unwrap();
    let entries = history::entries(&mut db.transaction().unwrap(), board, sketch).unwrap();
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().any(|entry| entry.id == original_history));
    assert!(
        entries
            .iter()
            .any(|entry| entry.field == "Link" && entry.after == raw)
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, ink)
            .unwrap()
            .len(),
        2
    );
    let entries = history::entries(&mut db.transaction().unwrap(), board, plain).unwrap();
    assert_eq!(entries.len(), 4);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.field == "Link"
                && entry.before.is_empty()
                && entry.after.is_empty())
            .count(),
        1
    );
    let snapshot = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_build_object('items',(SELECT jsonb_agg(to_jsonb(i)||jsonb_build_object('xmin',i.xmin::text) ORDER BY id) FROM board_items i),'cells',(SELECT jsonb_agg(to_jsonb(c)||jsonb_build_object('xmin',c.xmin::text,'exact_number',c.number_value::text) ORDER BY column_id,item_id) FROM item_cells c),'stamps',(SELECT jsonb_agg(to_jsonb(s) ORDER BY item_id,field) FROM item_field_revisions s),'activity',(SELECT jsonb_agg(to_jsonb(a) ORDER BY id) FROM item_activity a))::text", &[]).unwrap().get(0)
    };
    let before_no_op = snapshot(&mut db);
    let mut tx = db.transaction().unwrap();
    let saved = write(
        &mut tx,
        sketch,
        Some(LinkValue::new(raw.into(), Some("".into()))),
    )
    .unwrap();
    assert_eq!(
        (saved.revision, saved.value),
        (2, CellValue::Link(Some(LinkValue::new(raw.into(), None))))
    );
    let saved = write(
        &mut tx,
        plain,
        Some(LinkValue::new("ftp://example.invalid/plain".into(), None)),
    )
    .unwrap();
    assert_eq!(
        (saved.revision, saved.value),
        (
            2,
            CellValue::Link(Some(LinkValue::new(
                "ftp://example.invalid/plain".into(),
                Some("".into())
            )))
        )
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(snapshot(&mut db), before_no_op);
    let changed_url = "  www.Example.COM/Other  ";
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(
            &mut tx,
            sketch,
            Some(LinkValue::new(changed_url.into(), Some("".into())))
        )
        .unwrap()
        .revision,
        3
    );
    tx.commit().unwrap();
    let entries = history::entries(&mut db.transaction().unwrap(), board, sketch).unwrap();
    assert_eq!(entries.len(), 6);
    assert!(
        entries
            .iter()
            .any(|entry| entry.revision == 3 && entry.before.is_empty() && entry.after.is_empty())
    );
    let label = "  Reference  ";
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(
            &mut tx,
            sketch,
            Some(LinkValue::new(changed_url.into(), Some(label.into())))
        )
        .unwrap()
        .revision,
        4
    );
    tx.commit().unwrap();
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        7
    );
    let stable = snapshot(&mut db);
    for (url, label) in [
        ("".into(), None),
        (" \t\r\n\u{85}\u{a0}\u{2003}".into(), None),
        ("a".repeat(8_193), None),
        (format!("{}a", "😀".repeat(4_096)), None),
        ("no scheme needed".into(), Some("a".repeat(1_001))),
        (
            "no scheme needed".into(),
            Some(format!("{}a", "😀".repeat(500))),
        ),
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            write(&mut tx, sketch, Some(LinkValue::new(url, label))),
            Err(ColumnError::LinkFormat)
        ));
        tx.rollback().unwrap();
    }
    for value in [
        LinkValue::new("😀".repeat(4_096), Some("😀".repeat(500))),
        LinkValue::new(
            " \tftp://Example.invalid/\r\nPath \t".into(),
            Some(" x\tY\r\n ".into()),
        ),
        LinkValue::new("\u{feff}".into(), None),
    ] {
        let mut tx = db.transaction().unwrap();
        let saved = write(&mut tx, sketch, Some(value.clone())).unwrap();
        assert_eq!(
            (saved.revision, saved.value),
            (5, CellValue::Link(Some(value)))
        );
        tx.rollback().unwrap();
    }
    // URL is within its own limit, but activity's 1,000-unit prefix splits a surrogate.
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(
            &mut tx,
            sketch,
            Some(LinkValue::new(format!("{}😀", "x".repeat(999)), None))
        ),
        Err(ColumnError::HistoryEncoding)
    ));
    tx.rollback().unwrap();
    for baseline in [0, 5] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            store::save_cell(
                &mut tx,
                board,
                link,
                sketch,
                baseline,
                CellValue::Link(None)
            ),
            Err(ColumnError::Conflict)
        ));
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            link,
            sketch,
            1,
            CellValue::Text(Some("wrong kind".into()))
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    for sql in [
        "UPDATE item_cells SET text_value='mixed' WHERE kind='link'",
        "UPDATE item_cells SET link_text='label only' WHERE kind='link' AND link_url IS NULL",
        "UPDATE item_cells SET number_value=6 WHERE kind='rating'",
        "UPDATE item_cells SET text_value='#abc' WHERE kind='color_picker'",
    ] {
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            tx.batch_execute(sql).unwrap_err().code(),
            Some(&SqlState::CHECK_VIOLATION)
        );
        tx.rollback().unwrap();
    }
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_link_review CHECK(kind<>'link' OR link_url IS DISTINCT FROM 'https://example.invalid/rejected')").unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        matches!(write(&mut tx,sketch,Some(LinkValue::new("https://example.invalid/rejected".into(),None))),Err(ColumnError::Database(error)) if error.code()==Some(&SqlState::CHECK_VIOLATION))
    );
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT link_commit_failure UNIQUE(column_id,link_url) DEFERRABLE INITIALLY DEFERRED").unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(
            &mut tx,
            sketch,
            Some(LinkValue::new(
                "https://example.invalid/duplicate".into(),
                Some("Changed".into())
            ))
        )
        .unwrap()
        .revision,
        5
    );
    assert_eq!(
        write(
            &mut tx,
            ink,
            Some(LinkValue::new(
                "https://example.invalid/duplicate".into(),
                None
            ))
        )
        .unwrap()
        .revision,
        3
    );
    assert_eq!(
        tx.commit().unwrap_err().code(),
        Some(&SqlState::UNIQUE_VIOLATION)
    );
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells DROP CONSTRAINT reject_link_review; ALTER TABLE item_cells DROP CONSTRAINT link_commit_failure").unwrap();
    // Explicit retry applies against the latest locked revision despite stale baseline 1.
    let mut tx = db.transaction().unwrap();
    let saved = write(
        &mut tx,
        sketch,
        Some(LinkValue::new(
            "https://example.invalid/rejected".into(),
            Some(label.into()),
        )),
    )
    .unwrap();
    assert_eq!(saved.revision, 5);
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 6);
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 6);
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    let saved = store::current_cell(&mut db, board, link, sketch).unwrap();
    assert_eq!((saved.revision, saved.value), (6, CellValue::Link(None)));
    assert_eq!(
        db.query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&sketch.as_uuid(), &format!("cell:{link}")]
        )
        .unwrap()
        .get::<_, i64>(0),
        6
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        10
    );
    assert_eq!(other_rows(&mut db), original_rows);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn color_picker_upgrade_exact_case_and_failed_transactions_preserve_cells() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("color_picker_upgrade_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    for (index, migration) in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
        include_str!("../migrations/0022_shared_cell_revision.sql"),
        include_str!("../migrations/0023_columns_and_cells.sql"),
        include_str!("../migrations/0024_number_cells.sql"),
        include_str!("../migrations/0025_checkbox_cells.sql"),
        include_str!("../migrations/0026_date_cells.sql"),
        include_str!("../migrations/0027_personal_date_presentation.sql"),
        include_str!("../migrations/0028_long_text_cells.sql"),
        include_str!("../migrations/0029_rating_cells.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(981)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(982)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(983)).unwrap();
    let plain = ItemId::new(Uuid::from_u128(984)).unwrap();
    let actor = Uuid::from_u128(985);
    let color = Uuid::from_u128(992);
    let mut seed = Board::new(board);
    for (id, title) in [(sketch, "Sketch"), (ink, "Ink"), (plain, "Plain")] {
        seed.add_item(id, title).unwrap();
    }
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&board.as_uuid(),&status,&sketch.as_uuid()]).unwrap();
    for (position, kind) in ["text", "number", "checkbox", "date", "long_text", "rating"]
        .into_iter()
        .enumerate()
    {
        let id = Uuid::from_u128(986 + position as u128);
        db.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,$3,$3,$4)",
            &[&board.as_uuid(), &id, &kind, &(position as i64 + 1)],
        )
        .unwrap();
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,number_value,checked_value,date_value,time_value,revision) VALUES($1,$2,$3,$4,CASE WHEN $4 IN ('text','long_text') THEN E'  keep\\r\\nmultiline\\t  ' END,CASE WHEN $4='number' THEN 12.50 WHEN $4='rating' THEN 3.00 END,CASE WHEN $4='checkbox' THEN true END,CASE WHEN $4='date' THEN DATE '2026-11-22' END,CASE WHEN $4='date' THEN TIME '13:15:07' END,1)", &[&board.as_uuid(),&id,&sketch.as_uuid(),&kind]).unwrap();
    }
    db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value) VALUES($1,$2,1,$3,'Review','name','Before','Sketch')", &[&board.as_uuid(),&sketch.as_uuid(),&actor]).unwrap();
    let other_rows = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_agg((jsonb_strip_nulls(to_jsonb(c))-'link_url'-'link_text')||jsonb_build_object('row_version',c.xmin::text,'exact_number',c.number_value::text) ORDER BY column_id,item_id)::text FROM item_cells c WHERE board_id=$1 AND column_id<>$2", &[&board.as_uuid(),&color]).unwrap().get(0)
    };
    let original_rows = other_rows(&mut db);
    let original_history: Uuid = db
        .query_one("SELECT id FROM item_activity", &[])
        .unwrap()
        .get(0);
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    assert_current_migrations(&mut db);
    assert_eq!(other_rows(&mut db), original_rows);
    let definition = CreateColumn {
        id: color,
        board_revision: 1,
        column_revision: 0,
        title: "Color picker".into(),
        kind: ColumnKind::ColorPicker,
        position: 7,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    let column = read
        .columns
        .iter()
        .find(|column| column.id == color)
        .unwrap();
    assert_eq!(
        (
            &*column.title,
            column.kind,
            column.width,
            column.revision,
            read.board_revision
        ),
        ("Color picker", ColumnKind::ColorPicker, 160, 1, 2)
    );
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) =
            store::save_cell(tx, board, color, item, 1, CellValue::ColorPicker(value))?;
        let durable = store::current_cell(tx, board, color, item)?;
        history::record_cell_change(
            tx,
            board,
            color,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    let saved = write(&mut tx, sketch, Some("#aBcD09".into())).unwrap();
    assert_eq!(
        (saved.revision, saved.value),
        (2, CellValue::ColorPicker(Some("#aBcD09".into())))
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    let row_version = |db: &mut Client, item: ItemId| -> String {
        db.query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&color, &item.as_uuid()],
        )
        .unwrap()
        .get(0)
    };
    let sketch_version = row_version(&mut db, sketch);
    let ink_version = row_version(&mut db, ink);
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some("#aBcD09".into()))
            .unwrap()
            .revision,
        2
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(row_version(&mut db, sketch), sketch_version);
    assert_eq!(row_version(&mut db, ink), ink_version);
    let entries = history::entries(&mut db.transaction().unwrap(), board, sketch).unwrap();
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().any(|entry| entry.id == original_history));
    assert!(
        entries
            .iter()
            .any(|entry| entry.field == "Color picker" && entry.after == "#aBcD09")
    );
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.field == "Color picker" && entry.after == "[]")
            .count(),
        2
    );
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some("#ABCD09".into()))
            .unwrap()
            .revision,
        3
    );
    tx.commit().unwrap();
    assert_ne!(row_version(&mut db, sketch), sketch_version);
    let entries = history::entries(&mut db.transaction().unwrap(), board, sketch).unwrap();
    assert_eq!(entries.len(), 5);
    assert!(
        entries
            .iter()
            .any(|entry| entry.before == "#aBcD09" && entry.after == "#ABCD09")
    );
    for raw in [
        "",
        "#abc",
        "#abcdefgh",
        "#aabbccdd",
        "red",
        "ABCDEF",
        " #abcd09",
        "#abcd09 ",
        "#ＡＢＣＤＥＦ",
        "#１２３４５６",
        "#abcde\n",
        "#abcde\0",
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(
            matches!(
                write(&mut tx, sketch, Some(raw.into())),
                Err(ColumnError::ColorHex)
            ),
            "{raw:?}"
        );
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(&mut tx, sketch, Some("a".repeat(100_001))),
        Err(ColumnError::ColorHex)
    ));
    tx.rollback().unwrap();
    for raw in ["#abc", "#abcdef00", "#abcde\n"] {
        let mut tx = db.transaction().unwrap();
        let error = tx
            .execute(
                "UPDATE item_cells SET text_value=$2 WHERE column_id=$1",
                &[&color, &raw],
            )
            .unwrap_err();
        assert_eq!(error.code(), Some(&SqlState::CHECK_VIOLATION));
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        tx.execute(
            "UPDATE item_cells SET number_value=6 WHERE board_id=$1 AND kind='rating'",
            &[&board.as_uuid()]
        )
        .unwrap_err()
        .code(),
        Some(&SqlState::CHECK_VIOLATION)
    );
    tx.rollback().unwrap();
    for baseline in [0, 4] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            store::save_cell(
                &mut tx,
                board,
                color,
                sketch,
                baseline,
                CellValue::ColorPicker(Some("#123456".into()))
            ),
            Err(ColumnError::Conflict)
        ));
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            color,
            sketch,
            1,
            CellValue::Text(Some("#123456".into()))
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_red_color CHECK(kind<>'color_picker' OR text_value IS DISTINCT FROM '#ff0000')").unwrap();
    let before_failure = row_version(&mut db, sketch);
    let mut tx = db.transaction().unwrap();
    assert!(
        matches!(write(&mut tx,sketch,Some("#ff0000".into())),Err(ColumnError::Database(error)) if error.code()==Some(&SqlState::CHECK_VIOLATION))
    );
    tx.rollback().unwrap();
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT color_commit_failure UNIQUE(column_id,text_value) DEFERRABLE INITIALLY DEFERRED").unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some("#FEDCBA".into()))
            .unwrap()
            .revision,
        4
    );
    assert_eq!(
        write(&mut tx, plain, Some("#FEDCBA".into()))
            .unwrap()
            .revision,
        2
    );
    assert_eq!(
        tx.commit().unwrap_err().code(),
        Some(&SqlState::UNIQUE_VIOLATION)
    );
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(row_version(&mut db, sketch), before_failure);
    let saved = store::current_cell(&mut db, board, color, sketch).unwrap();
    assert_eq!(
        (saved.revision, saved.value),
        (3, CellValue::ColorPicker(Some("#ABCD09".into())))
    );
    assert_eq!(
        db.query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&sketch.as_uuid(), &format!("cell:{color}")]
        )
        .unwrap()
        .get::<_, i64>(0),
        3
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&color, &plain.as_uuid()]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    assert_eq!(
        db.query_one(
            "SELECT revision FROM board_items WHERE id=$1",
            &[&plain.as_uuid()]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    assert!(
        history::entries(&mut db.transaction().unwrap(), board, plain)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        5
    );
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 4);
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 4);
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    let saved = store::current_cell(&mut db, board, color, sketch).unwrap();
    assert_eq!(
        (saved.revision, saved.value),
        (4, CellValue::ColorPicker(None))
    );
    assert_eq!(row_version(&mut db, ink), ink_version);
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        6
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, ink)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(other_rows(&mut db), original_rows);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn rating_upgrade_validates_whole_stars_and_preserves_existing_cells() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("rating_upgrade_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    for (index, migration) in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
        include_str!("../migrations/0022_shared_cell_revision.sql"),
        include_str!("../migrations/0023_columns_and_cells.sql"),
        include_str!("../migrations/0024_number_cells.sql"),
        include_str!("../migrations/0025_checkbox_cells.sql"),
        include_str!("../migrations/0026_date_cells.sql"),
        include_str!("../migrations/0027_personal_date_presentation.sql"),
        include_str!("../migrations/0028_long_text_cells.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(941)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(942)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(943)).unwrap();
    let actor = Uuid::from_u128(944);
    let rating = Uuid::from_u128(950);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    for (position, kind) in ["text", "number", "checkbox", "date", "long_text"]
        .into_iter()
        .enumerate()
    {
        let id = Uuid::from_u128(945 + position as u128);
        db.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,$3,$3,$4)",
            &[&board.as_uuid(), &id, &kind, &(position as i64 + 1)],
        )
        .unwrap();
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,number_value,checked_value,date_value,time_value,revision) VALUES($1,$2,$3,$4,CASE WHEN $4 IN ('text','long_text') THEN E'  keep\\r\\nmultiline\\t  ' END,CASE WHEN $4='number' THEN 12.50 END,CASE WHEN $4='checkbox' THEN true END,CASE WHEN $4='date' THEN DATE '2026-11-22' END,CASE WHEN $4='date' THEN TIME '13:15:07' END,1)", &[&board.as_uuid(),&id,&sketch.as_uuid(),&kind]).unwrap();
    }
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&board.as_uuid(),&status,&sketch.as_uuid()]).unwrap();
    db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value,column_id) VALUES($1,$2,1,$3,'Review','Status','','Done',$4)", &[&board.as_uuid(),&sketch.as_uuid(),&actor,&status]).unwrap();
    let other_rows = |db: &mut Client| -> Vec<String> {
        db.query("SELECT column_id::text||':'||xmin::text FROM item_cells WHERE kind<>'rating' ORDER BY column_id", &[]).unwrap().iter().map(|r|r.get(0)).collect()
    };
    let original_rows = other_rows(&mut db);
    let original_history: Uuid = db
        .query_one("SELECT id FROM item_activity", &[])
        .unwrap()
        .get(0);
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    assert_eq!(other_rows(&mut db), original_rows);
    let definition = CreateColumn {
        id: rating,
        board_revision: 1,
        column_revision: 0,
        title: "Rating".into(),
        kind: ColumnKind::Rating,
        position: 6,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(read.board_revision, 2);
    let column = read.columns.iter().find(|c| c.id == rating).unwrap();
    assert_eq!(
        (&*column.title, column.kind, column.width, column.revision),
        ("Rating", ColumnKind::Rating, 160, 1)
    );
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value|
     -> Result<store::TypedCell, ColumnError> {
        let (accepted, previous) =
            store::save_cell(tx, board, rating, item, 1, CellValue::Rating(value))?;
        let durable = store::current_cell(tx, board, rating, item)?;
        history::record_cell_change(
            tx,
            board,
            rating,
            item,
            accepted.revision,
            accepted.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable.with_accepted_scale(&accepted))
    };
    let mut tx = db.transaction().unwrap();
    let created = write(&mut tx, sketch, Some("+003.00".into())).unwrap();
    assert_eq!(
        (created.revision, created.value),
        (2, CellValue::Rating(Some("3.00".into())))
    );
    tx.commit().unwrap();
    let entries = history::entries(&mut db.transaction().unwrap(), board, sketch).unwrap();
    assert_eq!(entries.len(), 4);
    assert!(
        entries
            .iter()
            .any(|e| e.field == "Rating" && e.after == "3.00")
    );
    assert_eq!(
        entries
            .iter()
            .filter(|e| e.field == "Rating" && e.after == "[]")
            .count(),
        2
    );
    assert!(entries.iter().any(|e| e.id == original_history));
    let first_version: String = db
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&rating, &sketch.as_uuid()],
        )
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some("3.00".into()))
            .unwrap()
            .revision,
        2
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&rating, &sketch.as_uuid()]
        )
        .unwrap()
        .get::<_, String>(0),
        first_version
    );
    let null_version: String = db
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&rating, &ink.as_uuid()],
        )
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    assert_eq!(
        write(&mut tx, sketch, Some("1".into())).unwrap().revision,
        3
    );
    assert_eq!(
        write(
            &mut tx,
            sketch,
            Some("5.0000000000000000000000000000".into())
        )
        .unwrap()
        .revision,
        4
    );
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&rating, &ink.as_uuid()]
        )
        .unwrap()
        .get::<_, String>(0),
        null_version
    );
    let before = store::current_cell(&mut db, board, rating, sketch).unwrap();
    let before_history = history::entries(&mut db.transaction().unwrap(), board, sketch)
        .unwrap()
        .len();
    for raw in ["0", "-1", "6", "1.5", "4.0000000000000000000000000001"] {
        let mut tx = db.transaction().unwrap();
        assert!(
            matches!(
                write(&mut tx, sketch, Some(raw.into())),
                Err(ColumnError::RatingRange)
            ),
            "{raw}"
        );
        tx.rollback().unwrap();
    }
    for (raw, inexact) in [
        ("bad", false),
        ("79228162514264337593543950336", false),
        ("5.00000000000000000000000000001", true),
    ] {
        let mut tx = db.transaction().unwrap();
        let error = write(&mut tx, sketch, Some(raw.into())).unwrap_err();
        assert!(
            if inexact {
                matches!(error, ColumnError::NumberInexact)
            } else {
                matches!(error, ColumnError::NumberFormat)
            },
            "{raw}"
        );
        tx.rollback().unwrap();
    }
    for bad in ["0", "1.5", "NaN"] {
        let mut tx = db.transaction().unwrap();
        let error = tx
            .execute(
                "UPDATE item_cells SET number_value=$2::text::numeric WHERE column_id=$1",
                &[&rating, &bad],
            )
            .unwrap_err();
        assert_eq!(error.code(), Some(&SqlState::CHECK_VIOLATION));
        tx.rollback().unwrap();
    }
    for baseline in [0, 5] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            store::save_cell(
                &mut tx,
                board,
                rating,
                sketch,
                baseline,
                CellValue::Rating(Some("3".into()))
            ),
            Err(ColumnError::Conflict)
        ));
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            rating,
            sketch,
            1,
            CellValue::Number(Some("3".into()))
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, rating, sketch).unwrap(),
        before
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        before_history
    );
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 5);
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 5);
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(
        store::current_cell(&mut db, board, rating, sketch)
            .unwrap()
            .value,
        CellValue::Rating(None)
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        7
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, ink)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(other_rows(&mut db), original_rows);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn rating_scale_acknowledgements_and_failed_commits_preserve_durable_values() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("rating_atomic_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(961)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(962)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(963)).unwrap();
    let rating = Uuid::from_u128(964);
    let actor = Uuid::from_u128(965);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let mut tx = db.transaction().unwrap();
    store::create_column(
        &mut tx,
        board,
        &CreateColumn {
            id: rating,
            board_revision: 1,
            column_revision: 0,
            title: "Rating".into(),
            kind: ColumnKind::Rating,
            position: 1,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        },
    )
    .unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 raw: &str|
     -> Result<store::TypedCell, ColumnError> {
        let (accepted, previous) = store::save_cell(
            tx,
            board,
            rating,
            item,
            1,
            CellValue::Rating(Some(raw.into())),
        )?;
        let durable = store::current_cell(tx, board, rating, item)?;
        history::record_cell_change(
            tx,
            board,
            rating,
            item,
            accepted.revision,
            accepted.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable.with_accepted_scale(&accepted))
    };
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, sketch, "3.0").unwrap().revision, 2);
    tx.commit().unwrap();
    let row_version: String = db
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1",
            &[&rating],
        )
        .unwrap()
        .get(0);
    for (raw, revision) in [("3.00", 3), ("3.000", 4)] {
        let mut tx = db.transaction().unwrap();
        let accepted = write(&mut tx, sketch, raw).unwrap();
        assert_eq!(
            (accepted.revision, accepted.value.clone()),
            (revision, CellValue::Rating(Some(raw.into())))
        );
        let durable = store::current_cell(&mut tx, board, rating, sketch).unwrap();
        assert_eq!(durable.value, CellValue::Rating(Some("3.0".into())));
        let mut wrong_kind = accepted.clone();
        wrong_kind.value = CellValue::Number(Some(raw.into()));
        assert_eq!(
            durable.clone().with_accepted_scale(&wrong_kind).value,
            durable.value
        );
        let mut wrong_current = durable;
        wrong_current.value = CellValue::Number(Some("3.0".into()));
        assert_eq!(
            wrong_current.with_accepted_scale(&accepted).value,
            CellValue::Number(Some("3.0".into()))
        );
        tx.commit().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, sketch, "3.0").unwrap().revision, 4);
    tx.commit().unwrap();
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        db.query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1",
            &[&rating]
        )
        .unwrap()
        .get::<_, String>(0),
        row_version
    );
    assert_eq!(
        db.query_one(
            "SELECT revision FROM item_cells WHERE column_id=$1",
            &[&rating]
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_four_stars CHECK(kind<>'rating' OR number_value IS DISTINCT FROM 4)").unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        matches!(write(&mut tx,sketch,"4"),Err(ColumnError::Database(error)) if error.code()==Some(&SqlState::CHECK_VIOLATION))
    );
    tx.rollback().unwrap();
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT rating_commit_failure UNIQUE(column_id,number_value) DEFERRABLE INITIALLY DEFERRED").unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, sketch, "5").unwrap().revision, 5);
    assert_eq!(write(&mut tx, ink, "5").unwrap().revision, 2);
    assert_eq!(
        tx.commit().unwrap_err().code(),
        Some(&SqlState::UNIQUE_VIOLATION)
    );
    let mut again = reconnect(&config, &schema);
    let saved = store::current_cell(&mut again, board, rating, sketch).unwrap();
    assert_eq!(
        (saved.revision, saved.value),
        (4, CellValue::Rating(Some("3.0".into())))
    );
    assert_eq!(
        store::current_cell(&mut again, board, rating, ink)
            .unwrap()
            .value,
        CellValue::Rating(None)
    );
    assert_eq!(
        again
            .query_one(
                "SELECT count(*) FROM item_cells WHERE column_id=$1",
                &[&rating]
            )
            .unwrap()
            .get::<_, i64>(0),
        1
    );
    assert_eq!(
        again
            .query_one(
                "SELECT xmin::text FROM item_cells WHERE column_id=$1",
                &[&rating]
            )
            .unwrap()
            .get::<_, String>(0),
        row_version
    );
    assert_eq!(
        again
            .query_one(
                "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
                &[&sketch.as_uuid(), &format!("cell:{rating}")]
            )
            .unwrap()
            .get::<_, i64>(0),
        4
    );
    assert_eq!(
        history::entries(&mut again.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        3
    );
    assert!(
        history::entries(&mut again.transaction().unwrap(), board, ink)
            .unwrap()
            .is_empty()
    );
    again
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn long_text_upgrade_multiline_and_empty_values_preserve_cells_and_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("long_text_upgrade_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    for (index, migration) in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
        include_str!("../migrations/0022_shared_cell_revision.sql"),
        include_str!("../migrations/0023_columns_and_cells.sql"),
        include_str!("../migrations/0024_number_cells.sql"),
        include_str!("../migrations/0025_checkbox_cells.sql"),
        include_str!("../migrations/0026_date_cells.sql"),
        include_str!("../migrations/0027_personal_date_presentation.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(901)).unwrap();
    let item = ItemId::new(Uuid::from_u128(902)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(903)).unwrap();
    let plain = ItemId::new(Uuid::from_u128(904)).unwrap();
    let actor = Uuid::from_u128(905);
    let text = Uuid::from_u128(906);
    let number = Uuid::from_u128(907);
    let checkbox = Uuid::from_u128(908);
    let date = Uuid::from_u128(909);
    let long_text = Uuid::from_u128(910);
    let mut seed = Board::new(board);
    for (id, name) in [(item, "Sketch"), (ink, "Ink"), (plain, "Plain")] {
        seed.add_item(id, name).unwrap();
    }
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,'Text','text',1),($1,$3,'Numbers','number',2),($1,$4,'Checkbox','checkbox',3),($1,$5,'Date','date',4)", &[&board.as_uuid(),&text,&number,&checkbox,&date]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision) VALUES($1,$2,$3,'text','  keep  ',1)", &[&board.as_uuid(),&text,&item.as_uuid()]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,number_value,revision) VALUES($1,$2,$3,'number',12.50,1)", &[&board.as_uuid(),&number,&item.as_uuid()]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,checked_value,revision) VALUES($1,$2,$3,'checkbox',true,1)", &[&board.as_uuid(),&checkbox,&item.as_uuid()]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,date_value,time_value,revision) VALUES($1,$2,$3,'date','2026-11-22','13:15:07',1)", &[&board.as_uuid(),&date,&item.as_uuid()]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&board.as_uuid(),&status,&item.as_uuid()]).unwrap();
    db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value,column_id) VALUES($1,$2,1,$3,'Review','Status','','Done',$4)", &[&board.as_uuid(),&item.as_uuid(),&actor,&status]).unwrap();
    let existing_rows = |db: &mut Client| -> Vec<String> {
        db.query("SELECT column_id::text||':'||xmin::text FROM item_cells WHERE kind<>'long_text' ORDER BY column_id", &[]).unwrap().iter().map(|r|r.get(0)).collect()
    };
    let original_rows = existing_rows(&mut db);
    let original_history: Uuid = db
        .query_one("SELECT id FROM item_activity", &[])
        .unwrap()
        .get(0);
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    assert_eq!(existing_rows(&mut db), original_rows);
    assert_eq!(
        db.query_one("SELECT id FROM item_activity", &[])
            .unwrap()
            .get::<_, Uuid>(0),
        original_history
    );
    let definition = CreateColumn {
        id: long_text,
        board_revision: 1,
        column_revision: 0,
        title: "Long text".into(),
        kind: ColumnKind::LongText,
        position: 5,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let table = store::read_columns(&mut db, board).unwrap();
    assert_eq!(table.board_revision, 2);
    let column = table.columns.iter().find(|c| c.id == long_text).unwrap();
    assert_eq!(
        (&*column.title, column.kind, column.width, column.revision),
        ("Long text", ColumnKind::LongText, 160, 1)
    );
    let write = |tx: &mut postgres::Transaction<'_>,
                 target,
                 value|
     -> Result<store::TypedCell, store::ColumnError> {
        let (saved, previous) =
            store::save_cell(tx, board, long_text, target, 1, CellValue::LongText(value))?;
        history::record_cell_change(
            tx,
            board,
            long_text,
            target,
            saved.revision,
            saved.was_created(),
            &previous,
            &saved.value,
            actor,
            "Review",
        )?;
        Ok(saved)
    };
    let raw = "\t  Foundation\r\n  multiline  \nend\t  ".to_owned();
    let mut tx = db.transaction().unwrap();
    let saved = write(&mut tx, item, Some(raw.clone())).unwrap();
    assert_eq!(saved.revision, 2);
    assert!(saved.was_created());
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    store::migrate(&mut db).unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, long_text, item)
            .unwrap()
            .value,
        CellValue::LongText(Some(raw.clone()))
    );
    let row_version: String = db
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&long_text, &item.as_uuid()],
        )
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, item, Some(raw.clone())).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&long_text, &item.as_uuid()]
        )
        .unwrap()
        .get::<_, String>(0),
        row_version
    );
    let entries = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    assert_eq!(entries.len(), 4);
    assert!(
        entries
            .iter()
            .any(|e| e.field == "Long text" && e.before.is_empty() && e.after == raw)
    );
    for expected in [0, 3] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            store::save_cell(
                &mut tx,
                board,
                long_text,
                item,
                expected,
                CellValue::LongText(Some("wrong baseline".into()))
            ),
            Err(store::ColumnError::Conflict)
        ));
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, item, None).unwrap().revision, 3);
    tx.commit().unwrap();
    let null_version: String = db
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&long_text, &item.as_uuid()],
        )
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    let no_op = write(&mut tx, item, Some(String::new())).unwrap();
    assert_eq!(
        (no_op.revision, no_op.value),
        (3, CellValue::LongText(None))
    );
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&long_text, &item.as_uuid()]
        )
        .unwrap()
        .get::<_, String>(0),
        null_version
    );
    let mut tx = db.transaction().unwrap();
    assert!(
        write(&mut tx, ink, Some(String::new()))
            .unwrap()
            .was_created()
    );
    assert!(write(&mut tx, plain, None).unwrap().was_created());
    tx.commit().unwrap();
    let empty_version: String = db
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&long_text, &ink.as_uuid()],
        )
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    let no_op = write(&mut tx, ink, None).unwrap();
    assert_eq!(
        (no_op.revision, no_op.value),
        (2, CellValue::LongText(Some(String::new())))
    );
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&long_text, &ink.as_uuid()]
        )
        .unwrap()
        .get::<_, String>(0),
        empty_version
    );
    let ink_history = history::entries(&mut db.transaction().unwrap(), board, ink).unwrap();
    assert_eq!(ink_history.len(), 3);
    assert_eq!(
        ink_history
            .iter()
            .filter(|e| e.before.is_empty() && e.after.is_empty())
            .count(),
        1
    );
    assert_eq!(ink_history.iter().filter(|e| e.after == "[]").count(), 2);
    let plain_history = history::entries(&mut db.transaction().unwrap(), board, plain).unwrap();
    assert_eq!(plain_history.len(), 2);
    assert!(plain_history.iter().all(|e| e.after == "[]"));
    assert_eq!(existing_rows(&mut db), original_rows);
    assert_eq!(
        db.query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&item.as_uuid(), &format!("cell:{long_text}")]
        )
        .unwrap()
        .get::<_, i64>(0),
        3
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn long_text_utf16_history_boundaries_and_commit_failures_are_atomic() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("long_text_history_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(921)).unwrap();
    let item = ItemId::new(Uuid::from_u128(922)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(923)).unwrap();
    let column = Uuid::from_u128(924);
    let actor = Uuid::from_u128(925);
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let mut tx = db.transaction().unwrap();
    store::create_column(
        &mut tx,
        board,
        &CreateColumn {
            id: column,
            board_revision: 1,
            column_revision: 0,
            title: "Long text".into(),
            kind: ColumnKind::LongText,
            position: 1,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        },
    )
    .unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 target,
                 value|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) = store::save_cell(
            tx,
            board,
            column,
            target,
            1,
            CellValue::LongText(Some(value)),
        )?;
        history::record_cell_change(
            tx,
            board,
            column,
            target,
            saved.revision,
            saved.was_created(),
            &previous,
            &saved.value,
            actor,
            "Review",
        )?;
        Ok(saved)
    };
    let prefix = "a".repeat(1_000);
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, item, format!("{prefix}😀"))
            .unwrap()
            .revision,
        2
    );
    tx.commit().unwrap();
    let first = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    assert_eq!(first.len(), 3);
    assert!(first.iter().any(|e| e.after == prefix));
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, item, format!("{prefix}tail"))
            .unwrap()
            .revision,
        3
    );
    tx.commit().unwrap();
    let tail = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    assert_eq!(tail.len(), 4);
    assert_eq!((&tail[0].before, &tail[0].after), (&prefix, &prefix));
    let prior = store::current_cell(&mut db, board, column, item).unwrap();
    let prior_version: String = db
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1",
            &[&column],
        )
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(&mut tx, item, format!("{}😀", "a".repeat(999))),
        Err(ColumnError::HistoryEncoding)
    ));
    tx.rollback().unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, column, item)
            .unwrap()
            .value,
        prior.value
    );
    assert_eq!(
        db.query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1",
            &[&column]
        )
        .unwrap()
        .get::<_, String>(0),
        prior_version
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, item)
            .unwrap()
            .len(),
        4
    );
    let maximum = "🪴".repeat(50_000);
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, item, maximum.clone()).unwrap().revision, 4);
    tx.commit().unwrap();
    let final_version: String = db
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1",
            &[&column],
        )
        .unwrap()
        .get(0);
    let captured = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    assert_eq!(captured.len(), 5);
    assert_eq!(captured[0].after, "🪴".repeat(500));
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(&mut tx, item, format!("{maximum}x")),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_long_text CHECK(kind<>'long_text' OR text_value IS DISTINCT FROM 'blocked')").unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        matches!(write(&mut tx,item,"blocked".into()),Err(ColumnError::Database(error)) if error.code()==Some(&SqlState::CHECK_VIOLATION))
    );
    tx.rollback().unwrap();
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT long_text_commit_failure UNIQUE(column_id,text_value) DEFERRABLE INITIALLY DEFERRED").unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, item, "duplicate".into()).unwrap().revision,
        5
    );
    assert_eq!(write(&mut tx, ink, "duplicate".into()).unwrap().revision, 2);
    assert_eq!(
        tx.commit().unwrap_err().code(),
        Some(&SqlState::UNIQUE_VIOLATION)
    );
    let mut again = reconnect(&config, &schema);
    let saved = store::current_cell(&mut again, board, column, item).unwrap();
    assert_eq!(
        (saved.revision, saved.value),
        (4, CellValue::LongText(Some(maximum)))
    );
    assert_eq!(
        store::current_cell(&mut again, board, column, ink)
            .unwrap()
            .value,
        CellValue::LongText(None)
    );
    assert_eq!(
        again
            .query_one(
                "SELECT xmin::text FROM item_cells WHERE column_id=$1",
                &[&column]
            )
            .unwrap()
            .get::<_, String>(0),
        final_version
    );
    assert_eq!(
        history::entries(&mut again.transaction().unwrap(), board, item)
            .unwrap()
            .len(),
        5
    );
    assert!(
        history::entries(&mut again.transaction().unwrap(), board, ink)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        again
            .query_one(
                "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
                &[&item.as_uuid(), &format!("cell:{column}")]
            )
            .unwrap()
            .get::<_, i64>(0),
        4
    );
    again
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn personal_date_presentation_upgrade_preserves_civil_cells_and_reads_without_inserting() {
    use store::{CellValue, DateValue, UserDateFormat, UserPresentation, UserTimeFormat};
    let config = test_config();
    let schema = format!("date_presentation_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute(
        "DROP TABLE personal_users; DELETE FROM boardcraft_migrations WHERE version=27",
    )
    .unwrap();
    let board = BoardId::new(Uuid::from_u128(831)).unwrap();
    let item = ItemId::new(Uuid::from_u128(832)).unwrap();
    let date = Uuid::from_u128(833);
    let actor = Uuid::from_u128(834);
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute("INSERT INTO board_columns(board_id,id,title,kind,position,width) VALUES($1,$2,'Date','date',1,160)",
        &[&board.as_uuid(), &date]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,date_value,time_value,revision) VALUES($1,$2,$3,'date','2026-11-22','13:15:07',1)",
        &[&board.as_uuid(), &date, &item.as_uuid()]).unwrap();
    let row_version: String = db
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&date, &item.as_uuid()],
        )
        .unwrap()
        .get(0);
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    assert_eq!(
        store::read_user_presentation(&mut db, actor).unwrap(),
        UserPresentation::default()
    );
    assert_eq!(
        db.query_one("SELECT count(*) FROM personal_users", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    db.execute("INSERT INTO personal_users(id,revision,date_format,time_format) VALUES($1,3,'month_first','twelve_hour')", &[&actor]).unwrap();
    let accepted = UserPresentation::new(3, UserDateFormat::MonthFirst, UserTimeFormat::TwelveHour);
    let mut again = reconnect(&config, &schema);
    assert_eq!(
        store::read_user_presentation(&mut again, actor).unwrap(),
        accepted
    );
    let mut tx = again.transaction().unwrap();
    tx.execute("UPDATE personal_users SET revision=4,date_format='day_first',time_format='twenty_four_hour' WHERE id=$1", &[&actor]).unwrap();
    tx.rollback().unwrap();
    assert_eq!(
        store::read_user_presentation(&mut again, actor).unwrap(),
        accepted
    );
    for change in [
        "revision=0",
        "date_format='locale'",
        "time_format='local'",
        "id='00000000-0000-0000-0000-000000000000'",
    ] {
        let mut tx = again.transaction().unwrap();
        let error = tx
            .execute(
                &format!("UPDATE personal_users SET {change} WHERE id=$1"),
                &[&actor],
            )
            .unwrap_err();
        assert_eq!(error.code(), Some(&SqlState::CHECK_VIOLATION));
        tx.rollback().unwrap();
    }
    let cell = store::current_cell(&mut again, board, date, item).unwrap();
    assert_eq!(cell.revision, 1);
    assert_eq!(
        cell.value,
        CellValue::Date(Some(DateValue::new(
            "2026-11-22".into(),
            Some("13:15:07".into())
        )))
    );
    let current_version: String = again
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&date, &item.as_uuid()],
        )
        .unwrap()
        .get(0);
    assert_eq!(current_version, row_version);
    assert_eq!(
        again
            .query_one("SELECT count(*) FROM item_activity", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    again
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn date_automation_cascades_persist_only_final_values_and_rollback_together() {
    use boardcraft_board::{
        history,
        store::{CellValue, DateValue},
    };
    let config = test_config();
    let schema = format!("date_effects_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute("CREATE TABLE accounts(id uuid PRIMARY KEY,username text NOT NULL,email text NOT NULL,role text NOT NULL,active boolean NOT NULL)").unwrap();
    let board = BoardId::new(Uuid::from_u128(811)).unwrap();
    let item = ItemId::new(Uuid::from_u128(812)).unwrap();
    let actor = Uuid::from_u128(813);
    let first = Uuid::from_u128(814);
    let clock = Uuid::from_u128(815);
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "INSERT INTO accounts VALUES($1,'Review','review@example.test','owner',true)",
        &[&actor],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET created_at='2023-06-13T21:15:06Z' WHERE id=$1",
        &[&item.as_uuid()],
    )
    .unwrap();
    for (id, title, position) in [(first, "Date", 1i64), (clock, "Clock", 2)] {
        db.execute("INSERT INTO board_columns(board_id,id,title,kind,position,width) VALUES($1,$2,$3,'date',$4,160)",&[&board.as_uuid(),&id,&title,&position]).unwrap();
    }
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,date_value,time_value,revision) VALUES($1,$2,$3,'date','2023-07-01','09:15:07',1)",&[&board.as_uuid(),&clock,&item.as_uuid()]).unwrap();
    for value in ["0000-01-01", "+123-01-01", "1900-02-29"] {
        let invalid: automation::Definition = serde_json::from_value(serde_json::json!({
            "trigger":{"kind":"column_changed","column_id":first.to_string(),"value":value},
            "actions":[{"kind":"push_date","column_id":first.to_string(),"days":1}]
        }))
        .unwrap();
        assert!(matches!(
            automation::save(
                &mut db,
                board.as_uuid(),
                &automation::SaveInput {
                    id: format!("custom-{}", Uuid::from_u128(819).simple()),
                    expected_revision: 0,
                    name: "Invalid Date".into(),
                    enabled: true,
                    definition: invalid,
                },
                actor
            ),
            Err(automation::StoreError::Invalid(_))
        ));
    }
    let definitions = [
        serde_json::json!({"trigger":{"kind":"column_changed","column_id":"Name"},"actions":[{"kind":"set_date","column_id":first.to_string(),"date_basis":"item_creation","days":2}]}),
        serde_json::json!({"trigger":{"kind":"column_changed","column_id":"Name"},"conditions":[{"column_id":clock.to_string(),"operator":"is_not","value":"2020-01-01"}],"actions":[{"kind":"push_date","column_id":clock.to_string(),"days":1}]}),
        serde_json::json!({"trigger":{"kind":"column_changed","column_id":first.to_string(),"value":"2023-06-16"},"actions":[{"kind":"push_date","column_id":first.to_string(),"days":1}]}),
        serde_json::json!({"trigger":{"kind":"column_changed","column_id":first.to_string(),"value":"2023-06-17"},"actions":[{"kind":"notify","recipient":"creator","message":"Date settled"}]}),
    ];
    for (ix, definition) in definitions.into_iter().enumerate() {
        automation::save(
            &mut db,
            board.as_uuid(),
            &automation::SaveInput {
                id: format!("custom-{}", Uuid::from_u128(820 + ix as u128).simple()),
                expected_revision: 0,
                name: format!("Date rule {ix}"),
                enabled: true,
                definition: serde_json::from_value(definition).unwrap(),
            },
            actor,
        )
        .unwrap();
    }
    let change = |tx: &mut postgres::Transaction<'_>, title: &str, expected| {
        history::rename_item(
            tx,
            board,
            item,
            expected,
            title,
            actor,
            "Review",
            history::RenameAutomation::Apply,
        )
    };
    db.batch_execute("ALTER TABLE item_activity ADD CONSTRAINT reject_settled_date CHECK(after_value<>'2023-06-17') NOT VALID").unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        change(&mut tx, "Ink", 1),
        Err(history::RenameError::Database(_))
    ));
    tx.rollback().unwrap();
    let row = db
        .query_one(
            "SELECT revision,title FROM board_items WHERE id=$1",
            &[&item.as_uuid()],
        )
        .unwrap();
    assert_eq!(row.get::<_, i64>(0), 1);
    assert_eq!(row.get::<_, String>(1), "Sketch");
    assert_eq!(
        db.query_one("SELECT count(*) FROM automation_runs", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    assert_eq!(
        db.query_one("SELECT count(*) FROM notification_deliveries", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    assert_eq!(
        store::current_cell(&mut db, board, first, item)
            .unwrap()
            .value,
        CellValue::Date(None)
    );
    db.batch_execute("ALTER TABLE item_activity DROP CONSTRAINT reject_settled_date")
        .unwrap();
    let mut tx = db.transaction().unwrap();
    let renamed = change(&mut tx, "Ink", 1).unwrap();
    assert_eq!((renamed.revision, renamed.item.revision), (2, 2));
    tx.commit().unwrap();
    assert_eq!(
        db.query_one("SELECT count(*) FROM automation_runs", &[])
            .unwrap()
            .get::<_, i64>(0),
        4
    );
    assert_eq!(
        store::current_cell(&mut db, board, first, item)
            .unwrap()
            .value,
        CellValue::Date(Some(DateValue::new("2023-06-17".into(), None)))
    );
    assert_eq!(
        store::current_cell(&mut db, board, clock, item)
            .unwrap()
            .value,
        CellValue::Date(Some(DateValue::new(
            "2023-07-02".into(),
            Some("09:15:07".into())
        )))
    );
    let entries = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    assert_eq!(entries.len(), 5);
    assert_eq!(entries.iter().filter(|e| e.field == "Date").count(), 3);
    assert!(entries.iter().all(|e| e.after != "2023-06-16"));
    assert_eq!(
        db.query_one("SELECT count(*) FROM notification_deliveries", &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
    // A later cascade returns Date to its original value. Its intermediate date
    // must never reach row triggers, clocks, stamps, or history.
    let prior = db
        .query_one(
            "SELECT xmin::text,revision FROM item_cells WHERE column_id=$1",
            &[&first],
        )
        .unwrap();
    let xmin: String = prior.get(0);
    assert_eq!(prior.get::<_, i64>(1), 2);
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_intermediate_date CHECK(date_value<>DATE '2023-06-16') NOT VALID").unwrap();
    let mut tx = db.transaction().unwrap();
    let renamed = change(&mut tx, "Wash", 2).unwrap();
    assert_eq!((renamed.revision, renamed.item.revision), (3, 3));
    tx.commit().unwrap();
    assert_eq!(
        db.query_one("SELECT count(*) FROM automation_runs", &[])
            .unwrap()
            .get::<_, i64>(0),
        8
    );
    let final_row = db
        .query_one(
            "SELECT xmin::text,revision FROM item_cells WHERE column_id=$1",
            &[&first],
        )
        .unwrap();
    assert_eq!(final_row.get::<_, String>(0), xmin);
    assert_eq!(final_row.get::<_, i64>(1), 2);
    assert_eq!(
        db.query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&item.as_uuid(), &format!("cell:{first}")]
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    let entries = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    assert_eq!(entries.len(), 7);
    assert_eq!(entries.iter().filter(|e| e.field == "Date").count(), 3);

    // A block can target its own trigger column. Its effect must not trigger
    // it again, and a repeated delivery must not advance the date a second time.
    let mut tx = db.transaction().unwrap();
    let definition = serde_json::from_value(serde_json::json!({
        "trigger": {"kind":"column_changed", "column_id":clock.to_string()},
        "actions": [{"kind":"push_date", "column_id":clock.to_string(), "days":1}]
    }))
    .unwrap();
    automation::save(
        &mut tx,
        board.as_uuid(),
        &automation::SaveInput {
            id: automation::rule_id(Uuid::new_v4()),
            expected_revision: 0,
            name: "Push Clock when Clock changes".into(),
            enabled: true,
            definition,
        },
        actor,
    )
    .unwrap();
    for expected_runs in [1, 0] {
        let event = automation::Event::column_changed(
            actor,
            &clock.to_string(),
            Some("2023-07-02".into()),
            Some("2023-07-03".into()),
            Some("clock:3".into()),
        );
        assert_eq!(
            automation::apply(&mut tx, board, item, event).unwrap(),
            expected_runs
        );
    }
    assert_eq!(
        store::current_cell(&mut tx, board, clock, item)
            .unwrap()
            .value,
        CellValue::Date(Some(DateValue::new(
            "2023-07-04".into(),
            Some("09:15:07".into())
        )))
    );
    tx.rollback().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn date_pair_calendar_history_reconnect_and_rollback_are_atomic() {
    use boardcraft_board::{
        history,
        store::{CellValue, ColumnError, ColumnKind, CreateColumn, DateValue},
    };
    let config = test_config();
    let schema = format!("date_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(801)).unwrap();
    let item = ItemId::new(Uuid::from_u128(802)).unwrap();
    let date = Uuid::from_u128(803);
    let empty = Uuid::from_u128(804);
    let actor = Uuid::from_u128(805);
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let mut tx = db.transaction().unwrap();
    for (id, title, board_revision, position) in [(date, "Date", 1, 1), (empty, "Empty date", 2, 2)]
    {
        store::create_column(
            &mut tx,
            board,
            &CreateColumn {
                id,
                title: title.into(),
                board_revision,
                column_revision: 0,
                position,
                width: 160,
                kind: ColumnKind::Date,
                button: None,
                auto_number: None,
                progress_tracking: None,
                formula: None,
                mirror: None,
                extraction: None,
                done_status_labels: None,
                labels: None,
            },
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>, column, value| {
        let (saved, before) =
            store::save_cell(tx, board, column, item, 1, CellValue::Date(value)).unwrap();
        history::record_cell_change(
            tx,
            board,
            column,
            item,
            saved.revision,
            saved.was_created(),
            &before,
            &saved.value,
            actor,
            "Review",
        )
        .unwrap();
        saved
    };
    let pair =
        |date: &str, time: Option<&str>| Some(DateValue::new(date.into(), time.map(str::to_owned)));
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, date, pair("2026-11-29", Some("09:15:07"))).revision,
        2
    );
    assert_eq!(
        write(&mut tx, date, pair("2026-11-29", Some("09:15:07"))).revision,
        2
    );
    tx.commit().unwrap();
    let entries = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().any(|e| e.after == "2026-11-29"));
    assert!(entries.iter().any(|e| e.after == "09:15:07"));
    assert_eq!(entries.iter().filter(|e| e.after == "[]").count(), 2);
    let mut db = reconnect(&config, &schema);
    assert_eq!(
        store::current_cell(&mut db, board, date, item)
            .unwrap()
            .value,
        CellValue::Date(pair("2026-11-29", Some("09:15:07")))
    );
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, date, pair("2026-11-29", Some("00:00:00"))).revision,
        3
    );
    assert_eq!(write(&mut tx, date, pair("2026-11-29", None)).revision, 4);
    assert_eq!(write(&mut tx, date, None).revision, 5);
    assert_eq!(write(&mut tx, date, None).revision, 5);
    assert_eq!(write(&mut tx, empty, None).revision, 6);
    assert_eq!(write(&mut tx, empty, None).revision, 6);
    tx.commit().unwrap();
    let entries = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    assert_eq!(entries.len(), 9);
    assert_eq!(
        entries.iter().filter(|e| e.field == "Empty date").count(),
        2
    );
    for (date_text, clock, expected_clock, expected_range) in [
        ("1900-02-29", None, false, false),
        ("0000-01-01", None, false, false),
        ("2026-11-29", Some("24:00:00"), false, false),
        ("2026-11-29", Some("09:15"), false, false),
        ("2026-11-29", Some("09:15:07.1"), false, false),
        ("1991-10-27", Some("02:30:00"), true, false),
        ("1992-03-01", Some("02:30:00"), true, false),
        ("0001-01-01", Some("00:00:00"), false, true),
    ] {
        let mut tx = db.transaction().unwrap();
        let error = store::save_cell(
            &mut tx,
            board,
            date,
            item,
            1,
            CellValue::Date(pair(date_text, clock)),
        )
        .unwrap_err();
        assert!(
            match error {
                ColumnError::DateClock => expected_clock,
                ColumnError::DateRange => expected_range,
                ColumnError::Invalid => !expected_clock && !expected_range,
                _ => false,
            },
            "{date_text} {clock:?}"
        );
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, date, pair("0001-01-01", None)).revision, 7);
    tx.rollback().unwrap();
    db.batch_execute("ALTER TABLE item_activity ADD CONSTRAINT reject_date_history CHECK(after_value<>'2026-12-01') NOT VALID").unwrap();
    let mut tx = db.transaction().unwrap();
    let (saved, before) = store::save_cell(
        &mut tx,
        board,
        date,
        item,
        1,
        CellValue::Date(pair("2026-12-01", Some("01:02:03"))),
    )
    .unwrap();
    assert!(matches!(
        history::record_cell_change(
            &mut tx,
            board,
            date,
            item,
            saved.revision,
            saved.was_created(),
            &before,
            &saved.value,
            actor,
            "Review"
        ),
        Err(ColumnError::Database(_))
    ));
    tx.rollback().unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, date, item)
            .unwrap()
            .value,
        CellValue::Date(None)
    );
    assert_eq!(
        store::current_cell(&mut db, board, date, item)
            .unwrap()
            .revision,
        6
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, item)
            .unwrap()
            .len(),
        9
    );
    for payload in [
        "date_value=DATE '0001-01-01',time_value=TIME '00:00:00'",
        "date_value=NULL,time_value=TIME '01:00:00'",
        "date_value=DATE '2026-11-29',time_value=TIME '01:00:00.1'",
        "date_value=DATE '1992-03-01',time_value=TIME '02:30:00'",
    ] {
        assert!(
            db.batch_execute(&format!(
                "UPDATE item_cells SET {payload} WHERE column_id='{date}'"
            ))
            .is_err()
        );
    }
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn number_upgrade_preserves_text_and_status_and_exact_values_survive_recovery() {
    use boardcraft_board::{
        history,
        store::{CellValue, ColumnError, ColumnKind, CreateColumn},
    };
    let config = test_config();
    let schema = format!("number_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    for (index, migration) in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
        include_str!("../migrations/0022_shared_cell_revision.sql"),
        include_str!("../migrations/0023_columns_and_cells.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(80)).unwrap();
    let item = ItemId::new(Uuid::from_u128(81)).unwrap();
    let text = Uuid::from_u128(82);
    let number = Uuid::from_u128(83);
    let actor = Uuid::from_u128(84);
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO board_columns(board_id,id,title,kind,position,width) VALUES($1,$2,'Text','text',1,160)", &[&board.as_uuid(),&text]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision) VALUES($1,$2,$3,'text','  retained  ',1)", &[&board.as_uuid(),&text,&item.as_uuid()]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&board.as_uuid(),&status,&item.as_uuid()]).unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, text, item)
            .unwrap()
            .value,
        CellValue::Text(Some("  retained  ".into()))
    );
    assert_eq!(
        store::current_cell(&mut db, board, status, item)
            .unwrap()
            .value,
        CellValue::Status(Some("done".into()))
    );
    let input = CreateColumn {
        id: number,
        board_revision: 1,
        column_revision: 0,
        title: "Numbers".into(),
        kind: ColumnKind::Number,
        position: 2,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &input).unwrap();
    store::create_column(&mut tx, board, &input).unwrap();
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let (first_clear, before) =
        store::save_cell(&mut tx, board, number, item, 1, CellValue::Number(None)).unwrap();
    assert_eq!(first_clear.revision, 2);
    history::record_cell_change(
        &mut tx,
        board,
        number,
        item,
        first_clear.revision,
        first_clear.was_created(),
        &before,
        &first_clear.value,
        actor,
        "Owner",
    )
    .unwrap();
    let (repeat_clear, before) =
        store::save_cell(&mut tx, board, number, item, 1, CellValue::Number(None)).unwrap();
    assert_eq!(repeat_clear.revision, 2);
    history::record_cell_change(
        &mut tx,
        board,
        number,
        item,
        repeat_clear.revision,
        repeat_clear.was_created(),
        &before,
        &repeat_clear.value,
        actor,
        "Owner",
    )
    .unwrap();
    tx.commit().unwrap();
    let mut revision = 2;
    for (source, expected) in [
        ("9007199254740993", "9007199254740993"),
        (
            "0.1234567890123456789012345678",
            "0.1234567890123456789012345678",
        ),
        ("+001.2300", "1.2300"),
        (
            "-79228162514264337593543950335",
            "-79228162514264337593543950335",
        ),
    ] {
        let mut tx = db.transaction().unwrap();
        let (saved, before) = store::save_cell(
            &mut tx,
            board,
            number,
            item,
            1,
            CellValue::Number(Some(source.into())),
        )
        .unwrap();
        revision += 1;
        assert_eq!(saved.revision, revision);
        assert_eq!(saved.value, CellValue::Number(Some(expected.into())));
        history::record_cell_change(
            &mut tx,
            board,
            number,
            item,
            saved.revision,
            saved.was_created(),
            &before,
            &saved.value,
            actor,
            "Owner",
        )
        .unwrap();
        tx.commit().unwrap();
        drop(db);
        db = reconnect(&config, &schema);
        assert_eq!(
            store::current_cell(&mut db, board, number, item)
                .unwrap()
                .value,
            saved.value
        );
        let mut tx = db.transaction().unwrap();
        let (noop, _) = store::save_cell(&mut tx, board, number, item, 1, saved.value).unwrap();
        assert_eq!(noop.revision, revision);
        tx.commit().unwrap();
        if expected == "1.2300" {
            let durable_revision = revision;
            let durable_version: String = db
                .query_one(
                    "SELECT xmin::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
                    &[&number, &item.as_uuid()],
                )
                .unwrap()
                .get(0);
            // The source accepts each different scale against the durable
            // spelling, but numeric property tracking leaves that spelling intact.
            for _ in 0..2 {
                let mut tx = db.transaction().unwrap();
                let (accepted, before) = store::save_cell(
                    &mut tx,
                    board,
                    number,
                    item,
                    1,
                    CellValue::Number(Some("1.23000".into())),
                )
                .unwrap();
                revision += 1;
                assert_eq!(accepted.revision, revision);
                assert_eq!(accepted.value, CellValue::Number(Some("1.23000".into())));
                let durable = store::current_cell(&mut tx, board, number, item).unwrap();
                assert_eq!(durable.value, CellValue::Number(Some("1.2300".into())));
                assert_eq!(durable.revision, revision);
                history::record_cell_change(
                    &mut tx,
                    board,
                    number,
                    item,
                    durable.revision,
                    accepted.was_created(),
                    &before,
                    &durable.value,
                    actor,
                    "Owner",
                )
                .unwrap();
                assert_eq!(
                    durable.with_accepted_scale(&accepted).value,
                    CellValue::Number(Some("1.23000".into()))
                );
                tx.commit().unwrap();
                drop(db);
                db = reconnect(&config, &schema);
                let stored = db.query_one("SELECT c.number_value::text,c.revision,f.revision,c.xmin::text FROM item_cells c JOIN item_field_revisions f ON f.item_id=c.item_id AND f.field='cell:'||c.column_id WHERE c.column_id=$1 AND c.item_id=$2", &[&number,&item.as_uuid()]).unwrap();
                assert_eq!(stored.get::<_, String>(0), "1.2300");
                assert_eq!(stored.get::<_, i64>(1), durable_revision);
                assert_eq!(stored.get::<_, i64>(2), revision);
                assert_eq!(stored.get::<_, String>(3), durable_version);
                assert_eq!(
                    history::entries(&mut db.transaction().unwrap(), board, item)
                        .unwrap()
                        .len(),
                    5
                );
            }
            let mut tx = db.transaction().unwrap();
            let (noop, _) = store::save_cell(
                &mut tx,
                board,
                number,
                item,
                1,
                CellValue::Number(Some("1.2300".into())),
            )
            .unwrap();
            assert_eq!(noop.revision, revision);
            let (accepted, _) = store::save_cell(
                &mut tx,
                board,
                number,
                item,
                1,
                CellValue::Number(Some("1.230000".into())),
            )
            .unwrap();
            assert_eq!(accepted.revision, revision + 1);
            store::save_cell(
                &mut tx,
                board,
                number,
                item,
                1,
                CellValue::Number(Some("2.50".into())),
            )
            .unwrap();
            assert_eq!(
                store::current_cell(&mut tx, board, number, item)
                    .unwrap()
                    .with_accepted_scale(&accepted)
                    .value,
                CellValue::Number(Some("2.50".into()))
            );
            tx.rollback().unwrap();
            let durable = store::current_cell(&mut db, board, number, item).unwrap();
            assert_eq!(durable.revision, revision);
            assert_eq!(durable.value, CellValue::Number(Some("1.2300".into())));
            assert_eq!(
                db.query_one(
                    "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
                    &[&item.as_uuid(), &format!("cell:{number}")]
                )
                .unwrap()
                .get::<_, i64>(0),
                revision
            );
        }
    }
    let mut tx = db.transaction().unwrap();
    for invalid in [
        "1e3",
        "1,234",
        "",
        "79228162514264337593543950336",
        "0.00000000000000000000000000001",
    ] {
        assert!(matches!(
            store::save_cell(
                &mut tx,
                board,
                number,
                item,
                revision,
                CellValue::Number(Some(invalid.into()))
            ),
            Err(ColumnError::NumberFormat | ColumnError::NumberInexact)
        ));
    }
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            number,
            item,
            revision + 1,
            CellValue::Number(None)
        ),
        Err(ColumnError::Conflict)
    ));
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            text,
            item,
            revision,
            CellValue::Number(None)
        ),
        Err(ColumnError::Invalid)
    ));
    let (cleared, before) =
        store::save_cell(&mut tx, board, number, item, 1, CellValue::Number(None)).unwrap();
    history::record_cell_change(
        &mut tx,
        board,
        number,
        item,
        cleared.revision,
        cleared.was_created(),
        &before,
        &cleared.value,
        actor,
        "Owner",
    )
    .unwrap();
    tx.rollback().unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, number, item)
            .unwrap()
            .revision,
        revision
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, item)
            .unwrap()
            .len(),
        6
    );
    // A storage rejection aborts the cell and its shared item revision together.
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_number_test CHECK(number_value IS NULL OR number_value<>42)").unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            number,
            item,
            1,
            CellValue::Number(Some("42".into()))
        ),
        Err(ColumnError::Database(_))
    ));
    tx.rollback().unwrap();
    db.batch_execute("ALTER TABLE item_cells DROP CONSTRAINT reject_number_test")
        .unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, number, item)
            .unwrap()
            .revision,
        revision
    );
    let mut tx = db.transaction().unwrap();
    let (cleared, before) =
        store::save_cell(&mut tx, board, number, item, 1, CellValue::Number(None)).unwrap();
    history::record_cell_change(
        &mut tx,
        board,
        number,
        item,
        cleared.revision,
        cleared.was_created(),
        &before,
        &cleared.value,
        actor,
        "Owner",
    )
    .unwrap();
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    let cleared = store::current_cell(&mut db, board, number, item).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value),
        (revision + 1, CellValue::Number(None))
    );
    let stamp: i64 = db
        .query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&item.as_uuid(), &format!("cell:{number}")],
        )
        .unwrap()
        .get(0);
    assert_eq!(stamp, revision + 1);
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, item)
            .unwrap()
            .len(),
        7
    );
    assert_eq!(
        store::read_columns(&mut db, board)
            .unwrap()
            .columns
            .iter()
            .filter(|column| column.kind == ColumnKind::Number)
            .count(),
        1
    );
    // The typed storage boundary rejects malformed payloads, even outside the Rust writer.
    for expression in [
        "1e100::numeric",
        "0.00000000000000000000000000001",
        "'NaN'::numeric",
    ] {
        assert!(
            db.batch_execute(&format!(
                "UPDATE item_cells SET number_value={expression} WHERE column_id='{number}'"
            ))
            .is_err(),
            "accepted {expression}"
        );
    }
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn checkbox_upgrade_preserves_populated_scalars_and_records_nullable_values_atomically() {
    use boardcraft_board::{
        history,
        store::{CellValue, ColumnError, ColumnKind, CreateColumn},
    };
    let config = test_config();
    let schema = format!("checkbox_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    for (index, migration) in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
        include_str!("../migrations/0022_shared_cell_revision.sql"),
        include_str!("../migrations/0023_columns_and_cells.sql"),
        include_str!("../migrations/0024_number_cells.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(90)).unwrap();
    let item = ItemId::new(Uuid::from_u128(91)).unwrap();
    let checkbox = Uuid::from_u128(92);
    let text = Uuid::from_u128(93);
    let number = Uuid::from_u128(94);
    let actor = Uuid::from_u128(95);
    let empty = Uuid::from_u128(96);
    let rejected = Uuid::from_u128(97);
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO board_columns(board_id,id,title,kind,position,width) VALUES($1,$2,'Notes','text',1,160),($1,$3,'Budget','number',2,160)",&[&board.as_uuid(),&text,&number]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision) VALUES($1,$2,$3,'text','  keep  ',1)",&[&board.as_uuid(),&text,&item.as_uuid()]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,number_value,revision) VALUES($1,$2,$3,'number',12.50,1)",&[&board.as_uuid(),&number,&item.as_uuid()]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)",&[&board.as_uuid(),&status,&item.as_uuid()]).unwrap();
    let number_version: String = db
        .query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1",
            &[&number],
        )
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    history::record_cell_change(
        &mut tx,
        board,
        text,
        item,
        1,
        false,
        &CellValue::Text(None),
        &CellValue::Text(Some("  keep  ".into())),
        actor,
        "Owner",
    )
    .unwrap();
    tx.commit().unwrap();
    let original_history = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let migrated_history = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    assert_eq!(migrated_history.len(), 1);
    assert_eq!(migrated_history[0].id, original_history[0].id);
    assert_eq!(
        migrated_history[0].occurred_at,
        original_history[0].occurred_at
    );
    assert_eq!(
        (
            &*migrated_history[0].field,
            &*migrated_history[0].before,
            &*migrated_history[0].after
        ),
        ("Notes", "", "  keep  ")
    );
    assert_eq!(
        store::current_cell(&mut db, board, text, item)
            .unwrap()
            .value,
        CellValue::Text(Some("  keep  ".into()))
    );
    assert_eq!(
        store::current_cell(&mut db, board, number, item)
            .unwrap()
            .value,
        CellValue::Number(Some("12.50".into()))
    );
    assert_eq!(
        store::current_cell(&mut db, board, status, item)
            .unwrap()
            .value,
        CellValue::Status(Some("done".into()))
    );

    let definition = |id, title: &str, board_revision, position| CreateColumn {
        id,
        board_revision,
        column_revision: 0,
        title: title.into(),
        kind: ColumnKind::Checkbox,
        position,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    let input = definition(checkbox, "Checkbox", 1, 3);
    store::create_column(&mut tx, board, &input).unwrap();
    store::create_column(&mut tx, board, &input).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>, column, value| {
        let (saved, before) =
            store::save_cell(tx, board, column, item, 1, CellValue::Checkbox(value)).unwrap();
        history::record_cell_change(
            tx,
            board,
            column,
            item,
            saved.revision,
            saved.was_created(),
            &before,
            &saved.value,
            actor,
            "Owner",
        )
        .unwrap();
        saved
    };
    let mut tx = db.transaction().unwrap();
    let first = write(&mut tx, checkbox, Some(false));
    assert!(first.was_created());
    assert_eq!(first.revision, 2);
    assert_eq!(first.value, CellValue::Checkbox(Some(false)));
    assert_eq!(first.value.content(), Some("false"));
    let noop = write(&mut tx, checkbox, Some(false));
    assert!(!noop.was_created());
    assert_eq!(noop.revision, 2);
    let checked = write(&mut tx, checkbox, Some(true));
    assert_eq!(checked.revision, 3);
    let cleared = write(&mut tx, checkbox, None);
    assert_eq!(cleared.revision, 4);
    assert_eq!(write(&mut tx, checkbox, None).revision, 4);
    tx.commit().unwrap();
    let entries = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    let entries: Vec<_> = entries
        .iter()
        .filter(|entry| entry.field == "Checkbox")
        .collect();
    assert_eq!(entries.len(), 5);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.before.is_empty() && entry.after == "[]")
            .count(),
        2
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry.revision == 2 && entry.before.is_empty() && entry.after == "False")
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry.revision == 3 && entry.before == "False" && entry.after == "True")
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry.revision == 4 && entry.before == "True" && entry.after.is_empty())
    );

    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition(empty, "Empty check", 2, 4)).unwrap();
    assert!(write(&mut tx, empty, None).was_created());
    assert_eq!(write(&mut tx, empty, None).revision, 5);
    tx.commit().unwrap();
    let entries = history::entries(&mut db.transaction().unwrap(), board, item).unwrap();
    let empty_entries: Vec<_> = entries
        .iter()
        .filter(|entry| entry.field == "Empty check")
        .collect();
    assert_eq!(empty_entries.len(), 2);
    assert!(
        empty_entries
            .iter()
            .all(|entry| entry.revision == 5 && entry.before.is_empty() && entry.after == "[]")
    );

    let mut tx = db.transaction().unwrap();
    store::create_column(
        &mut tx,
        board,
        &definition(rejected, "Rejected check", 3, 5),
    )
    .unwrap();
    tx.commit().unwrap();
    db.batch_execute("ALTER TABLE item_activity ADD CONSTRAINT reject_checkbox_arrays CHECK(after_value<>'[]') NOT VALID").unwrap();
    let mut tx = db.transaction().unwrap();
    let (saved, before) = store::save_cell(
        &mut tx,
        board,
        rejected,
        item,
        1,
        CellValue::Checkbox(Some(true)),
    )
    .unwrap();
    assert!(matches!(
        history::record_cell_change(
            &mut tx,
            board,
            rejected,
            item,
            saved.revision,
            saved.was_created(),
            &before,
            &saved.value,
            actor,
            "Owner"
        ),
        Err(ColumnError::Database(_))
    ));
    tx.rollback().unwrap();
    db.batch_execute("ALTER TABLE item_activity DROP CONSTRAINT reject_checkbox_arrays")
        .unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, rejected, item)
            .unwrap()
            .revision,
        5
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM item_cells WHERE column_id=$1",
            &[&rejected]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&item.as_uuid(), &format!("cell:{rejected}")]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, item)
            .unwrap()
            .len(),
        8
    );
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, rejected, Some(true)).revision, 6);
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(
        store::current_cell(&mut db, board, rejected, item)
            .unwrap()
            .value,
        CellValue::Checkbox(Some(true))
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, item)
            .unwrap()
            .len(),
        11
    );
    assert!(
        history::entries(&mut db.transaction().unwrap(), board, item)
            .unwrap()
            .iter()
            .any(|entry| entry.id == original_history[0].id
                && entry.occurred_at == original_history[0].occurred_at
                && entry.field == original_history[0].field
                && entry.before == original_history[0].before
                && entry.after == original_history[0].after)
    );
    assert_eq!(
        db.query_one(
            "SELECT xmin::text FROM item_cells WHERE column_id=$1",
            &[&number]
        )
        .unwrap()
        .get::<_, String>(0),
        number_version
    );
    assert_eq!(
        store::current_cell(&mut db, board, text, item)
            .unwrap()
            .value,
        CellValue::Text(Some("  keep  ".into()))
    );
    assert_eq!(
        store::current_cell(&mut db, board, number, item)
            .unwrap()
            .value,
        CellValue::Number(Some("12.50".into()))
    );
    assert_eq!(
        store::current_cell(&mut db, board, status, item)
            .unwrap()
            .value,
        CellValue::Status(Some("done".into()))
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            checkbox,
            item,
            7,
            CellValue::Checkbox(Some(true))
        ),
        Err(ColumnError::Conflict)
    ));
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            checkbox,
            item,
            1,
            CellValue::Text(Some("false".into()))
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    assert!(
        db.execute(
            "UPDATE item_cells SET checked_value=false WHERE column_id=$1",
            &[&text]
        )
        .is_err()
    );
    assert!(
        db.execute(
            "UPDATE item_cells SET text_value='wrong' WHERE column_id=$1",
            &[&checkbox]
        )
        .is_err()
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn text_column_and_cell_survive_reconnect_and_rejected_transactions() {
    use boardcraft_board::{
        history,
        store::{CellValue, ColumnError, ColumnKind, CreateColumn},
    };
    let config = test_config();
    let schema = format!("text_cells_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(70)).unwrap();
    let first = ItemId::new(Uuid::from_u128(71)).unwrap();
    let second = ItemId::new(Uuid::from_u128(72)).unwrap();
    let actor = Uuid::from_u128(73);
    let column = Uuid::from_u128(74);
    let mut seed = Board::new(board);
    seed.add_item(first, "Sketch").unwrap();
    seed.add_item(second, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let original_status = boardcraft_board::columns::read_status(&mut db, board)
        .unwrap()
        .id;
    let input = CreateColumn {
        id: column,
        board_revision: 1,
        column_revision: 0,
        title: " Notes ".into(),
        kind: ColumnKind::Text,
        position: 7,
        width: 240,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &input).unwrap();
    store::create_column(&mut tx, board, &input).unwrap(); // uncertain create replay retains identity
    let columns = store::read_columns(&mut tx, board).unwrap();
    assert_eq!(
        (
            columns.board_revision,
            columns.columns.len(),
            columns.cells.len()
        ),
        (2, 2, 4)
    );
    assert_eq!(columns.columns[0].id, original_status);
    assert_eq!(
        (
            &*columns.columns[1].title,
            columns.columns[1].width,
            columns.columns[1].position
        ),
        ("Notes", 240, 7)
    );
    assert!(
        columns
            .cells
            .iter()
            .filter(|cell| cell.column_id == column)
            .all(|cell| cell.value == CellValue::Text(None) && cell.revision == 1)
    );
    let raw = CellValue::Text(Some("  ink wash  ".into()));
    let (saved, before) = store::save_cell(&mut tx, board, column, first, 1, raw.clone()).unwrap();
    assert_eq!(saved.revision, 2);
    history::record_cell_change(
        &mut tx,
        board,
        column,
        first,
        saved.revision,
        saved.was_created(),
        &before,
        &saved.value,
        actor,
        "Owner",
    )
    .unwrap();
    tx.commit().unwrap();
    drop(db);

    let mut db = reconnect(&config, &schema);
    store::migrate(&mut db).unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, column, first)
            .unwrap()
            .value,
        raw
    );
    let mut tx = db.transaction().unwrap();
    let renamed = history::rename_item(
        &mut tx,
        board,
        first,
        1,
        "Sketch review",
        actor,
        "Owner",
        history::RenameAutomation::Apply,
    )
    .unwrap()
    .item;
    assert_eq!(renamed.revision, 3);
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let (noop, _) = store::save_cell(&mut tx, board, column, first, 1, raw.clone()).unwrap();
    assert_eq!(noop.revision, 3);
    for invalid in [-1, 0, 4] {
        assert!(matches!(
            store::save_cell(
                &mut tx,
                board,
                column,
                first,
                invalid,
                CellValue::Text(None)
            ),
            Err(ColumnError::Conflict)
        ));
    }
    assert!(matches!(
        store::save_cell(&mut tx, board, original_status, first, 1, raw.clone()),
        Err(ColumnError::Invalid)
    ));
    let (clear, before) = store::save_cell(
        &mut tx,
        board,
        column,
        first,
        1,
        CellValue::Text(Some(String::new())),
    )
    .unwrap();
    assert_eq!((clear.revision, &clear.value), (4, &CellValue::Text(None)));
    history::record_cell_change(
        &mut tx,
        board,
        column,
        first,
        clear.revision,
        clear.was_created(),
        &before,
        &clear.value,
        actor,
        "Owner",
    )
    .unwrap();
    let maximum = "🪴".repeat(50_000);
    assert_eq!(
        store::save_cell(
            &mut tx,
            board,
            column,
            second,
            1,
            CellValue::Text(Some(maximum.clone()))
        )
        .unwrap()
        .0
        .revision,
        2
    );
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            column,
            second,
            2,
            CellValue::Text(Some(format!("{maximum}x")))
        ),
        Err(ColumnError::Invalid)
    ));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let entries = history::entries(&mut tx, board, first).unwrap();
    assert_eq!(entries.len(), 4);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.before.is_empty() && entry.after == "[]")
            .count(),
        2
    );
    assert_ne!(entries[0].id, entries[1].id);
    assert_eq!(
        (&*entries[0].field, &*entries[0].before, &*entries[0].after),
        ("Notes", "  ink wash  ", "")
    );
    tx.commit().unwrap();

    // The schema rejects a payload whose column kind disagrees, even outside the app.
    let error = db
        .execute(
            "INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision)
        VALUES($1,$2,$3,'text','wrong kind',4)",
            &[&board.as_uuid(), &original_status, &first.as_uuid()],
        )
        .unwrap_err();
    assert_eq!(error.code(), Some(&SqlState::FOREIGN_KEY_VIOLATION));
    db.execute("UPDATE board_columns SET state=1 WHERE id=$1", &[&column])
        .unwrap();
    assert_eq!(
        store::read_columns(&mut db, board).unwrap().columns.len(),
        1
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(&mut tx, board, column, first, 4, raw),
        Err(ColumnError::Missing)
    ));
    drop(tx);
    db.execute("UPDATE board_columns SET state=0 WHERE id=$1", &[&column])
        .unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, column, second)
            .unwrap()
            .value,
        CellValue::Text(Some(maximum))
    );

    let mut tx = db.transaction().unwrap();
    store::save_cell(
        &mut tx,
        board,
        column,
        second,
        2,
        CellValue::Text(Some("rollback".into())),
    )
    .unwrap();
    tx.commit().unwrap();
    db.batch_execute(
        "ALTER TABLE item_cells ADD UNIQUE(column_id,text_value) DEFERRABLE INITIALLY DEFERRED",
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let (saved, before) = store::save_cell(
        &mut tx,
        board,
        column,
        first,
        4,
        CellValue::Text(Some("rollback".into())),
    )
    .unwrap();
    history::record_cell_change(
        &mut tx,
        board,
        column,
        first,
        saved.revision,
        saved.was_created(),
        &before,
        &saved.value,
        actor,
        "Owner",
    )
    .unwrap();
    assert_eq!(
        tx.commit().unwrap_err().code(),
        Some(&SqlState::UNIQUE_VIOLATION)
    );
    drop(db);
    let mut db = reconnect(&config, &schema);
    let final_cell = store::current_cell(&mut db, board, column, first).unwrap();
    assert_eq!(
        (final_cell.revision, final_cell.value),
        (4, CellValue::Text(None))
    );
    let stamp: i64 = db
        .query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&first.as_uuid(), &format!("cell:{column}")],
        )
        .unwrap()
        .get(0);
    assert_eq!(stamp, 4);
    let mut tx = db.transaction().unwrap();
    assert_eq!(history::entries(&mut tx, board, first).unwrap().len(), 4);
    tx.commit().unwrap();
    // Reviewing an uncertain creation may apply newer settings to that same identity.
    let mut tx = db.transaction().unwrap();
    let update = CreateColumn {
        id: column,
        board_revision: 2,
        column_revision: 1,
        title: "Reviewed notes".into(),
        kind: ColumnKind::Text,
        position: 7,
        width: 300,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    store::create_column(&mut tx, board, &update).unwrap();
    store::create_column(&mut tx, board, &input).unwrap(); // old creation never overwrites the update
    assert!(matches!(
        store::create_column(&mut tx, board, &update),
        Err(ColumnError::Conflict)
    ));
    let stale_column = CreateColumn {
        board_revision: 3,
        ..update
    };
    assert!(matches!(
        store::create_column(&mut tx, board, &stale_column),
        Err(ColumnError::Conflict)
    ));
    let columns = store::read_columns(&mut tx, board).unwrap();
    assert_eq!(columns.board_revision, 3);
    assert_eq!(
        (
            columns.columns[1].id,
            &*columns.columns[1].title,
            columns.columns[1].width,
            columns.columns[1].revision
        ),
        (column, "Reviewed notes", 300, 2)
    );
    assert_eq!(
        store::current_cell(&mut tx, board, column, first)
            .unwrap()
            .revision,
        4
    );
    assert_eq!(
        &*history::entries(&mut tx, board, first).unwrap()[0].field,
        "Notes"
    );
    tx.commit().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn shared_cell_revision_upgrade_preserves_populated_cells_and_history() {
    let config = test_config();
    let schema = format!("cell_upgrade_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    db.batch_execute("CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")
        .unwrap();
    let migrations = [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
    ];
    for (index, migration) in migrations.into_iter().enumerate() {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(50)).unwrap();
    let item = ItemId::new(Uuid::from_u128(51)).unwrap();
    db.execute("INSERT INTO boards(id) VALUES($1)", &[&board.as_uuid()])
        .unwrap();
    db.execute(
        "INSERT INTO status_columns(board_id) VALUES($1)",
        &[&board.as_uuid()],
    )
    .unwrap();
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'main','Items',0,true)", &[&board.as_uuid()]).unwrap();
    db.execute(
        "INSERT INTO board_items(board_id,id,title,position) VALUES($1,$2,'Ink',0)",
        &[&board.as_uuid(), &item.as_uuid()],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET revision=2 WHERE id=$1",
        &[&item.as_uuid()],
    )
    .unwrap();
    let column: Uuid = db
        .query_one(
            "SELECT id FROM status_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO status_cells VALUES($1,$2,$3,'done',9)",
        &[&board.as_uuid(), &column, &item.as_uuid()],
    )
    .unwrap();
    db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value)
        VALUES($1,$2,2,$2,'Owner','name','Sketch','Ink')", &[&board.as_uuid(),&item.as_uuid()]).unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let read = boardcraft_board::columns::read_status(&mut db, board).unwrap();
    assert_eq!(read.id, column);
    assert_eq!(
        (read.cells[0].revision, read.cells[0].value.as_deref()),
        (10, Some("done"))
    );
    let mut tx = db.transaction().unwrap();
    let entries = boardcraft_board::history::entries(&mut tx, board, item).unwrap();
    assert_eq!(
        (entries.len(), &*entries[0].after, entries[0].revision),
        (1, "Ink", 2)
    );
    tx.commit().unwrap();
    let stamp: i64 = db
        .query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&item.as_uuid(), &format!("cell:{column}")],
        )
        .unwrap()
        .get(0);
    assert_eq!(stamp, 10);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn country_upgrade_preserves_pairs_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CountryValue, CreateColumn};
    let config = test_config();
    let schema = format!("country_upgrade_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    for (index, migration) in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0002_item_revision.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0004_item_creation.sql"),
        include_str!("../migrations/0005_item_group_move.sql"),
        include_str!("../migrations/0006_group_reorder.sql"),
        include_str!("../migrations/0007_selection_move.sql"),
        include_str!("../migrations/0008_root_lifecycle.sql"),
        include_str!("../migrations/0009_group_lifecycle.sql"),
        include_str!("../migrations/0010_group_colour.sql"),
        include_str!("../migrations/0011_main_table.sql"),
        include_str!("../migrations/0012_selected_root_archive.sql"),
        include_str!("../migrations/0013_root_trash.sql"),
        include_str!("../migrations/0014_saved_views.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
        include_str!("../migrations/0017_status_cells.sql"),
        include_str!("../migrations/0018_item_activity.sql"),
        include_str!("../migrations/0019_automation_engine.sql"),
        include_str!("../migrations/0020_saved_view_filters.sql"),
        include_str!("../migrations/0021_status_labels.sql"),
        include_str!("../migrations/0022_shared_cell_revision.sql"),
        include_str!("../migrations/0023_columns_and_cells.sql"),
        include_str!("../migrations/0024_number_cells.sql"),
        include_str!("../migrations/0025_checkbox_cells.sql"),
        include_str!("../migrations/0026_date_cells.sql"),
        include_str!("../migrations/0027_personal_date_presentation.sql"),
        include_str!("../migrations/0028_long_text_cells.sql"),
        include_str!("../migrations/0029_rating_cells.sql"),
        include_str!("../migrations/0030_color_picker_cells.sql"),
        include_str!("../migrations/0031_link_cells.sql"),
        include_str!("../migrations/0032_email_cells.sql"),
        include_str!("../migrations/0033_phone_cells.sql"),
        include_str!("../migrations/0034_hour_cells.sql"),
    ]
    .into_iter()
    .enumerate()
    {
        db.batch_execute(migration).unwrap();
        db.execute(
            "INSERT INTO boardcraft_migrations VALUES($1)",
            &[&(index as i32 + 1)],
        )
        .unwrap();
    }
    let board = BoardId::new(Uuid::from_u128(1_581)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(1_582)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_583)).unwrap();
    let actor = Uuid::from_u128(1_585);
    let country = Uuid::from_u128(1_599);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&board.as_uuid(),&status,&sketch.as_uuid()]).unwrap();
    let before_rows = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_agg(jsonb_strip_nulls(to_jsonb(c))||jsonb_build_object('xmin',c.xmin::text) ORDER BY column_id,item_id)::text FROM item_cells c WHERE board_id=$1", &[&board.as_uuid()]).unwrap().get(0)
    };
    let original_rows = before_rows(&mut db);
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    assert_eq!(before_rows(&mut db), original_rows);
    assert_current_migrations(&mut db);
    let definition = CreateColumn {
        id: country,
        board_revision: 1,
        column_revision: 0,
        title: "Country".into(),
        kind: ColumnKind::Country,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value: Option<CountryValue>|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) =
            store::save_cell(tx, board, country, item, 1, CellValue::Country(value))?;
        let durable = store::current_cell(tx, board, country, item)?;
        history::record_cell_change(
            tx,
            board,
            country,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(
            &mut tx,
            sketch,
            Some(CountryValue::new("AU".into(), "Australia".into()))
        )
        .unwrap()
        .revision,
        2
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, country, sketch)
            .unwrap()
            .value,
        CellValue::Country(Some(CountryValue::new("AU".into(), "Australia".into())))
    );
    let mut tx = db.transaction().unwrap();
    let entries = history::entries(&mut tx, board, sketch).unwrap();
    assert_eq!(entries.len(), 4);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| &*entry.field == "Country")
            .count(),
        4
    );
    assert_eq!(history::entries(&mut tx, board, ink).unwrap().len(), 2);
    tx.rollback().unwrap();
    let snapshot = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_agg(to_jsonb(c)||jsonb_build_object('xmin',c.xmin::text) ORDER BY column_id,item_id)::text FROM item_cells c WHERE board_id=$1", &[&board.as_uuid()]).unwrap().get(0)
    };
    let stable = snapshot(&mut db);
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(
            &mut tx,
            sketch,
            Some(CountryValue::new("AU".into(), "Australia".into()))
        )
        .unwrap()
        .revision,
        2
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    for (code, name) in [("NZ", "New Zealand"), ("GB", "United Kingdom")] {
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            write(
                &mut tx,
                sketch,
                Some(CountryValue::new(code.into(), name.into()))
            )
            .unwrap()
            .value,
            CellValue::Country(Some(CountryValue::new(code.into(), name.into())))
        );
        tx.rollback().unwrap();
    }
    for value in [
        CountryValue::new("au".into(), "Australia".into()),
        CountryValue::new("A".into(), "Australia".into()),
        CountryValue::new("AUS".into(), "Australia".into()),
        CountryValue::new("A1".into(), "Australia".into()),
        CountryValue::new("AU".into(), String::new()),
        CountryValue::new("AU".into(), "   ".into()),
        CountryValue::new("AU".into(), "x".repeat(161)),
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            write(&mut tx, sketch, Some(value)),
            Err(ColumnError::CountryFormat)
        ));
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            country,
            sketch,
            1,
            CellValue::Text(Some("AU".into()))
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    for sql in [
        "UPDATE item_cells SET link_text=NULL WHERE kind='country'",
        "UPDATE item_cells SET text_value=NULL WHERE kind='country'",
        "UPDATE item_cells SET link_url='mixed' WHERE kind='country'",
        "UPDATE item_cells SET number_value=1 WHERE kind='country'",
    ] {
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            tx.batch_execute(sql).unwrap_err().code(),
            Some(&SqlState::CHECK_VIOLATION)
        );
        tx.rollback().unwrap();
    }
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_country_review CHECK(kind<>'country' OR text_value IS DISTINCT FROM 'GB')").unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        matches!(write(&mut tx, sketch, Some(CountryValue::new("GB".into(), "United Kingdom".into()))), Err(ColumnError::Database(error)) if error.code()==Some(&SqlState::CHECK_VIOLATION))
    );
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells DROP CONSTRAINT reject_country_review")
        .unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(
            &mut tx,
            sketch,
            Some(CountryValue::new("GB".into(), "United Kingdom".into()))
        )
        .unwrap()
        .revision,
        3
    );
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 4);
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 4);
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(
        store::current_cell(&mut db, board, country, sketch)
            .unwrap()
            .value,
        CellValue::Country(None)
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        8
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn status_shares_item_revision_and_commits_captured_history_atomically() {
    use boardcraft_board::{columns, history};
    let config = test_config();
    let schema = format!("cell_revision_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(40)).unwrap();
    let item = ItemId::new(Uuid::from_u128(41)).unwrap();
    let actor = Uuid::from_u128(42);
    let mut seed = Board::new(board);
    seed.add_item(item, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let mut tx = db.transaction().unwrap();
    let read = columns::read_status(&mut tx, board).unwrap();
    let column = read.id;
    assert_eq!(read.cells[0].revision, 1);
    let (saved, before) = history::set_status(
        &mut tx,
        board,
        column,
        item,
        1,
        Some("working".into()),
        actor,
        "Owner",
    )
    .unwrap();
    assert_eq!((saved.revision, before), (2, None));
    tx.commit().unwrap();

    // A different scalar field advances the same clock. Known older baselines remain valid.
    let mut tx = db.transaction().unwrap();
    let renamed = history::rename_item(
        &mut tx,
        board,
        item,
        1,
        "Ink wash",
        actor,
        "Owner",
        history::RenameAutomation::Apply,
    )
    .unwrap()
    .item;
    assert_eq!(renamed.revision, 3);
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        columns::read_status(&mut tx, board).unwrap().cells[0].revision,
        3
    );
    let (noop, _) = history::set_status(
        &mut tx,
        board,
        column,
        item,
        1,
        Some("working".into()),
        actor,
        "Owner",
    )
    .unwrap();
    assert_eq!(noop.revision, 3);
    for invalid in [0, -1, 4] {
        assert!(matches!(
            history::set_status(&mut tx, board, column, item, invalid, None, actor, "Owner"),
            Err(columns::Error::Conflict)
        ));
    }
    let (cleared, _) =
        history::set_status(&mut tx, board, column, item, 1, None, actor, "Owner").unwrap();
    assert_eq!(cleared.revision, 4);
    tx.commit().unwrap();
    drop(db);

    let mut db = reconnect(&config, &schema);
    store::migrate(&mut db).unwrap();
    let mut tx = db.transaction().unwrap();
    let history = history::entries(&mut tx, board, item).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(
        (&*history[0].field, &*history[0].before, &*history[0].after),
        ("Status", "Working on it", "")
    );
    assert_eq!(
        (&*history[1].before, &*history[1].after),
        ("", "Working on it")
    );
    tx.commit().unwrap();

    // A failure writing history rolls back the accepted cell, item clock and field stamp.
    db.batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> 'Done')")
        .unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        history::set_status(
            &mut tx,
            board,
            column,
            item,
            4,
            Some("done".into()),
            actor,
            "Owner"
        )
        .is_err()
    );
    drop(tx);
    drop(db);
    let mut db = reconnect(&config, &schema);
    let read = columns::read_status(&mut db, board).unwrap();
    assert_eq!(
        (read.cells[0].revision, read.cells[0].value.as_deref()),
        (4, None)
    );
    let stamp: i64 = db
        .query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&item.as_uuid(), &format!("cell:{column}")],
        )
        .unwrap()
        .get(0);
    assert_eq!(stamp, 4);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn reconnect_after_save_rejection_and_failed_commit() {
    let config = test_config();
    let schema = format!("board_test_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();

    let board = BoardId::new(Uuid::from_u128(5)).unwrap();
    let other = BoardId::new(Uuid::from_u128(6)).unwrap();
    let first = ItemId::new(Uuid::from_u128(42)).unwrap();
    let second = ItemId::new(Uuid::from_u128(17)).unwrap();
    let foreign = ItemId::new(Uuid::from_u128(30)).unwrap();
    let actor = Uuid::from_u128(43);
    let mut expected = Board::new(board);
    expected.add_item(first, "Outline").unwrap();
    expected.add_item(second, "Outline").unwrap();
    let mut untouched = Board::new(other);
    untouched
        .add_item(foreign, "  Preserve spelling  ")
        .unwrap();
    store::create_board(&mut db, &expected).unwrap();
    store::create_board(&mut db, &untouched).unwrap();

    let max_title = format!("{}!", "🪴".repeat(127)); // 255 UTF-16 units
    let draft = format!("\t{max_title}  ");
    let mut tx = db.transaction().unwrap();
    let renamed = history::rename_item(
        &mut tx,
        board,
        second,
        1,
        &draft,
        actor,
        "Owner",
        history::RenameAutomation::Apply,
    )
    .unwrap()
    .item;
    assert_eq!(renamed.title, max_title);
    tx.commit().unwrap();
    expected.rename_item(second, &max_title).unwrap();
    drop(db);

    let mut db = reconnect(&config, &schema);
    store::migrate(&mut db).unwrap(); // reopening a populated schema is safe
    assert_eq!(
        store::load_board(&mut db, board).unwrap().unwrap(),
        expected
    );
    for (item, draft, error) in [
        (second, " \t\n".to_owned(), RenameError::BlankTitle),
        (second, "🪴".repeat(128), RenameError::TitleTooLong),
        (
            foreign,
            "Wrong board".to_owned(),
            RenameError::MissingItem(foreign),
        ),
    ] {
        let mut tx = db.transaction().unwrap();
        let renamed = history::rename_item(
            &mut tx,
            board,
            item,
            2,
            &draft,
            actor,
            "Owner",
            history::RenameAutomation::Apply,
        );
        assert!(matches!(renamed,
            Err(history::RenameError::Rejected(actual)) if actual == error));
    }

    // Test-only constraint: UPDATE ... RETURNING succeeds, but COMMIT fails.
    db.batch_execute(
        "ALTER TABLE board_items ADD UNIQUE (board_id, title) DEFERRABLE INITIALLY DEFERRED",
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    history::rename_item(
        &mut tx,
        board,
        second,
        2,
        "Outline",
        actor,
        "Owner",
        history::RenameAutomation::Apply,
    )
    .unwrap();
    assert!(matches!(tx.commit(), Err(e) if e.code() == Some(&SqlState::UNIQUE_VIOLATION)));
    drop(db);

    let mut db = reconnect(&config, &schema);
    assert_eq!(
        store::load_board(&mut db, board).unwrap().unwrap(),
        expected
    );
    assert_eq!(
        store::load_board(&mut db, other).unwrap().unwrap(),
        untouched
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn rename_command_applies_automation_once_and_returns_final_item() {
    use automation::{
        Action, ActionKind, ConditionMode, Definition, Outcome, SaveInput, Trigger, TriggerKind,
    };

    let config = test_config();
    let schema = format!("rename_command_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute(
        "CREATE TABLE accounts(id uuid PRIMARY KEY, username text NOT NULL,
         email text NOT NULL, role text NOT NULL, active boolean NOT NULL)",
    )
    .unwrap();
    let board = BoardId::new(Uuid::from_u128(101)).unwrap();
    let item = ItemId::new(Uuid::from_u128(102)).unwrap();
    let other = ItemId::new(Uuid::from_u128(103)).unwrap();
    let actor = Uuid::from_u128(104);
    let mut seed = Board::new(board);
    seed.add_item(item, "Ink").unwrap();
    seed.add_item(other, "Other").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "INSERT INTO accounts(id,username,email,role,active)
         VALUES($1,'Owner','owner@example.test','owner',true)",
        &[&actor],
    )
    .unwrap();
    let catalog = automation::catalog(&mut db, board.as_uuid()).unwrap();
    let status = catalog
        .columns
        .iter()
        .find(|column| column.kind == "status")
        .unwrap()
        .clone();
    automation::save(
        &mut db,
        board.as_uuid(),
        &SaveInput {
            id: format!("custom-{}", Uuid::from_u128(105).simple()),
            expected_revision: 0,
            name: "Finish renamed work".into(),
            enabled: true,
            definition: Definition {
                trigger: Trigger {
                    kind: TriggerKind::ColumnChanged,
                    column_id: Some("Name".into()),
                    value: None,
                    previous_value: None,
                },
                conditions: Vec::new(),
                actions: vec![Action {
                    kind: ActionKind::ChangeStatus,
                    column_id: Some(status.id.clone()),
                    value: Some("done".into()),
                    person_ids: Vec::new(),
                    days: 0,
                    recipient: None,
                    title: None,
                    message: None,
                    date_basis: None,
                }],
                conditions_mode: ConditionMode::All,
                action_groups: Vec::new(),
            },
        },
        actor,
    )
    .unwrap();
    let status_id = Uuid::parse_str(&status.id).unwrap();
    let status_value = |tx: &mut postgres::Transaction<'_>, item: ItemId| -> Option<String> {
        tx.query_opt(
            "SELECT value FROM item_cells
             WHERE board_id=$1 AND item_id=$2 AND column_id=$3",
            &[&board.as_uuid(), &item.as_uuid(), &status_id],
        )
        .unwrap()
        .and_then(|row| row.get(0))
    };

    let mut tx = db.transaction().unwrap();
    let unchanged = history::rename_item(
        &mut tx,
        board,
        item,
        1,
        "  Ink  ",
        actor,
        "Owner",
        history::RenameAutomation::Apply,
    )
    .unwrap();
    assert!(!unchanged.changed);
    assert_eq!(unchanged.previous_title, "Ink");
    assert_eq!(unchanged.item.title, "Ink");
    assert_eq!(unchanged.item.revision, 1);
    assert!(history::entries(&mut tx, board, item).unwrap().is_empty());
    assert!(status_value(&mut tx, item).is_none());

    let changed = history::rename_item(
        &mut tx,
        board,
        item,
        1,
        "  Ink wash  ",
        actor,
        "Owner",
        history::RenameAutomation::Apply,
    )
    .unwrap();
    assert!(changed.changed);
    assert_eq!(changed.previous_title, "Ink");
    assert_eq!(changed.item.title, "Ink wash");
    assert_eq!(changed.item.revision, 2);
    assert_eq!(status_value(&mut tx, item).as_deref(), Some("done"));
    let entries = history::entries(&mut tx, board, item).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries
            .iter()
            .map(|entry| (
                entry.field.as_str(),
                entry.before.as_str(),
                entry.after.as_str()
            ))
            .collect::<Vec<_>>(),
        [("Status", "", "Done"), ("name", "Ink", "Ink wash"),]
    );
    assert!(entries.iter().all(|entry| entry.revision == 2));

    let noop = history::rename_item(
        &mut tx,
        board,
        item,
        1,
        "Ink wash",
        actor,
        "Owner",
        history::RenameAutomation::Apply,
    )
    .unwrap();
    assert!(!noop.changed);
    assert_eq!(noop.previous_title, "Ink wash");
    assert_eq!(noop.item.revision, 2);
    assert_eq!(history::entries(&mut tx, board, item).unwrap().len(), 2);

    let skipped = history::rename_item(
        &mut tx,
        board,
        other,
        1,
        "Other renamed",
        actor,
        "Owner",
        history::RenameAutomation::Skip,
    )
    .unwrap();
    assert!(skipped.changed);
    assert_eq!(skipped.previous_title, "Other");
    assert_eq!(skipped.item.title, "Other renamed");
    assert_eq!(skipped.item.revision, 2);
    assert!(status_value(&mut tx, other).is_none());
    assert_eq!(
        history::entries(&mut tx, board, other)
            .unwrap()
            .iter()
            .map(|entry| entry.field.as_str())
            .collect::<Vec<_>>(),
        ["name"]
    );
    tx.commit().unwrap();

    let runs = automation::history(&mut db, board.as_uuid(), None, 0).unwrap();
    assert_eq!(runs.runs.len(), 1);
    assert_eq!(runs.runs[0].outcome, Outcome::Succeeded);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn rename_command_leaves_rollback_to_the_caller() {
    use automation::{
        Action, ActionKind, ConditionMode, Definition, SaveInput, Trigger, TriggerKind,
    };

    let config = test_config();
    let schema = format!("rename_rollback_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute(
        "CREATE TABLE accounts(id uuid PRIMARY KEY, username text NOT NULL,
         email text NOT NULL, role text NOT NULL, active boolean NOT NULL)",
    )
    .unwrap();
    let board = BoardId::new(Uuid::from_u128(201)).unwrap();
    let item = ItemId::new(Uuid::from_u128(202)).unwrap();
    let actor = Uuid::from_u128(203);
    let mut seed = Board::new(board);
    seed.add_item(item, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "INSERT INTO accounts(id,username,email,role,active)
         VALUES($1,'Owner','owner@example.test','owner',true)",
        &[&actor],
    )
    .unwrap();
    let catalog = automation::catalog(&mut db, board.as_uuid()).unwrap();
    let status = catalog
        .columns
        .iter()
        .find(|column| column.kind == "status")
        .unwrap()
        .clone();
    automation::save(
        &mut db,
        board.as_uuid(),
        &SaveInput {
            id: format!("custom-{}", Uuid::from_u128(204).simple()),
            expected_revision: 0,
            name: "Finish renamed work".into(),
            enabled: true,
            definition: Definition {
                trigger: Trigger {
                    kind: TriggerKind::ColumnChanged,
                    column_id: Some("Name".into()),
                    value: None,
                    previous_value: None,
                },
                conditions: Vec::new(),
                actions: vec![Action {
                    kind: ActionKind::ChangeStatus,
                    column_id: Some(status.id.clone()),
                    value: Some("done".into()),
                    person_ids: Vec::new(),
                    days: 0,
                    recipient: None,
                    title: None,
                    message: None,
                    date_basis: None,
                }],
                conditions_mode: ConditionMode::All,
                action_groups: Vec::new(),
            },
        },
        actor,
    )
    .unwrap();

    db.batch_execute(
        "ALTER TABLE item_activity ADD CONSTRAINT reject_rename_history
         CHECK (after_value <> 'Rejected title') NOT VALID",
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let rejected = history::rename_item(
        &mut tx,
        board,
        item,
        1,
        "Rejected title",
        actor,
        "Owner",
        history::RenameAutomation::Apply,
    );
    assert!(matches!(rejected, Err(history::RenameError::Database(_))));
    tx.rollback().unwrap();
    let row = db
        .query_one(
            "SELECT title,revision FROM board_items WHERE id=$1",
            &[&item.as_uuid()],
        )
        .unwrap();
    assert_eq!(
        (row.get::<_, String>(0), row.get::<_, i64>(1)),
        ("Ink".into(), 1)
    );
    assert_eq!(
        db.query_one("SELECT count(*) FROM item_activity", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    assert_eq!(
        db.query_one("SELECT count(*) FROM automation_runs", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    db.batch_execute("ALTER TABLE item_activity DROP CONSTRAINT reject_rename_history")
        .unwrap();

    db.batch_execute(
        "ALTER TABLE automation_runs ADD CONSTRAINT reject_rename_run
         CHECK (item_revision <> 2) NOT VALID",
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let failed = history::rename_item(
        &mut tx,
        board,
        item,
        1,
        "Ink wash",
        actor,
        "Owner",
        history::RenameAutomation::Apply,
    );
    assert!(matches!(failed, Err(history::RenameError::Database(_))));
    tx.rollback().unwrap();
    let row = db
        .query_one(
            "SELECT title,revision FROM board_items WHERE id=$1",
            &[&item.as_uuid()],
        )
        .unwrap();
    assert_eq!(
        (row.get::<_, String>(0), row.get::<_, i64>(1)),
        ("Ink".into(), 1)
    );
    for table in ["item_activity", "automation_runs", "item_cells"] {
        assert_eq!(
            db.query_one(&format!("SELECT count(*) FROM {table}"), &[])
                .unwrap()
                .get::<_, i64>(0),
            0,
            "{table} must roll back with the caller's transaction"
        );
    }
    db.batch_execute("ALTER TABLE automation_runs DROP CONSTRAINT reject_rename_run")
        .unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn cell_command_settles_automation_with_original_to_final_activity() {
    use automation::{
        Action, ActionKind, ConditionMode, Definition, Outcome, SaveInput, Trigger, TriggerKind,
    };

    let config = test_config();
    let schema = format!("cell_command_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute(
        "CREATE TABLE accounts(id uuid PRIMARY KEY, username text NOT NULL,
         email text NOT NULL, role text NOT NULL, active boolean NOT NULL)",
    )
    .unwrap();
    let board = BoardId::new(Uuid::from_u128(301)).unwrap();
    let item = ItemId::new(Uuid::from_u128(302)).unwrap();
    let other = ItemId::new(Uuid::from_u128(303)).unwrap();
    let actor = Uuid::from_u128(304);
    let notes = Uuid::from_u128(305);
    let mut seed = Board::new(board);
    seed.add_item(item, "Ink").unwrap();
    seed.add_item(other, "Other").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "INSERT INTO accounts(id,username,email,role,active)
         VALUES($1,'Owner','owner@example.test','owner',true)",
        &[&actor],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position,width)
         VALUES($1,$2,'Notes','text',100,180)",
        &[&board.as_uuid(), &notes],
    )
    .unwrap();
    let catalog = automation::catalog(&mut db, board.as_uuid()).unwrap();
    let status = catalog
        .columns
        .iter()
        .find(|column| column.kind == "status")
        .unwrap()
        .clone();
    let status_id = Uuid::parse_str(&status.id).unwrap();
    automation::save(
        &mut db,
        board.as_uuid(),
        &SaveInput {
            id: format!("custom-{}", Uuid::from_u128(306).simple()),
            expected_revision: 0,
            name: "Finish shipped work".into(),
            enabled: true,
            definition: Definition {
                trigger: Trigger {
                    kind: TriggerKind::ColumnChanged,
                    column_id: Some(notes.to_string()),
                    value: Some("ship".into()),
                    previous_value: None,
                },
                conditions: Vec::new(),
                actions: vec![Action {
                    kind: ActionKind::ChangeStatus,
                    column_id: Some(status.id.clone()),
                    value: Some("done".into()),
                    person_ids: Vec::new(),
                    days: 0,
                    recipient: None,
                    title: None,
                    message: None,
                    date_basis: None,
                }],
                conditions_mode: ConditionMode::All,
                action_groups: Vec::new(),
            },
        },
        actor,
    )
    .unwrap();
    let status_value = |tx: &mut postgres::Transaction<'_>, item: ItemId| -> Option<String> {
        tx.query_opt(
            "SELECT value FROM item_cells
             WHERE board_id=$1 AND item_id=$2 AND column_id=$3",
            &[&board.as_uuid(), &item.as_uuid(), &status_id],
        )
        .unwrap()
        .and_then(|row| row.get(0))
    };
    let save = |tx: &mut postgres::Transaction<'_>,
                item: ItemId,
                revision: i64,
                text: Option<&str>,
                mode: history::CellSaveMode| {
        history::save_cell(
            tx,
            board,
            notes,
            item,
            revision,
            store::CellValue::Text(text.map(str::to_owned)),
            actor,
            "Owner",
            mode,
        )
    };

    let mut tx = db.transaction().unwrap();
    let first = save(
        &mut tx,
        item,
        1,
        Some("draft"),
        history::CellSaveMode::Apply,
    )
    .unwrap();
    assert!(first.changed);
    assert_eq!(first.previous, store::CellValue::Text(None));
    assert_eq!(first.cell.revision, 2);
    assert!(status_value(&mut tx, item).is_none());
    let entries = history::entries(&mut tx, board, item).unwrap();
    assert_eq!(entries.len(), 3);
    let value_rows: Vec<_> = entries
        .iter()
        .filter(|entry| entry.field == "Notes" && entry.after == "draft")
        .collect();
    assert_eq!(value_rows.len(), 1);
    assert_eq!(
        (
            value_rows[0].before.as_str(),
            value_rows[0].revision,
            value_rows[0].column_id
        ),
        ("", 2, Some(notes))
    );
    assert_eq!(
        entries.iter().filter(|entry| entry.after == "[]").count(),
        2
    );

    let noop = save(
        &mut tx,
        item,
        2,
        Some("draft"),
        history::CellSaveMode::Apply,
    )
    .unwrap();
    assert!(!noop.changed);
    assert_eq!(noop.cell.revision, 2);
    assert_eq!(history::entries(&mut tx, board, item).unwrap().len(), 3);
    assert!(status_value(&mut tx, item).is_none());

    let changed = save(&mut tx, item, 2, Some("ship"), history::CellSaveMode::Apply).unwrap();
    assert!(changed.changed);
    assert_eq!(
        changed.previous,
        store::CellValue::Text(Some("draft".into()))
    );
    assert_eq!(changed.cell.revision, 3);
    assert_eq!(
        changed.cell.value,
        store::CellValue::Text(Some("ship".into()))
    );
    assert_eq!(status_value(&mut tx, item).as_deref(), Some("done"));
    let entries = history::entries(&mut tx, board, item).unwrap();
    assert_eq!(entries.len(), 5);
    let status_rows: Vec<_> = entries
        .iter()
        .filter(|entry| entry.field == "Status")
        .collect();
    assert_eq!(status_rows.len(), 1);
    assert_eq!(
        (
            status_rows[0].before.as_str(),
            status_rows[0].after.as_str(),
            status_rows[0].revision,
            status_rows[0].column_id
        ),
        ("", "Done", 3, Some(status_id))
    );
    let final_rows: Vec<_> = entries
        .iter()
        .filter(|entry| entry.field == "Notes" && entry.after == "ship")
        .collect();
    assert_eq!(final_rows.len(), 1);
    assert_eq!(
        (
            final_rows[0].before.as_str(),
            final_rows[0].revision,
            final_rows[0].column_id
        ),
        ("draft", 3, Some(notes))
    );

    // Revisions are known-positive baselines: an absent or future baseline is
    // rejected, while a positive earlier baseline is honest concurrency.
    for baseline in [0, 4] {
        let stale = save(
            &mut tx,
            item,
            baseline,
            Some("later"),
            history::CellSaveMode::Apply,
        );
        assert!(matches!(
            stale,
            Err(history::CellSaveError::Cell(store::ColumnError::Conflict))
        ));
    }
    assert_eq!(history::entries(&mut tx, board, item).unwrap().len(), 5);
    assert_eq!(
        store::current_cell(&mut tx, board, notes, item)
            .unwrap()
            .value,
        store::CellValue::Text(Some("ship".into()))
    );

    // A creation path records the initial cell activity but leaves automation
    // to the enclosing ItemCreated event that evaluates the full snapshot.
    let created = save(
        &mut tx,
        other,
        1,
        Some("ship"),
        history::CellSaveMode::Create { history: true },
    )
    .unwrap();
    assert!(created.changed);
    assert_eq!(created.cell.revision, 2);
    assert!(status_value(&mut tx, other).is_none());
    let entries = history::entries(&mut tx, board, other).unwrap();
    assert_eq!(entries.len(), 3);
    let created_rows: Vec<_> = entries
        .iter()
        .filter(|entry| entry.field == "Notes" && entry.after == "ship")
        .collect();
    assert_eq!(created_rows.len(), 1);
    assert_eq!(
        (created_rows[0].before.as_str(), created_rows[0].revision),
        ("", 2)
    );
    assert_eq!(
        entries.iter().filter(|entry| entry.after == "[]").count(),
        2
    );
    tx.commit().unwrap();

    let runs = automation::history(&mut db, board.as_uuid(), None, 0).unwrap();
    assert_eq!(runs.runs.len(), 1);
    assert_eq!(runs.runs[0].outcome, Outcome::Succeeded);
    assert_eq!(runs.runs[0].item_id, item.as_uuid().to_string());
    assert_eq!(runs.runs[0].item_revision, 3);

    // A rejected history write leaves the accepted value, automation and
    // activity untouched in the caller's rolled-back transaction.
    db.batch_execute(
        "ALTER TABLE item_activity ADD CONSTRAINT reject_cell_history
         CHECK (after_value <> 'rollback') NOT VALID",
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let rejected = save(
        &mut tx,
        item,
        3,
        Some("rollback"),
        history::CellSaveMode::Apply,
    );
    assert!(matches!(rejected, Err(history::CellSaveError::Database(_))));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        store::current_cell(&mut tx, board, notes, item)
            .unwrap()
            .value,
        store::CellValue::Text(Some("ship".into()))
    );
    assert_eq!(
        store::current_item(&mut tx, board, item).unwrap().revision,
        3
    );
    assert_eq!(history::entries(&mut tx, board, item).unwrap().len(), 5);
    tx.rollback().unwrap();
    assert_eq!(
        automation::history(&mut db, board.as_uuid(), None, 0)
            .unwrap()
            .runs
            .len(),
        1
    );
    db.batch_execute("ALTER TABLE item_activity DROP CONSTRAINT reject_cell_history")
        .unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn automation_rule_selection_and_run_are_transactional() {
    use automation::{
        Action, ActionKind, Condition, ConditionMode, ConditionOperator, Definition, Event,
        Outcome, Recipient, SaveInput, Trigger, TriggerKind,
    };
    let config = test_config();
    let schema = format!("automation_test_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute(
        "CREATE TABLE accounts(id uuid PRIMARY KEY, username text NOT NULL,
         email text NOT NULL, role text NOT NULL, active boolean NOT NULL)",
    )
    .unwrap();
    let board = BoardId::new(Uuid::from_u128(7)).unwrap();
    let item = ItemId::new(Uuid::from_u128(8)).unwrap();
    let actor = Uuid::from_u128(9);
    let mut seed = Board::new(board);
    seed.add_item(item, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "INSERT INTO accounts(id,username,email,role,active) VALUES($1,'Owner','owner@example.test','owner',true)",
        &[&actor],
    )
    .unwrap();
    let catalog = automation::catalog(&mut db, board.as_uuid()).unwrap();
    assert!(catalog.column("Name").is_some());
    let status = catalog
        .columns
        .iter()
        .find(|column| column.kind == "status")
        .unwrap()
        .clone();
    let definition = Definition {
        trigger: Trigger {
            kind: TriggerKind::ColumnChanged,
            column_id: Some("Name".into()),
            value: None,
            previous_value: None,
        },
        conditions: vec![Condition {
            column_id: status.id.clone(),
            operator: ConditionOperator::IsNot,
            value: Some("done".into()),
        }],
        actions: vec![Action {
            kind: ActionKind::Notify,
            column_id: None,
            value: None,
            person_ids: Vec::new(),
            days: 0,
            recipient: Some(Recipient::Creator),
            title: Some("Changed".into()),
            message: Some("{item.name} changed".into()),
            date_basis: None,
        }],
        conditions_mode: ConditionMode::All,
        action_groups: Vec::new(),
    };
    let input = SaveInput {
        id: format!("custom-{}", Uuid::from_u128(10).simple()),
        expected_revision: 0,
        name: "Name changes".into(),
        enabled: true,
        definition,
    };
    let saved = automation::save(&mut db, board.as_uuid(), &input, actor).unwrap();
    assert_eq!(saved.revision, 1);
    assert_eq!(saved.trigger, "When Name changes");
    assert!(saved.enabled);

    let mut tx = db.transaction().unwrap();
    let event = Event::column_changed(
        actor,
        "Name",
        Some("Ink".into()),
        Some("Ink 2".into()),
        Some("rename:1".into()),
    );
    assert_eq!(automation::apply(&mut tx, board, item, event).unwrap(), 1);
    tx.commit().unwrap();

    // Replaying the same accepted transition must not queue a second effect.
    let mut tx = db.transaction().unwrap();
    let event = Event::column_changed(
        actor,
        "Name",
        Some("Ink".into()),
        Some("Ink 2".into()),
        Some("rename:1".into()),
    );
    assert_eq!(automation::apply(&mut tx, board, item, event).unwrap(), 0);
    tx.commit().unwrap();
    let runs = automation::history(&mut db, board.as_uuid(), None, 0).unwrap();
    assert_eq!(runs.runs.len(), 1);
    assert_eq!(runs.runs[0].outcome, Outcome::Succeeded);
    let inbox: i64 = db
        .query_one("SELECT count(*) FROM notification_deliveries", &[])
        .unwrap()
        .get(0);
    assert_eq!(inbox, 1);

    // A condition that is not met records the run but applies no action.
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,value,revision)
         VALUES($1,$2,$3,'done',1)",
        &[
            &board.as_uuid(),
            &Uuid::parse_str(&status.id).unwrap(),
            &item.as_uuid(),
        ],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let event = Event::column_changed(
        actor,
        "Name",
        Some("Ink 2".into()),
        Some("Ink 3".into()),
        Some("rename:2".into()),
    );
    assert_eq!(automation::apply(&mut tx, board, item, event).unwrap(), 1);
    tx.commit().unwrap();
    let runs = automation::history(&mut db, board.as_uuid(), None, 0).unwrap();
    assert_eq!(runs.runs[0].outcome, Outcome::ConditionNotMet);
    let inbox: i64 = db
        .query_one("SELECT count(*) FROM notification_deliveries", &[])
        .unwrap()
        .get(0);
    assert_eq!(inbox, 1);

    let mut tx = db.transaction().unwrap();
    let column = Uuid::parse_str(&status.id).unwrap();
    let baseline: i64 = tx
        .query_one(
            "SELECT revision FROM boards WHERE id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    store::change_column_state(&mut tx, board, column, baseline, store::ColumnState::Hidden)
        .unwrap();
    let id = Uuid::from_u128(10);
    let disabled = automation::set_enabled(&mut tx, board.as_uuid(), id, 2, false, actor).unwrap();
    assert!(
        !disabled.enabled
            && disabled
                .dependency_issue
                .unwrap()
                .contains("Column removed")
    );
    assert!(automation::set_enabled(&mut tx, board.as_uuid(), id, 2, true, actor).is_err());
    store::change_column_state(
        &mut tx,
        board,
        column,
        baseline + 1,
        store::ColumnState::Active,
    )
    .unwrap();
    let restored = automation::set_enabled(&mut tx, board.as_uuid(), id, 2, true, actor).unwrap();
    assert!(restored.enabled && restored.dependency_issue.is_none());
    tx.rollback().unwrap();

    // A destination referenced only by a conditional action is still a dependency.
    let mut tx = db.transaction().unwrap();
    tx.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'reserve','Reserve',1,true)",
        &[&board.as_uuid()],
    ).unwrap();
    let mut grouped = input.clone();
    let group_id = Uuid::new_v4();
    grouped.id = automation::rule_id(group_id);
    grouped.name = "Conditional move".into();
    let mut movement = grouped.definition.actions[0].clone();
    movement.kind = ActionKind::MoveToGroup;
    movement.value = Some("reserve".into());
    movement.column_id = Some("Group".into());
    movement.recipient = None;
    movement.title = None;
    movement.message = None;
    grouped
        .definition
        .action_groups
        .push(automation::ActionGroup {
            mode: ConditionMode::All,
            conditions: grouped.definition.conditions.clone(),
            actions: vec![movement],
        });
    automation::save(&mut tx, board.as_uuid(), &grouped, actor).unwrap();
    store::transition_group(
        &mut tx,
        board,
        "reserve",
        store::Lifecycle::Archive,
        baseline,
    )
    .unwrap();
    let disabled =
        automation::set_enabled(&mut tx, board.as_uuid(), group_id, 2, false, actor).unwrap();
    assert!(disabled.dependency_issue.unwrap().contains("Group removed"));
    assert!(automation::set_enabled(&mut tx, board.as_uuid(), group_id, 2, true, actor).is_err());
    assert!(
        automation::set_enabled(&mut tx, board.as_uuid(), id, 1, true, actor)
            .unwrap()
            .enabled
    );
    tx.rollback().unwrap();

    // The same imported decision must never create a second executing recipe.
    let mut tx = db.transaction().unwrap();
    let assigned = Uuid::new_v4();
    tx.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position,legacy_field)
         VALUES($1,$2,'Assigned','people',100,'assigned')",
        &[&assigned, &board.as_uuid()],
    )
    .unwrap();
    tx.execute(
        "UPDATE status_labels SET label='Required' WHERE column_id=$1 AND key='done'",
        &[&column],
    )
    .unwrap();
    let mut canonical = None;
    for name in ["Imported A", "Imported B"] {
        let mut imported = input.clone();
        imported.id = automation::rule_id(Uuid::new_v4());
        imported.name = name.to_owned();
        imported.enabled = false;
        automation::save(&mut tx, board.as_uuid(), &imported, actor).unwrap();
        let id = automation::parse_rule_id(&imported.id).unwrap();
        tx.execute(
            "UPDATE automations SET disposition='review_required' WHERE id=$1",
            &[&id],
        )
        .unwrap();
        let decision = automation::ResolveInput {
            id: imported.id,
            expected_revision: 1,
            product_column_id: status.id.clone(),
            assignee_id: actor.to_string(),
            decision: "  Confirmed the product  ".into(),
        };
        let resolved = automation::resolve(&mut tx, board.as_uuid(), &decision, actor).unwrap();
        assert_eq!(resolved.canonical_rule_id, canonical);
        assert_eq!(
            resolved.disposition,
            if canonical.is_some() {
                automation::Disposition::Obsolete
            } else {
                automation::Disposition::Ready
            }
        );
        assert!(!resolved.enabled && resolved.decision.ends_with(": Confirmed the product"));
        assert!(matches!(
            automation::resolve(&mut tx, board.as_uuid(), &decision, actor),
            Err(automation::StoreError::Conflict)
        ));
        canonical.get_or_insert(resolved.id);
    }
    let canonical_id = automation::parse_rule_id(&canonical.unwrap()).unwrap();
    automation::set_enabled(&mut tx, board.as_uuid(), canonical_id, 2, true, actor).unwrap();
    let mut assignment = input.clone();
    assignment.id = automation::rule_id(Uuid::new_v4());
    assignment.name = "Notify when assigned".into();
    assignment.definition.conditions.clear();
    assignment.definition.trigger.kind = TriggerKind::PersonAssigned;
    assignment.definition.trigger.column_id = Some(assigned.to_string());
    assignment.definition.actions[0].recipient = Some(Recipient::TriggerPeople);
    automation::save(&mut tx, board.as_uuid(), &assignment, actor).unwrap();
    let event = Event::column_changed(
        actor,
        &status.id,
        None,
        Some("done".into()),
        Some("product:1".into()),
    );
    assert_eq!(automation::apply(&mut tx, board, item, event).unwrap(), 2);
    let people: Vec<String> = tx
        .query_one(
            "SELECT people FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&assigned, &item.as_uuid()],
        )
        .unwrap()
        .get(0);
    assert_eq!(people, vec![actor.to_string()]);
    let assignments: i64 = tx
        .query_one(
            "SELECT count(*) FROM notification_deliveries
         WHERE item_id=$1 AND recipient_id=$2 AND kind='assignment'",
            &[&item.as_uuid(), &actor],
        )
        .unwrap()
        .get(0);
    assert_eq!(assignments, 1);
    tx.rollback().unwrap();

    // Revision conflicts protect concurrent edits; archiving disables the rule.
    assert!(matches!(
        automation::set_enabled(
            &mut db,
            board.as_uuid(),
            Uuid::from_u128(10),
            0,
            false,
            actor
        ),
        Err(automation::StoreError::Conflict)
    ));
    let archived =
        automation::set_archived(&mut db, board.as_uuid(), Uuid::from_u128(10), 1, true).unwrap();
    assert!(archived.archived && !archived.enabled);
    assert_eq!(archived.revision, 2);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn button_click_receipts_replay_without_repeating_effects_or_revisions() {
    use automation::{
        Action, ActionKind, ButtonError, Condition, ConditionMode, ConditionOperator, Definition,
        Outcome, Recipient, SaveInput, Trigger, TriggerKind,
    };
    let schema = format!("button_run_test_{}", Uuid::new_v4().simple());
    let mut db = test_config().connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute(
        "CREATE TABLE accounts(id uuid PRIMARY KEY, username text NOT NULL,
         email text NOT NULL, role text NOT NULL, active boolean NOT NULL)",
    )
    .unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let item = ItemId::new(Uuid::new_v4()).unwrap();
    let actor = Uuid::new_v4();
    let button = Uuid::new_v4();
    let mut seed = Board::new(board);
    seed.add_item(item, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "INSERT INTO accounts VALUES($1,'Owner','owner@example.test','owner',true)",
        &[&actor],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let revision = store::read_columns(&mut tx, board).unwrap().board_revision;
    store::create_column(
        &mut tx,
        board,
        &store::CreateColumn {
            id: button,
            board_revision: revision,
            column_revision: 0,
            title: "Run".into(),
            kind: store::ColumnKind::Button,
            position: 1,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        },
    )
    .unwrap();
    tx.commit().unwrap();
    let press = |db: &mut postgres::Client, click| {
        let mut tx = db.transaction().unwrap();
        let outcome = automation::press_button(&mut tx, board, button, item, actor, click)?;
        tx.commit()
            .map_err(|error| ButtonError::Engine(error.into()))?;
        Ok::<_, ButtonError>(outcome)
    };
    assert!(matches!(
        press(&mut db, Uuid::nil()),
        Err(ButtonError::InvalidClick)
    ));
    assert!(matches!(
        press(&mut db, Uuid::new_v4()),
        Err(ButtonError::AutomationRequired)
    ));
    let rule_id = Uuid::new_v4();
    let input = SaveInput {
        id: format!("custom-{}", rule_id.simple()),
        expected_revision: 0,
        name: "Button notification".into(),
        enabled: true,
        definition: Definition {
            trigger: Trigger {
                kind: TriggerKind::ButtonClicked,
                column_id: Some(button.to_string()),
                value: None,
                previous_value: None,
            },
            conditions: Vec::new(),
            conditions_mode: ConditionMode::All,
            action_groups: Vec::new(),
            actions: vec![Action {
                kind: ActionKind::Notify,
                column_id: None,
                value: None,
                person_ids: Vec::new(),
                days: 0,
                recipient: Some(Recipient::Creator),
                title: Some("Clicked".into()),
                message: Some("{item.name}".into()),
                date_basis: None,
            }],
        },
    };
    automation::save(&mut db, board.as_uuid(), &input, actor).unwrap();
    let click = Uuid::new_v4();
    assert_eq!(press(&mut db, click).unwrap(), Outcome::Succeeded);
    assert_eq!(press(&mut db, click).unwrap(), Outcome::Succeeded);
    let counts = |db: &mut postgres::Client| -> (i64, i64, i64) {
        let row = db
            .query_one(
                "SELECT (SELECT revision FROM board_items WHERE id=$1),
                    (SELECT count(*) FROM automation_runs),
                    (SELECT count(*) FROM notification_deliveries)",
                &[&item.as_uuid()],
            )
            .unwrap();
        (row.get(0), row.get(1), row.get(2))
    };
    assert_eq!(counts(&mut db), (2, 1, 1));
    assert_eq!(press(&mut db, Uuid::new_v4()).unwrap(), Outcome::Succeeded);
    assert_eq!(counts(&mut db), (3, 2, 2));

    // A receipt survives disabling/changing the rule. A new click may not run it.
    automation::set_enabled(&mut db, board.as_uuid(), rule_id, 1, false, actor).unwrap();
    assert_eq!(press(&mut db, click).unwrap(), Outcome::Succeeded);
    assert!(matches!(
        press(&mut db, Uuid::new_v4()),
        Err(ButtonError::AutomationRequired)
    ));
    assert_eq!(counts(&mut db), (3, 2, 2));
    let mut conditional = input.clone();
    conditional.expected_revision = 2;
    conditional.definition.conditions = vec![Condition {
        column_id: "Name".into(),
        operator: ConditionOperator::Is,
        value: Some("Not Ink".into()),
    }];
    automation::save(&mut db, board.as_uuid(), &conditional, actor).unwrap();
    let unmet = Uuid::new_v4();
    assert_eq!(press(&mut db, unmet).unwrap(), Outcome::ConditionNotMet);
    assert_eq!(press(&mut db, unmet).unwrap(), Outcome::ConditionNotMet);
    assert_eq!(counts(&mut db), (4, 3, 2));

    // Failure rolls back the revision, effect and receipt; the same click can retry.
    conditional.expected_revision = 3;
    conditional.definition.conditions.clear();
    automation::save(&mut db, board.as_uuid(), &conditional, actor).unwrap();
    assert_eq!(press(&mut db, unmet).unwrap(), Outcome::ConditionNotMet);
    assert_eq!(counts(&mut db), (4, 3, 2));
    db.batch_execute(
        "ALTER TABLE notification_deliveries ADD CONSTRAINT reject_button CHECK (title <> 'Clicked') NOT VALID",
    ).unwrap();
    let rejected = Uuid::new_v4();
    assert!(matches!(
        press(&mut db, rejected),
        Err(ButtonError::Engine(_))
    ));
    assert_eq!(counts(&mut db), (4, 3, 2));
    db.batch_execute("ALTER TABLE notification_deliveries DROP CONSTRAINT reject_button")
        .unwrap();
    assert_eq!(press(&mut db, rejected).unwrap(), Outcome::Succeeded);
    assert_eq!(counts(&mut db), (5, 4, 3));
    let concurrent_click = Uuid::new_v4();
    let mut isolated = test_config();
    isolated.options(&format!("-c search_path={schema}"));
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let writers = (0..2)
        .map(|_| {
            let config = isolated.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let mut connection = config.connect(NoTls).unwrap();
                let mut tx = connection.transaction().unwrap();
                barrier.wait();
                let outcome =
                    automation::press_button(&mut tx, board, button, item, actor, concurrent_click)
                        .unwrap();
                tx.commit().unwrap();
                outcome
            })
        })
        .collect::<Vec<_>>();
    for writer in writers {
        assert_eq!(writer.join().unwrap(), Outcome::Succeeded);
    }
    assert_eq!(counts(&mut db), (6, 5, 4));
    let mut reopened = isolated.connect(NoTls).unwrap();
    assert_eq!(
        press(&mut reopened, concurrent_click).unwrap(),
        Outcome::Succeeded
    );
    assert_eq!(counts(&mut reopened), (6, 5, 4));
    drop(reopened);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn automation_migration_preserves_the_first_slice_rule_and_run() {
    let config = test_config();
    let schema = format!("automation_migration_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    for migration in [
        include_str!("../migrations/0001_boards.sql"),
        include_str!("../migrations/0003_board_groups.sql"),
        include_str!("../migrations/0015_automations.sql"),
        include_str!("../migrations/0016_inbox_notifications.sql"),
    ] {
        db.batch_execute(migration).unwrap();
    }
    let board = Uuid::from_u128(31);
    let item = Uuid::from_u128(32);
    let rule = Uuid::from_u128(33);
    let actor = Uuid::from_u128(34);
    db.execute("INSERT INTO boards(id) VALUES($1)", &[&board])
        .unwrap();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'main','Items',0,true)",
        &[&board],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$2,'main','Ink',0)",
        &[&item, &board],
    )
    .unwrap();
    db.execute(
        "INSERT INTO automations(id,board_id,name,trigger,action,enabled,created_by) VALUES($1,$2,'Audit','item_renamed','record',true,$3)",
        &[&rule, &board, &actor],
    )
    .unwrap();
    db.execute(
        "INSERT INTO automation_runs(id,automation_id,board_id,item_id,item_title) VALUES($1,$2,$3,$4,'Ink 2')",
        &[&Uuid::from_u128(35), &rule, &board, &item],
    )
    .unwrap();
    db.batch_execute(include_str!("../migrations/0019_automation_engine.sql"))
        .unwrap();
    let row = db
        .query_one(
            "SELECT name,definition->'trigger'->>'kind',revision,archived,actions FROM automations WHERE id=$1",
            &[&rule],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Audit");
    assert_eq!(row.get::<_, String>(1), "column_changed");
    assert_eq!(row.get::<_, i32>(2), 1);
    assert!(!row.get::<_, bool>(3));
    assert_eq!(
        row.get::<_, Vec<String>>(4),
        ["Notify Creator: Item {item.name} was renamed."]
    );
    let run = db
        .query_one(
            "SELECT idempotency_key,rule_name,outcome,actor_id FROM automation_runs WHERE automation_id=$1",
            &[&rule],
        )
        .unwrap();
    assert_eq!(
        run.get::<_, String>(0),
        format!("legacy:{}", Uuid::from_u128(35))
    );
    assert_eq!(run.get::<_, String>(1), "Audit");
    assert_eq!(run.get::<_, String>(2), "succeeded");
    assert_eq!(run.get::<_, Uuid>(3), actor);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn week_requires_monday_and_preserves_date_history_atomically() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("week_upgrade_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(1_681)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(1_682)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_683)).unwrap();
    let actor = Uuid::from_u128(1_685);
    let week = Uuid::from_u128(1_699);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&board.as_uuid(),&status,&sketch.as_uuid()]).unwrap();
    let date = Uuid::from_u128(1_684);
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,'Date','date',1)",
        &[&board.as_uuid(), &date],
    )
    .unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,date_value,time_value,revision) VALUES($1,$2,$3,'date',DATE '2026-11-22',TIME '13:15:07',1)",&[&board.as_uuid(),&date,&sketch.as_uuid()]).unwrap();
    let before_rows = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_agg(jsonb_strip_nulls(to_jsonb(c))||jsonb_build_object('xmin',c.xmin::text) ORDER BY column_id,item_id)::text FROM item_cells c WHERE board_id=$1", &[&board.as_uuid()]).unwrap().get(0)
    };
    let original_rows = before_rows(&mut db);
    store::migrate(&mut db).unwrap();
    assert_eq!(before_rows(&mut db), original_rows);
    assert_current_migrations(&mut db);
    let definition = CreateColumn {
        id: week,
        board_revision: 1,
        column_revision: 0,
        title: "Week".into(),
        kind: ColumnKind::Week,
        position: 2,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value: Option<String>|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) = store::save_cell(tx, board, week, item, 1, CellValue::Week(value))?;
        let durable = store::current_cell(tx, board, week, item)?;
        history::record_cell_change(
            tx,
            board,
            week,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    assert_eq!(
        write(&mut tx, sketch, Some("2026-11-30".into()))
            .unwrap()
            .revision,
        2
    );
    tx.commit().unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, week, sketch)
            .unwrap()
            .value,
        CellValue::Week(Some("2026-11-30".into()))
    );
    let mut tx = db.transaction().unwrap();
    assert_eq!(history::entries(&mut tx, board, sketch).unwrap().len(), 3);
    assert_eq!(history::entries(&mut tx, board, ink).unwrap().len(), 2);
    tx.rollback().unwrap();
    let snapshot = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_agg(to_jsonb(c)||jsonb_build_object('xmin',c.xmin::text) ORDER BY column_id,item_id)::text FROM item_cells c WHERE board_id=$1", &[&board.as_uuid()]).unwrap().get(0)
    };
    let stable = snapshot(&mut db);
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some("2026-11-30".into()))
            .unwrap()
            .revision,
        2
    );
    assert_eq!(write(&mut tx, ink, None).unwrap().revision, 2);
    tx.commit().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    let mut tx = db.transaction().unwrap();
    for value in ["2026-12-01", "2026-11-29", "2026-12-06"] {
        assert!(
            matches!(
                write(&mut tx, sketch, Some(value.into())),
                Err(ColumnError::WeekStart)
            ),
            "{value:?}"
        );
    }
    for value in ["2026-02-30", "2026-11-30T00:00", "", "30-11-2026"] {
        assert!(
            matches!(
                write(&mut tx, sketch, Some(value.into())),
                Err(ColumnError::Invalid)
            ),
            "{value:?}"
        );
    }
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    for sql in [
        "UPDATE item_cells SET time_value=TIME '00:00' WHERE kind='week'",
        "UPDATE item_cells SET text_value='x' WHERE kind='week'",
        "UPDATE item_cells SET link_text='x' WHERE kind='week'",
    ] {
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            tx.batch_execute(sql).unwrap_err().code(),
            Some(&SqlState::CHECK_VIOLATION)
        );
        tx.rollback().unwrap();
    }
    db.batch_execute("ALTER TABLE item_cells ADD CONSTRAINT reject_week_review CHECK(kind<>'week' OR date_value IS DISTINCT FROM DATE '2026-12-07')").unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(
        matches!(write(&mut tx, sketch, Some("2026-12-07".into())), Err(ColumnError::Database(error)) if error.code()==Some(&SqlState::CHECK_VIOLATION))
    );
    tx.rollback().unwrap();
    assert_eq!(snapshot(&mut db), stable);
    db.batch_execute("ALTER TABLE item_cells DROP CONSTRAINT reject_week_review")
        .unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        write(&mut tx, sketch, Some("2026-12-07".into()))
            .unwrap()
            .revision,
        3
    );
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 4);
    assert_eq!(write(&mut tx, sketch, None).unwrap().revision, 4);
    tx.commit().unwrap();
    drop(db);
    let mut db = reconnect(&config, &schema);
    assert_eq!(
        store::current_cell(&mut db, board, week, sketch)
            .unwrap()
            .value,
        CellValue::Week(None)
    );
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, sketch)
            .unwrap()
            .len(),
        5
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn column_settings_update_title_width_and_revision_without_touching_cells() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("column_settings_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(1_701)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_702)).unwrap();
    let column = Uuid::from_u128(1_703);
    let actor = Uuid::from_u128(1_704);
    let mut seed = Board::new(board);
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let definition = CreateColumn {
        id: column,
        board_revision: 1,
        column_revision: 0,
        title: "Notes".into(),
        kind: ColumnKind::Text,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(read.board_revision, 2);
    let accepted = read
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    assert_eq!(
        (accepted.title.as_str(), accepted.width, accepted.revision),
        ("Notes", 160, 1)
    );
    let mut tx = db.transaction().unwrap();
    let (saved, previous) = store::save_cell(
        &mut tx,
        board,
        column,
        ink,
        1,
        CellValue::Text(Some("ink".into())),
    )
    .unwrap();
    let durable = store::current_cell(&mut tx, board, column, ink).unwrap();
    history::record_cell_change(
        &mut tx,
        board,
        column,
        ink,
        saved.revision,
        saved.was_created(),
        &previous,
        &durable.value,
        actor,
        "Review",
    )
    .unwrap();
    tx.commit().unwrap();
    let cells = |db: &mut Client| -> String {
        db.query_one("SELECT jsonb_agg(to_jsonb(c)||jsonb_build_object('xmin',c.xmin::text) ORDER BY column_id,item_id)::text FROM item_cells c WHERE board_id=$1", &[&board.as_uuid()]).unwrap().get(0)
    };
    let before_cells = cells(&mut db);
    let before_history = history::entries(&mut db.transaction().unwrap(), board, ink)
        .unwrap()
        .len();
    let settings = CreateColumn {
        id: column,
        board_revision: 2,
        column_revision: 1,
        title: "  Details  ".into(),
        kind: ColumnKind::Text,
        position: 1,
        width: 240,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &settings).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(read.board_revision, 3);
    let accepted = read
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    assert_eq!(
        (accepted.title.as_str(), accepted.width, accepted.revision),
        ("Details", 240, 2)
    );
    assert_eq!(cells(&mut db), before_cells, "cell rows stay untouched");
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, ink)
            .unwrap()
            .len(),
        before_history
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::create_column(
            &mut tx,
            board,
            &CreateColumn {
                id: column,
                board_revision: 2,
                column_revision: 1,
                title: "Stale".into(),
                kind: ColumnKind::Text,
                position: 1,
                width: 160,
                button: None,
                auto_number: None,
                progress_tracking: None,
                formula: None,
                mirror: None,
                extraction: None,
                done_status_labels: None,
                labels: None,
            }
        ),
        Err(ColumnError::Conflict)
    ));
    assert!(matches!(
        store::create_column(
            &mut tx,
            board,
            &CreateColumn {
                id: column,
                board_revision: 3,
                column_revision: 2,
                title: "Details".into(),
                kind: ColumnKind::Number,
                position: 1,
                width: 240,
                button: None,
                auto_number: None,
                progress_tracking: None,
                formula: None,
                mirror: None,
                extraction: None,
                done_status_labels: None,
                labels: None,
            }
        ),
        Err(ColumnError::Missing)
    ));
    assert!(matches!(
        store::create_column(
            &mut tx,
            board,
            &CreateColumn {
                id: column,
                board_revision: 3,
                column_revision: 2,
                title: "   ".into(),
                kind: ColumnKind::Text,
                position: 1,
                width: 240,
                button: None,
                auto_number: None,
                progress_tracking: None,
                formula: None,
                mirror: None,
                extraction: None,
                done_status_labels: None,
                labels: None,
            }
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND kind='status' ORDER BY position,id LIMIT 1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    store::create_column(
        &mut tx,
        board,
        &CreateColumn {
            id: status,
            board_revision: 3,
            column_revision: 1,
            title: "Stage".into(),
            kind: ColumnKind::Status,
            position: 0,
            width: 200,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        },
    )
    .unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(read.board_revision, 4);
    let stage = read
        .columns
        .iter()
        .find(|entry| entry.id == status)
        .unwrap();
    assert_eq!(
        (stage.title.as_str(), stage.width, stage.revision),
        ("Stage", 200, 2)
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn column_reorder_swaps_positions_and_rejects_stale_or_partial_lists() {
    use store::{ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("column_order_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(1_711)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_712)).unwrap();
    let first = Uuid::from_u128(1_713);
    let second = Uuid::from_u128(1_714);
    let mut seed = Board::new(board);
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let mut tx = db.transaction().unwrap();
    for (id, title, position) in [(first, "Notes", 1), (second, "Effort", 2)] {
        let revision = store::read_columns(&mut tx, board).unwrap().board_revision;
        store::create_column(
            &mut tx,
            board,
            &CreateColumn {
                id,
                board_revision: revision,
                column_revision: 0,
                title: title.into(),
                kind: ColumnKind::Text,
                position,
                width: 160,
                button: None,
                auto_number: None,
                progress_tracking: None,
                formula: None,
                mirror: None,
                extraction: None,
                done_status_labels: None,
                labels: None,
            },
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    let baseline = read.board_revision;
    let ids = read
        .columns
        .iter()
        .map(|column| column.id)
        .collect::<Vec<_>>();
    let positions = read
        .columns
        .iter()
        .map(|column| (column.id, column.position, column.revision))
        .collect::<Vec<_>>();
    let index = |id: Uuid| ids.iter().position(|entry| *entry == id).unwrap();
    let mut reordered = ids.clone();
    reordered.swap(index(first), index(second));
    let cells = |db: &mut Client| -> String {
        db.query_one("SELECT COALESCE(jsonb_agg(to_jsonb(c)||jsonb_build_object('xmin',c.xmin::text) ORDER BY column_id,item_id),'[]'::jsonb)::text FROM item_cells c WHERE board_id=$1", &[&board.as_uuid()]).unwrap().get(0)
    };
    let before_cells = cells(&mut db);
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::reorder_columns(&mut tx, board, baseline - 1, &reordered),
        Err(ColumnError::Conflict)
    ));
    assert!(matches!(
        store::reorder_columns(&mut tx, board, baseline, &reordered[..1]),
        Err(ColumnError::Conflict)
    ));
    let mut duplicate = ids.clone();
    duplicate[1] = duplicate[0];
    assert!(matches!(
        store::reorder_columns(&mut tx, board, baseline, &duplicate),
        Err(ColumnError::Conflict)
    ));
    store::reorder_columns(&mut tx, board, baseline, &reordered).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(read.board_revision, baseline + 1);
    let position = |id: Uuid| {
        positions
            .iter()
            .find(|(entry, _, _)| *entry == id)
            .map(|(_, position, revision)| (*position, *revision))
            .unwrap()
    };
    let (first_position, _) = position(first);
    let (second_position, _) = position(second);
    for column in read
        .columns
        .iter()
        .filter(|column| column.id == first || column.id == second)
    {
        let expected = if column.id == first {
            second_position
        } else {
            first_position
        };
        assert_eq!((column.position, column.revision), (expected, 2));
    }
    assert_eq!(cells(&mut db), before_cells, "cell rows stay untouched");
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn column_delete_hides_the_column_and_keeps_values_and_history_for_restore() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("column_delete_{}", Uuid::new_v4().simple());
    let mut db = config.connect(NoTls).unwrap();
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(1_721)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_722)).unwrap();
    let column = Uuid::from_u128(1_723);
    let actor = Uuid::from_u128(1_724);
    let mut seed = Board::new(board);
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let mut tx = db.transaction().unwrap();
    let revision = store::read_columns(&mut tx, board).unwrap().board_revision;
    store::create_column(
        &mut tx,
        board,
        &CreateColumn {
            id: column,
            board_revision: revision,
            column_revision: 0,
            title: "Notes".into(),
            kind: ColumnKind::Text,
            position: 1,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        },
    )
    .unwrap();
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let (saved, previous) = store::save_cell(
        &mut tx,
        board,
        column,
        ink,
        1,
        CellValue::Text(Some("ink".into())),
    )
    .unwrap();
    let durable = store::current_cell(&mut tx, board, column, ink).unwrap();
    history::record_cell_change(
        &mut tx,
        board,
        column,
        ink,
        saved.revision,
        saved.was_created(),
        &previous,
        &durable.value,
        actor,
        "Review",
    )
    .unwrap();
    tx.commit().unwrap();
    let history_rows = history::entries(&mut db.transaction().unwrap(), board, ink)
        .unwrap()
        .len();
    let read = store::read_columns(&mut db, board).unwrap();
    assert!(read.columns.iter().any(|entry| entry.id == column));
    let baseline = read.board_revision;
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::change_column_state(
            &mut tx,
            board,
            column,
            baseline - 1,
            store::ColumnState::Deleted
        ),
        Err(ColumnError::Conflict)
    ));
    store::change_column_state(
        &mut tx,
        board,
        column,
        baseline,
        store::ColumnState::Deleted,
    )
    .unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(read.board_revision, baseline + 1);
    assert!(!read.columns.iter().any(|entry| entry.id == column));
    assert!(!read.cells.iter().any(|cell| cell.column_id == column));
    let stored: i64 = db
        .query_one(
            "SELECT count(*) FROM item_cells WHERE board_id=$1 AND column_id=$2",
            &[&board.as_uuid(), &column],
        )
        .unwrap()
        .get(0);
    assert_eq!(stored, 1, "deleted column values are retained");
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, ink)
            .unwrap()
            .len(),
        history_rows
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::change_column_state(
            &mut tx,
            board,
            column,
            baseline + 1,
            store::ColumnState::Deleted
        ),
        Err(ColumnError::Missing)
    ));
    let baseline = read.board_revision;
    store::change_column_state(&mut tx, board, column, baseline, store::ColumnState::Active)
        .unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    let restored = read
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .expect("restored column");
    assert_eq!(restored.revision, 3);
    assert_eq!(
        read.cells
            .iter()
            .find(|cell| cell.column_id == column)
            .map(|cell| cell.value.clone()),
        Some(CellValue::Text(Some("ink".into())))
    );
    let baseline = read.board_revision;
    let mut tx = db.transaction().unwrap();
    store::change_column_state(&mut tx, board, column, baseline, store::ColumnState::Hidden)
        .unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(read.board_revision, baseline + 1);
    assert!(!read.columns.iter().any(|entry| entry.id == column));
    assert!(!read.cells.iter().any(|cell| cell.column_id == column));
    let hidden = read
        .hidden_columns
        .iter()
        .find(|entry| entry.id == column)
        .expect("hidden column definition");
    assert_eq!(hidden.revision, 4);
    assert_eq!(
        history::entries(&mut db.transaction().unwrap(), board, ink)
            .unwrap()
            .len(),
        history_rows
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::change_column_state(
            &mut tx,
            board,
            column,
            baseline + 1,
            store::ColumnState::Hidden
        ),
        Err(ColumnError::Missing)
    ));
    store::change_column_state(
        &mut tx,
        board,
        column,
        baseline + 1,
        store::ColumnState::Active,
    )
    .unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert!(read.columns.iter().any(|entry| entry.id == column));
    assert!(read.hidden_columns.is_empty());
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn location_keeps_exact_address_coordinates_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, LocationValue};
    let config = test_config();
    let schema = format!("location_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(1_681)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(1_682)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_683)).unwrap();
    let actor = Uuid::from_u128(1_685);
    let location = Uuid::from_u128(1_699);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)",
        &[&board.as_uuid(), &status, &sketch.as_uuid()],
    )
    .unwrap();
    let definition = CreateColumn {
        id: location,
        board_revision: 1,
        column_revision: 0,
        title: "Location".into(),
        kind: ColumnKind::Location,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value: Option<LocationValue>|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) =
            store::save_cell(tx, board, location, item, 1, CellValue::Location(value))?;
        let durable = store::current_cell(tx, board, location, item)?;
        history::record_cell_change(
            tx,
            board,
            location,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    let saved = write(
        &mut tx,
        sketch,
        Some(LocationValue::new(
            "1 George Street, Brisbane".into(),
            "-27.469771".into(),
            "153.025124".into(),
        )),
    )
    .unwrap();
    assert_eq!(saved.revision, 2);
    assert!(matches!(saved.value, CellValue::Location(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let cleared = write(&mut tx, sketch, None).unwrap();
    assert!(matches!(cleared.value, CellValue::Location(None)));
    tx.commit().unwrap();
    for (value, expected) in [
        (
            Some(LocationValue::new(
                String::new(),
                "-27".into(),
                "153".into(),
            )),
            ColumnError::LocationFormat,
        ),
        (
            Some(LocationValue::new(
                "Place".into(),
                "91".into(),
                "153".into(),
            )),
            ColumnError::LocationCoordinate,
        ),
        (
            Some(LocationValue::new(
                "Place".into(),
                " -27".into(),
                "153".into(),
            )),
            ColumnError::LocationCoordinate,
        ),
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            write(&mut tx, ink, value),
            Err(error) if format!("{error:?}") == format!("{expected:?}")
        ));
        tx.rollback().unwrap();
    }
    let rows: i64 = db
        .query_one(
            "SELECT count(*) FROM item_cells WHERE column_id=$1",
            &[&location],
        )
        .unwrap()
        .get(0);
    assert_eq!(rows, 1);
    let history: i64 = db
        .query_one(
            "SELECT count(*) FROM item_activity WHERE column_id=$1",
            &[&location],
        )
        .unwrap()
        .get(0);
    assert_eq!(history, 8);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn timeline_keeps_start_end_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, TimelineValue};
    let config = test_config();
    let schema = format!("timeline_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(1_781)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(1_782)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_783)).unwrap();
    let actor = Uuid::from_u128(1_785);
    let timeline = Uuid::from_u128(1_799);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)",
        &[&board.as_uuid(), &status, &sketch.as_uuid()],
    )
    .unwrap();
    let definition = CreateColumn {
        id: timeline,
        board_revision: 1,
        column_revision: 0,
        title: "Timeline".into(),
        kind: ColumnKind::Timeline,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value: Option<TimelineValue>|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) =
            store::save_cell(tx, board, timeline, item, 1, CellValue::Timeline(value))?;
        let durable = store::current_cell(tx, board, timeline, item)?;
        history::record_cell_change(
            tx,
            board,
            timeline,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    let saved = write(
        &mut tx,
        sketch,
        Some(TimelineValue::new("2026-11-30".into(), "2026-12-06".into())),
    )
    .unwrap();
    assert_eq!(saved.revision, 2);
    assert!(matches!(saved.value, CellValue::Timeline(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let cleared = write(&mut tx, sketch, None).unwrap();
    assert!(matches!(cleared.value, CellValue::Timeline(None)));
    tx.commit().unwrap();
    for (value, expected) in [
        (
            Some(TimelineValue::new("2026-11-30".into(), String::new())),
            ColumnError::TimelineRange,
        ),
        (
            Some(TimelineValue::new("2026-12-06".into(), "2026-11-30".into())),
            ColumnError::TimelineRange,
        ),
        (
            Some(TimelineValue::new("2026-02-30".into(), "2026-03-01".into())),
            ColumnError::TimelineRange,
        ),
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            write(&mut tx, ink, value),
            Err(error) if format!("{error:?}") == format!("{expected:?}")
        ));
        tx.rollback().unwrap();
    }
    let rows: i64 = db
        .query_one(
            "SELECT count(*) FROM item_cells WHERE column_id=$1",
            &[&timeline],
        )
        .unwrap()
        .get(0);
    assert_eq!(rows, 1);
    let history: i64 = db
        .query_one(
            "SELECT count(*) FROM item_activity WHERE column_id=$1",
            &[&timeline],
        )
        .unwrap()
        .get(0);
    assert_eq!(history, 6);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn world_clock_keeps_recognized_zones_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("world_clock_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(1_881)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(1_882)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_883)).unwrap();
    let actor = Uuid::from_u128(1_885);
    let clock = Uuid::from_u128(1_899);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)",
        &[&board.as_uuid(), &status, &sketch.as_uuid()],
    )
    .unwrap();
    let definition = CreateColumn {
        id: clock,
        board_revision: 1,
        column_revision: 0,
        title: "World clock".into(),
        kind: ColumnKind::WorldClock,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value: Option<String>|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) =
            store::save_cell(tx, board, clock, item, 1, CellValue::WorldClock(value))?;
        let durable = store::current_cell(tx, board, clock, item)?;
        history::record_cell_change(
            tx,
            board,
            clock,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    let saved = write(&mut tx, sketch, Some("Australia/Brisbane".into())).unwrap();
    assert_eq!(saved.revision, 2);
    assert!(matches!(saved.value, CellValue::WorldClock(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let utc = write(&mut tx, sketch, Some("UTC".into())).unwrap();
    assert!(matches!(utc.value, CellValue::WorldClock(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let cleared = write(&mut tx, sketch, None).unwrap();
    assert!(matches!(cleared.value, CellValue::WorldClock(None)));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        write(&mut tx, ink, Some("Not/AZone".into())),
        Err(ColumnError::WorldClockZone)
    ));
    tx.rollback().unwrap();
    let rows: i64 = db
        .query_one(
            "SELECT count(*) FROM item_cells WHERE column_id=$1",
            &[&clock],
        )
        .unwrap()
        .get(0);
    assert_eq!(rows, 1);
    let history: i64 = db
        .query_one(
            "SELECT count(*) FROM item_activity WHERE column_id=$1",
            &[&clock],
        )
        .unwrap()
        .get(0);
    assert_eq!(history, 5);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn doc_keeps_title_and_content_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, DocValue};
    let config = test_config();
    let schema = format!("doc_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(1_981)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(1_982)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(1_983)).unwrap();
    let actor = Uuid::from_u128(1_985);
    let doc = Uuid::from_u128(1_999);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)",
        &[&board.as_uuid(), &status, &sketch.as_uuid()],
    )
    .unwrap();
    let definition = CreateColumn {
        id: doc,
        board_revision: 1,
        column_revision: 0,
        title: "monday Doc".into(),
        kind: ColumnKind::Doc,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value: Option<DocValue>|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) = store::save_cell(tx, board, doc, item, 1, CellValue::Doc(value))?;
        let durable = store::current_cell(tx, board, doc, item)?;
        history::record_cell_change(
            tx,
            board,
            doc,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    let saved = write(
        &mut tx,
        sketch,
        Some(DocValue::new(
            "Spec".into(),
            "<p>Hello <strong>world</strong></p>".into(),
        )),
    )
    .unwrap();
    assert_eq!(saved.revision, 2);
    assert!(matches!(saved.value, CellValue::Doc(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let cleared = write(&mut tx, sketch, None).unwrap();
    assert!(matches!(cleared.value, CellValue::Doc(None)));
    tx.commit().unwrap();
    for value in [
        DocValue::new("x".repeat(241), String::new()),
        DocValue::new("Spec".into(), "x".repeat(100_001)),
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            write(&mut tx, ink, Some(value)),
            Err(ColumnError::DocFormat)
        ));
        tx.rollback().unwrap();
    }
    let rows: i64 = db
        .query_one(
            "SELECT count(*) FROM item_cells WHERE column_id=$1",
            &[&doc],
        )
        .unwrap()
        .get(0);
    assert_eq!(rows, 1);
    let history: i64 = db
        .query_one(
            "SELECT count(*) FROM item_activity WHERE column_id=$1",
            &[&doc],
        )
        .unwrap()
        .get(0);
    assert_eq!(history, 6);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn vote_keeps_voters_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, VoteValue};
    let config = test_config();
    let schema = format!("vote_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(2_081)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(2_082)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(2_083)).unwrap();
    let actor = Uuid::from_u128(2_085);
    let other = Uuid::from_u128(2_086);
    let vote = Uuid::from_u128(2_099);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)",
        &[&board.as_uuid(), &status, &sketch.as_uuid()],
    )
    .unwrap();
    let definition = CreateColumn {
        id: vote,
        board_revision: 1,
        column_revision: 0,
        title: "Vote".into(),
        kind: ColumnKind::Vote,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value: Option<VoteValue>|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) = store::save_cell(tx, board, vote, item, 1, CellValue::Vote(value))?;
        let durable = store::current_cell(tx, board, vote, item)?;
        history::record_cell_change(
            tx,
            board,
            vote,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    let saved = write(
        &mut tx,
        sketch,
        Some(VoteValue::new(vec![actor.to_string()])),
    )
    .unwrap();
    assert_eq!(saved.revision, 2);
    assert!(matches!(saved.value, CellValue::Vote(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let two = write(
        &mut tx,
        sketch,
        Some(VoteValue::new(vec![actor.to_string(), other.to_string()])),
    )
    .unwrap();
    assert!(matches!(two.value, CellValue::Vote(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let cleared = write(&mut tx, sketch, Some(VoteValue::new(Vec::new()))).unwrap();
    assert!(matches!(cleared.value, CellValue::Vote(Some(_))));
    tx.commit().unwrap();
    for value in [
        vec!["not-a-uuid".to_owned()],
        vec![actor.to_string(), actor.to_string()],
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            write(&mut tx, ink, Some(VoteValue::new(value))),
            Err(ColumnError::VoteVoters)
        ));
        tx.rollback().unwrap();
    }
    let voters: Vec<String> = db
        .query_one("SELECT people FROM item_cells WHERE column_id=$1", &[&vote])
        .unwrap()
        .get::<_, Option<Vec<String>>>(0)
        .unwrap_or_default();
    assert!(voters.is_empty());
    let history: i64 = db
        .query_one(
            "SELECT count(*) FROM item_activity WHERE column_id=$1",
            &[&vote],
        )
        .unwrap()
        .get(0);
    assert_eq!(history, 5);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn item_id_columns_read_the_item_identity_and_reject_writes() {
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("item_id_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(2_181)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(2_182)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(2_183)).unwrap();
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let definition = CreateColumn {
        id: Uuid::from_u128(2_199),
        board_revision: 1,
        column_revision: 0,
        title: "Item ID".into(),
        kind: ColumnKind::ItemId,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    let ids: Vec<String> = read
        .cells
        .iter()
        .filter(|cell| cell.column_id == definition.id)
        .filter_map(|cell| match &cell.value {
            CellValue::ItemId(id) => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&sketch.as_uuid().to_string()));
    assert!(ids.contains(&ink.as_uuid().to_string()));
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            definition.id,
            sketch,
            1,
            CellValue::ItemId(sketch.as_uuid().to_string()),
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn audit_columns_read_creation_and_last_update_and_reject_writes() {
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, ItemAuditStamp};
    let config = test_config();
    let schema = format!("audit_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(2_281)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(2_282)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(2_283)).unwrap();
    let legacy = ItemId::new(Uuid::from_u128(2_284)).unwrap();
    let actor = Uuid::from_u128(2_285);
    let editor = Uuid::from_u128(2_286);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    seed.add_item(legacy, "Legacy").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "UPDATE board_items SET created_at=NULL WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &legacy.as_uuid()],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET created_by=$3, creation_title=title, created_at='2026-11-30 10:15:00+00' WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &sketch.as_uuid(), &actor],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET created_at='2026-11-30 10:20:00+00' WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &ink.as_uuid()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value,occurred_at)
         VALUES ($1,$2,2,$4,'Review','name','Before','Sketch','2026-11-30 11:00:00.765432+00'),
                ($1,$2,3,$5,'Older','name','Before','Sketch','2026-11-30 10:30:00+00'),
                ($1,$3,2,$4,'Imported earlier','name','Before','Ink','2026-11-29 11:00:00+00'),
                ($1,$6,2,$4,'Review','name','Before','Legacy','2026-11-30 13:00:00+00')",
        &[&board.as_uuid(), &sketch.as_uuid(), &ink.as_uuid(), &editor, &actor, &legacy.as_uuid()],
    )
    .unwrap();
    let creation = Uuid::from_u128(2_299);
    let updated = Uuid::from_u128(2_298);
    for (index, (id, title, kind)) in [
        (creation, "Creation log", ColumnKind::CreationLog),
        (updated, "Last updated", ColumnKind::LastUpdated),
    ]
    .into_iter()
    .enumerate()
    {
        let definition = CreateColumn {
            id,
            board_revision: 1 + index as i64,
            column_revision: 0,
            title: title.into(),
            kind,
            position: 2 + index as i64,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        };
        let mut tx = db.transaction().unwrap();
        store::create_column(&mut tx, board, &definition).unwrap();
        tx.commit().unwrap();
    }
    let read = store::read_columns(&mut db, board).unwrap();
    let creation_cell = read
        .cells
        .iter()
        .find(|cell| cell.column_id == creation && cell.item_id == sketch.as_uuid())
        .unwrap();
    assert_eq!(
        creation_cell.value,
        CellValue::CreationLog(ItemAuditStamp {
            actor_id: Some(actor),
            actor_name: None,
            at: "2026-11-30T10:15:00.000000Z".into(),
        })
    );
    let updated_cell = read
        .cells
        .iter()
        .find(|cell| cell.column_id == updated && cell.item_id == sketch.as_uuid())
        .unwrap();
    assert_eq!(
        updated_cell.value,
        CellValue::LastUpdated(ItemAuditStamp {
            actor_id: Some(editor),
            actor_name: Some("Review".into()),
            at: "2026-11-30T11:00:00.765432Z".into(),
        })
    );
    assert!(read.cells.iter().any(|cell| {
        cell.item_id == legacy.as_uuid()
            && matches!(&cell.value, CellValue::CreationLog(stamp) if stamp.at.is_empty())
    }));
    assert!(read.cells.iter().any(|cell| {
        cell.item_id == legacy.as_uuid()
            && matches!(&cell.value, CellValue::LastUpdated(stamp) if stamp.at == "2026-11-30T13:00:00.000000Z")
    }));
    let mut db = reconnect(&config, &schema);
    let window = store::read_column_window(&mut db, board, &[ink.as_uuid()]).unwrap();
    assert_eq!(
        window
            .cells
            .iter()
            .find(|cell| cell.column_id == updated)
            .unwrap()
            .value,
        CellValue::LastUpdated(ItemAuditStamp {
            actor_id: None,
            actor_name: None,
            at: "2026-11-30T10:20:00.000000Z".into(),
        })
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            creation,
            sketch,
            1,
            creation_cell.value.clone(),
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn progress_tracking_keeps_weights_and_projects_only_active_done_labels() {
    use store::{
        CellValue, ColumnError, ColumnKind, CreateColumn, ProgressTrackingSettings, ProgressWeight,
    };
    let config = test_config();
    let schema = format!("progress_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(42001)).unwrap();
    let item = ItemId::new(Uuid::from_u128(42002)).unwrap();
    let untouched = ItemId::new(Uuid::from_u128(42003)).unwrap();
    let status_b = Uuid::from_u128(42005);
    let status_c = Uuid::from_u128(42006);
    let tracker = Uuid::from_u128(42007);
    let mut seed = Board::new(board);
    seed.add_item(item, "Draft").unwrap();
    seed.add_item(untouched, "Review").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status_a: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute("INSERT INTO board_columns(board_id,id,title,position) VALUES($1,$2,'Review',1),($1,$3,'Shipping',2)",
        &[&board.as_uuid(),&status_b,&status_c]).unwrap();
    let mut definition = CreateColumn {
        id: tracker,
        board_revision: 1,
        column_revision: 0,
        title: "Progress tracking".into(),
        kind: ColumnKind::ProgressTracking,
        position: 5,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let weight = |column_id, basis_points| ProgressWeight {
        column_id,
        basis_points,
    };
    let structure = store::read_column_structure(&mut db, board).unwrap();
    let accepted = structure
        .columns
        .iter()
        .find(|column| column.id == tracker)
        .unwrap();
    assert_eq!(
        accepted.progress_tracking.as_ref().unwrap().sources,
        [
            weight(status_a, 3334),
            weight(status_b, 3333),
            weight(status_c, 3333)
        ]
    );
    definition.board_revision = structure.board_revision;
    definition.column_revision = accepted.revision;
    for sources in [
        vec![weight(status_a, 9999)],
        vec![weight(status_a, 5000), weight(status_a, 5000)],
        vec![weight(tracker, 10000)],
        vec![weight(status_b, 10001)],
    ] {
        definition.progress_tracking = Some(ProgressTrackingSettings { sources });
        let mut rejected = db.transaction().unwrap();
        assert!(matches!(
            store::create_column(&mut rejected, board, &definition),
            Err(ColumnError::Invalid)
        ));
        rejected.rollback().unwrap();
    }
    definition.progress_tracking = Some(ProgressTrackingSettings {
        sources: vec![weight(status_a, 6250), weight(status_b, 3750)],
    });
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    for status in [status_a, status_b] {
        store::save_cell(
            &mut tx,
            board,
            status,
            item,
            1,
            CellValue::Status(Some("done".into())),
        )
        .unwrap();
    }
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            tracker,
            item,
            1,
            CellValue::ProgressTracking(10000)
        ),
        Err(ColumnError::Invalid)
    ));
    tx.commit().unwrap();
    assert_eq!(
        store::current_cell(&mut db, board, tracker, item)
            .unwrap()
            .value,
        CellValue::ProgressTracking(10000)
    );
    let before = store::read_column_structure(&mut db, board).unwrap();
    let review = before
        .columns
        .iter()
        .find(|column| column.id == status_b)
        .unwrap();
    let mut completion = CreateColumn {
        id: status_b,
        board_revision: before.board_revision,
        column_revision: review.revision,
        title: review.title.clone(),
        kind: ColumnKind::Status,
        position: review.position,
        width: review.width,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: Some(vec!["done".into(), "done".into()]),
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::create_column(&mut tx, board, &completion),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    completion.done_status_labels = Some(Vec::new());
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &completion).unwrap();
    tx.commit().unwrap();
    let window = store::read_column_window(&mut db, board, &[item.as_uuid()]).unwrap();
    let saved = window
        .columns
        .iter()
        .find(|column| column.id == status_b)
        .unwrap();
    assert_eq!(window.board_revision, before.board_revision + 1);
    assert_eq!(saved.revision, completion.column_revision + 1);
    assert!(saved.status_completion.iter().all(|label| !label.is_done));
    let progress = window
        .cells
        .into_iter()
        .filter(|cell| cell.column_id == tracker)
        .collect::<Vec<_>>();
    assert_eq!(progress.len(), 1);
    assert_eq!(progress[0].value, CellValue::ProgressTracking(6250));
    assert_eq!(
        store::current_cell(&mut db, board, tracker, untouched)
            .unwrap()
            .value,
        CellValue::ProgressTracking(0)
    );
    completion.done_status_labels = Some(vec!["working".into()]);
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::create_column(&mut tx, board, &completion),
        Err(ColumnError::Conflict)
    ));
    completion.board_revision = window.board_revision;
    completion.column_revision = saved.revision;
    store::create_column(&mut tx, board, &completion).unwrap();
    tx.commit().unwrap();
    let saved = store::read_column_structure(&mut db, board).unwrap();
    let saved = saved
        .columns
        .iter()
        .find(|column| column.id == status_b)
        .unwrap();
    assert_eq!(
        saved
            .status_completion
            .iter()
            .filter(|label| label.is_done)
            .map(|label| label.key.as_str())
            .collect::<Vec<_>>(),
        ["working"]
    );
    // The application lists the default (empty) label among "Labels that count
    // as done", so an unset cell can complete its weighted source.
    let current = store::read_column_structure(&mut db, board).unwrap();
    completion.board_revision = current.board_revision;
    completion.column_revision = current
        .columns
        .iter()
        .find(|column| column.id == status_b)
        .unwrap()
        .revision;
    completion.done_status_labels = Some(vec!["empty".into()]);
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &completion).unwrap();
    tx.commit().unwrap();
    let saved = store::read_column_structure(&mut db, board).unwrap();
    let saved = saved
        .columns
        .iter()
        .find(|column| column.id == status_b)
        .unwrap();
    assert_eq!(
        saved
            .status_completion
            .iter()
            .filter(|label| label.is_done)
            .map(|label| label.key.as_str())
            .collect::<Vec<_>>(),
        ["empty"]
    );
    // The untouched item has no status_b cell, so the empty label completes
    // only this column's 3750 basis points.
    assert_eq!(
        store::current_cell(&mut db, board, tracker, untouched)
            .unwrap()
            .value,
        CellValue::ProgressTracking(3750)
    );
    db.execute("UPDATE board_columns SET state=1 WHERE id=$1", &[&status_a])
        .unwrap();
    let window = store::read_column_window(&mut db, board, &[item.as_uuid()]).unwrap();
    assert_eq!(
        window
            .cells
            .into_iter()
            .find(|cell| cell.column_id == tracker)
            .unwrap()
            .value,
        CellValue::ProgressTracking(0)
    );
    assert_eq!(
        window
            .columns
            .iter()
            .find(|column| column.id == tracker)
            .unwrap()
            .progress_tracking,
        definition.progress_tracking
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM item_cells WHERE column_id=$1",
            &[&tracker]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn auto_number_settings_rank_active_siblings_before_paging() {
    use store::{AutoNumberSettings, CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("auto_number_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(2_381)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(2_382)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(2_383)).unwrap();
    let draft = ItemId::new(Uuid::from_u128(2_384)).unwrap();
    let proof = ItemId::new(Uuid::from_u128(2_385)).unwrap();
    let print = ItemId::new(Uuid::from_u128(2_386)).unwrap();
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    seed.add_item(draft, "Draft").unwrap();
    seed.add_item(proof, "Proof").unwrap();
    seed.add_item(print, "Print").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'second','Second',1,true)",
        &[&board.as_uuid()],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET parent_item_id=$3 WHERE board_id=$1 AND id=ANY($2)",
        &[
            &board.as_uuid(),
            &vec![draft.as_uuid(), proof.as_uuid()],
            &sketch.as_uuid(),
        ],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET group_id='second' WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &print.as_uuid()],
    )
    .unwrap();
    let mut definition = CreateColumn {
        id: Uuid::from_u128(2_399),
        board_revision: 1,
        column_revision: 0,
        title: "Auto number".into(),
        kind: ColumnKind::AutoNumber,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    let column_id = definition.id;
    let ranks = |table: &store::ColumnTable| {
        table
            .cells
            .iter()
            .filter(|cell| cell.column_id == column_id)
            .map(|cell| {
                let CellValue::AutoNumber(value) = &cell.value else {
                    panic!("expected Auto number")
                };
                (cell.item_id, value.clone())
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(
        read.columns.last().unwrap().auto_number,
        Some(AutoNumberSettings::default())
    );
    assert_eq!(
        ranks(&read),
        [
            (sketch, "1"),
            (ink, "2"),
            (draft, "1"),
            (proof, "2"),
            (print, "1")
        ]
        .map(|(item, value)| (item.as_uuid(), value.to_owned()))
        .into()
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            definition.id,
            sketch,
            1,
            CellValue::AutoNumber("1".into()),
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();

    definition.board_revision = read.board_revision;
    definition.column_revision = read.columns.last().unwrap().revision;
    definition.auto_number = Some(AutoNumberSettings {
        across_board: true,
        descending: true,
        prefix: " P- ".into(),
    });
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let mut db = reconnect(&config, &schema);
    let page = store::read_column_window(
        &mut db,
        board,
        &[ink.as_uuid(), proof.as_uuid(), print.as_uuid()],
    )
    .unwrap();
    let accepted = page.columns.last().unwrap();
    assert_eq!(accepted.auto_number, definition.auto_number);
    assert_eq!(
        ranks(&page),
        [(ink, " P- 2"), (proof, " P- 1"), (print, " P- 1")]
            .map(|(item, value)| (item.as_uuid(), value.to_owned()))
            .into()
    );

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::create_column(&mut tx, board, &definition),
        Err(ColumnError::Conflict)
    ));
    tx.rollback().unwrap();
    definition.board_revision = page.board_revision;
    definition.column_revision = accepted.revision;
    definition.auto_number.as_mut().unwrap().prefix = "😀".repeat(81);
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::create_column(&mut tx, board, &definition),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    // A legacy client can rename the column without overwriting its options.
    definition.title = "Rank".into();
    definition.auto_number = None;
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();

    db.execute(
        "UPDATE board_items SET state=1 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &sketch.as_uuid()],
    )
    .unwrap();
    let reopened = store::read_columns(&mut db, board).unwrap();
    assert_eq!(
        reopened.columns.last().unwrap().auto_number,
        accepted.auto_number
    );
    assert_eq!(
        ranks(&reopened),
        [(ink, " P- 2"), (print, " P- 1")]
            .map(|(item, value)| (item.as_uuid(), value.to_owned()))
            .into()
    );
    let written: i64 = db
        .query_one(
            "SELECT count(*) FROM item_cells WHERE column_id=$1",
            &[&column_id],
        )
        .unwrap()
        .get(0);
    assert_eq!(written, 0);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn button_reads_settings_and_rejects_writes() {
    use store::{ButtonColumnSettings, CellValue, ColumnError, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("button_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(2_481)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(2_482)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(2_483)).unwrap();
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let definition = CreateColumn {
        id: Uuid::from_u128(2_499),
        board_revision: 1,
        column_revision: 0,
        title: "Button".into(),
        kind: ColumnKind::Button,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    let button = read
        .columns
        .iter()
        .find(|column| column.id == definition.id)
        .unwrap();
    assert_eq!(
        button.button,
        Some(ButtonColumnSettings::new(
            "Click me".into(),
            "#0073ea".into()
        ))
    );
    let labels: Vec<String> = read
        .cells
        .iter()
        .filter(|cell| cell.column_id == definition.id)
        .filter_map(|cell| match &cell.value {
            CellValue::Button(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, vec!["Click me".to_owned(), "Click me".to_owned()]);
    let custom = ButtonColumnSettings::new("  Run now  ".into(), "#00C875".into());
    let stored_custom = ButtonColumnSettings::new("Run now".into(), "#00C875".into());
    let update = CreateColumn {
        id: definition.id,
        board_revision: read.board_revision,
        column_revision: button.revision,
        title: "Button".into(),
        kind: ColumnKind::Button,
        position: 1,
        width: 160,
        button: Some(custom.clone()),
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &update).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(
        read.columns
            .iter()
            .find(|column| column.id == definition.id)
            .unwrap()
            .button,
        Some(stored_custom.clone())
    );
    let preserve = CreateColumn {
        id: definition.id,
        board_revision: read.board_revision,
        column_revision: read
            .columns
            .iter()
            .find(|column| column.id == definition.id)
            .unwrap()
            .revision,
        title: "Reviewed button".into(),
        kind: ColumnKind::Button,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &preserve).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(
        read.columns
            .iter()
            .find(|column| column.id == definition.id)
            .unwrap()
            .button,
        Some(stored_custom.clone())
    );
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(
        read.columns
            .iter()
            .find(|column| column.id == definition.id)
            .unwrap()
            .button,
        Some(stored_custom)
    );
    let boundary = ButtonColumnSettings::new("😀".repeat(80), "#ABCDEF".into());
    let boundary_column = read
        .columns
        .iter()
        .find(|column| column.id == definition.id)
        .unwrap();
    let boundary_update = CreateColumn {
        id: definition.id,
        board_revision: read.board_revision,
        column_revision: boundary_column.revision,
        title: "Button".into(),
        kind: ColumnKind::Button,
        position: 1,
        width: 160,
        button: Some(boundary.clone()),
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &boundary_update).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    assert_eq!(
        read.columns
            .iter()
            .find(|column| column.id == definition.id)
            .unwrap()
            .button,
        Some(boundary)
    );
    let snapshot = |db: &mut Client| {
        let table = store::read_columns(db, board).unwrap();
        let history: i64 = db
            .query_one(
                "SELECT count(*) FROM item_activity WHERE board_id=$1",
                &[&board.as_uuid()],
            )
            .unwrap()
            .get(0);
        (
            table.board_revision,
            table.columns,
            table.hidden_columns,
            table.cells,
            history,
        )
    };
    let baseline = snapshot(&mut db);
    for invalid in [
        ButtonColumnSettings::new("😀".repeat(81), "#ABCDEF".into()),
        ButtonColumnSettings::new(" \t ".into(), "#ABCDEF".into()),
        ButtonColumnSettings::new("Valid".into(), "#ABCDE".into()),
        ButtonColumnSettings::new("Valid".into(), "#ABCDEG".into()),
    ] {
        let current = store::read_columns(&mut db, board).unwrap();
        let column = current
            .columns
            .iter()
            .find(|column| column.id == definition.id)
            .unwrap();
        let invalid_update = CreateColumn {
            id: definition.id,
            board_revision: current.board_revision,
            column_revision: column.revision,
            title: "Button".into(),
            kind: ColumnKind::Button,
            position: 1,
            width: 160,
            button: Some(invalid),
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        };
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            store::create_column(&mut tx, board, &invalid_update),
            Err(ColumnError::Invalid)
        ));
        tx.rollback().unwrap();
        assert_eq!(baseline, snapshot(&mut db));
    }
    let current = store::read_columns(&mut db, board).unwrap();
    let column = current
        .columns
        .iter()
        .find(|column| column.id == definition.id)
        .unwrap();
    let stale = CreateColumn {
        id: definition.id,
        board_revision: current.board_revision - 1,
        column_revision: column.revision,
        title: "Stale".into(),
        kind: ColumnKind::Button,
        position: 1,
        width: 160,
        button: Some(ButtonColumnSettings::new("Stale".into(), "#abcdef".into())),
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::create_column(&mut tx, board, &stale),
        Err(ColumnError::Conflict)
    ));
    tx.rollback().unwrap();
    assert_eq!(baseline, snapshot(&mut db));
    let wrong_kind = CreateColumn {
        id: definition.id,
        board_revision: read.board_revision,
        column_revision: read
            .columns
            .iter()
            .find(|column| column.id == definition.id)
            .unwrap()
            .revision,
        title: "Wrong kind".into(),
        kind: ColumnKind::Text,
        position: 1,
        width: 160,
        button: Some(ButtonColumnSettings::default()),
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::create_column(&mut tx, board, &wrong_kind),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_cell(
            &mut tx,
            board,
            definition.id,
            sketch,
            1,
            CellValue::Button("Click me".into()),
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn tags_keep_freeform_values_clear_noops_validation_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, TagsValue};
    let config = test_config();
    let schema = format!("tags_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)")).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(2_881)).unwrap();
    let item = ItemId::new(Uuid::from_u128(2_882)).unwrap();
    let actor = Uuid::from_u128(2_885);
    let tags = Uuid::from_u128(2_899);
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    history::set_status(
        &mut tx,
        board,
        status,
        item,
        1,
        Some("done".into()),
        actor,
        "Review",
    )
    .unwrap();
    tx.commit().unwrap();
    let old_history = db
        .query_one("SELECT count(*) FROM item_activity", &[])
        .unwrap()
        .get::<_, i64>(0);
    // Replacing the checks on an occupied database must retain prior cells/history.
    db.batch_execute(include_str!("../migrations/0049_tags_cells.sql"))
        .unwrap();
    store::migrate(&mut db).unwrap();
    assert_eq!(
        db.query_one(
            "SELECT value FROM item_cells WHERE column_id=$1",
            &[&status]
        )
        .unwrap()
        .get::<_, String>(0),
        "done"
    );
    assert_eq!(
        db.query_one("SELECT count(*) FROM item_activity", &[])
            .unwrap()
            .get::<_, i64>(0),
        old_history
    );
    let mut tx = db.transaction().unwrap();
    store::create_column(
        &mut tx,
        board,
        &CreateColumn {
            id: tags,
            board_revision: 1,
            column_revision: 0,
            title: "Tags".into(),
            kind: ColumnKind::Tags,
            position: 1,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        },
    )
    .unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 value: Option<TagsValue>|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) = store::save_cell(tx, board, tags, item, 1, CellValue::Tags(value))?;
        history::record_cell_change(
            tx,
            board,
            tags,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &saved.value,
            actor,
            "Review",
        )?;
        Ok(saved)
    };
    let initial = Some(TagsValue::new(vec!["Alpha".into(), "beta".into()]));
    let mut tx = db.transaction().unwrap();
    let saved = write(&mut tx, initial.clone()).unwrap();
    assert_eq!(saved.value, CellValue::Tags(initial.clone()));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(write(&mut tx, initial).unwrap().revision, saved.revision);
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let replaced = write(&mut tx, Some(TagsValue::new(vec!["Beta".into()]))).unwrap();
    assert_eq!(replaced.revision, saved.revision + 1);
    assert_eq!(
        store::list_tags(&mut tx, &[board.as_uuid()], "ET").unwrap(),
        ["Beta"]
    );
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let cleared = write(&mut tx, None).unwrap();
    assert_eq!(cleared.value, CellValue::Tags(None));
    assert_eq!(cleared.revision, replaced.revision + 1);
    assert_eq!(
        write(&mut tx, Some(TagsValue::new(vec![])))
            .unwrap()
            .revision,
        cleared.revision
    );
    tx.commit().unwrap();
    let history = db
        .query_one(
            "SELECT count(*) FROM item_activity WHERE column_id=$1",
            &[&tags],
        )
        .unwrap()
        .get::<_, i64>(0);
    assert_eq!(history, 4);
    let captures: Vec<(String, String)> = db.query(
        "SELECT before_value,after_value FROM item_activity WHERE column_id=$1 ORDER BY revision,id",
        &[&tags],
    ).unwrap().into_iter().map(|row| (row.get(0), row.get(1))).collect();
    assert!(captures.contains(&(String::new(), r#"["Alpha","beta"]"#.into())));
    assert!(captures.contains(&(r#"["Alpha","beta"]"#.into(), r#"["Beta"]"#.into())));
    assert!(captures.contains(&(r#"["Beta"]"#.into(), "[]".into())));
    for value in [
        vec!["alpha".into(), "ALPHA".into()],
        vec!["σ".into(), "ς".into()],
        vec!["".into()],
        vec![" ".into()],
        vec![" leading".into()],
        vec!["trailing\u{00a0}".into()],
        vec!["#tag".into()],
        vec!["a\nb".into()],
        vec!["a\u{007f}b".into()],
        vec!["x".repeat(101)],
        vec!["😀".repeat(51)],
        (0..251).map(|i| format!("tag{i}")).collect(),
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            write(&mut tx, Some(TagsValue::new(value))),
            Err(ColumnError::TagsFormat)
        ));
        tx.rollback().unwrap();
    }
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM item_activity WHERE column_id=$1",
            &[&tags]
        )
        .unwrap()
        .get::<_, i64>(0),
        history
    );
    let mut tx = db.transaction().unwrap();
    write(&mut tx, Some(TagsValue::new(vec!["a,b".into()]))).unwrap();
    let split = write(&mut tx, Some(TagsValue::new(vec!["a".into(), "b".into()]))).unwrap();
    let collision = tx
        .query_one(
            "SELECT before_value,after_value FROM item_activity WHERE column_id=$1 AND revision=$2",
            &[&tags, &split.revision],
        )
        .unwrap();
    assert_eq!(collision.get::<_, String>(0), r#"["a,b"]"#);
    assert_eq!(collision.get::<_, String>(1), r#"["a","b"]"#);
    assert_eq!(
        write(&mut tx, Some(TagsValue::new(vec!["a".into(), "b".into()])))
            .unwrap()
            .revision,
        split.revision
    );
    assert_eq!(
        tx.query_one(
            "SELECT count(*) FROM item_activity WHERE column_id=$1 AND revision=$2",
            &[&tags, &split.revision]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    let escaped = write(
        &mut tx,
        Some(TagsValue::new(vec!["a\"b\\c".into(), "<>&+'`é😀".into()])),
    )
    .unwrap();
    assert_eq!(
        tx.query_one(
            "SELECT after_value FROM item_activity WHERE column_id=$1 AND revision=$2",
            &[&tags, &escaped.revision]
        )
        .unwrap()
        .get::<_, String>(0),
        r#"["a\u0022b\\c","\u003C\u003E\u0026\u002B\u0027\u0060\u00E9\uD83D\uDE00"]"#
    );
    let mut long: Vec<String> = (0..15)
        .map(|i| format!("{i:03}{}", "x".repeat(97)))
        .collect();
    write(&mut tx, Some(TagsValue::new(long.clone()))).unwrap();
    long[14].replace_range(99.., "y");
    let changed_tail = write(&mut tx, Some(TagsValue::new(long))).unwrap();
    let clipped = tx
        .query_one(
            "SELECT before_value,after_value FROM item_activity WHERE column_id=$1 AND revision=$2",
            &[&tags, &changed_tail.revision],
        )
        .unwrap();
    let before: String = clipped.get(0);
    let after: String = clipped.get(1);
    assert_eq!(before.len(), 1_000);
    assert_eq!(
        before, after,
        "distinct complete arrays still capture a changed clipped tail"
    );
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    let boundary: Vec<String> = (0..250)
        .map(|i| format!("{i:03}{}", "😀".repeat(48)))
        .collect();
    // Every tag is 99 UTF-16 units; JSON escaping is clipped only after capture comparison.
    assert!(write(&mut tx, Some(TagsValue::new(boundary))).is_ok());
    tx.rollback().unwrap();
    db.batch_execute("ALTER TABLE item_activity ADD CHECK(after_value <> '[\"rollback\"]')")
        .unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(write(&mut tx, Some(TagsValue::new(vec!["rollback".into()]))).is_err());
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        store::current_cell(&mut tx, board, tags, item)
            .unwrap()
            .value,
        CellValue::Tags(None)
    );
    assert!(store::list_tags(&mut tx, &[board.as_uuid()], &"😀".repeat(51)).is_err());
    tx.rollback().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn dropdown_keeps_selected_options_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, DropdownValue};
    let config = test_config();
    let schema = format!("dropdown_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(2_681)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(2_682)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(2_683)).unwrap();
    let actor = Uuid::from_u128(2_685);
    let dropdown = Uuid::from_u128(2_699);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)",
        &[&board.as_uuid(), &status, &sketch.as_uuid()],
    )
    .unwrap();
    let definition = CreateColumn {
        id: dropdown,
        board_revision: 1,
        column_revision: 0,
        title: "Dropdown".into(),
        kind: ColumnKind::Dropdown,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    db.execute(
        "INSERT INTO dropdown_options(column_id,id,name,color,position) VALUES
         ($1,'alpha','Alpha','#0073ea',0),($1,'beta','Beta','#00c875',1)",
        &[&dropdown],
    )
    .unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value: Option<DropdownValue>|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) =
            store::save_cell(tx, board, dropdown, item, 1, CellValue::Dropdown(value))?;
        let durable = store::current_cell(tx, board, dropdown, item)?;
        history::record_cell_change(
            tx,
            board,
            dropdown,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    let saved = write(
        &mut tx,
        sketch,
        Some(DropdownValue::new(vec!["alpha".into(), "beta".into()])),
    )
    .unwrap();
    assert_eq!(saved.revision, 2);
    assert!(matches!(saved.value, CellValue::Dropdown(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let one = write(
        &mut tx,
        sketch,
        Some(DropdownValue::new(vec!["alpha".into()])),
    )
    .unwrap();
    assert!(matches!(one.value, CellValue::Dropdown(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let cleared = write(&mut tx, sketch, None).unwrap();
    assert!(matches!(cleared.value, CellValue::Dropdown(None)));
    tx.commit().unwrap();
    for value in [
        vec!["missing".to_owned()],
        vec!["alpha".to_owned(), "alpha".to_owned()],
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            write(&mut tx, ink, Some(DropdownValue::new(value))),
            Err(ColumnError::DropdownOptions)
        ));
        tx.rollback().unwrap();
    }
    let history: i64 = db
        .query_one(
            "SELECT count(*) FROM item_activity WHERE column_id=$1",
            &[&dropdown],
        )
        .unwrap()
        .get(0);
    assert_eq!(history, 5);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn dropdown_options_save_rewrites_archives_and_keeps_cells() {
    use store::{ColumnError, ColumnKind, CreateColumn, DropdownOption, DropdownValue};
    let config = test_config();
    let schema = format!("dropdown_options_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(2_781)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(2_782)).unwrap();
    let dropdown = Uuid::from_u128(2_799);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let mut tx = db.transaction().unwrap();
    store::create_column(
        &mut tx,
        board,
        &CreateColumn {
            id: dropdown,
            board_revision: 1,
            column_revision: 0,
            title: "Dropdown".into(),
            kind: ColumnKind::Dropdown,
            position: 1,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        },
    )
    .unwrap();
    tx.commit().unwrap();
    db.execute(
        "INSERT INTO dropdown_options(column_id,id,name,color,position) VALUES
         ($1,'alpha','Alpha','#0073ea',0),($1,'beta','Beta','#00c875',1)",
        &[&dropdown],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    store::save_cell(
        &mut tx,
        board,
        dropdown,
        sketch,
        1,
        store::CellValue::Dropdown(Some(DropdownValue::new(vec![
            "alpha".into(),
            "beta".into(),
        ]))),
    )
    .unwrap();
    tx.commit().unwrap();
    let options = vec![
        DropdownOption {
            id: "alpha".into(),
            name: "Alpha!".into(),
            color: "#123456".into(),
            position: 0,
            archived: false,
        },
        DropdownOption {
            id: "gamma".into(),
            name: "Gamma".into(),
            color: "#00c875".into(),
            position: 1,
            archived: false,
        },
    ];
    let mut tx = db.transaction().unwrap();
    store::save_dropdown_options(&mut tx, board, dropdown, 2, 1, &options).unwrap();
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    let column = read
        .columns
        .iter()
        .find(|column| column.id == dropdown)
        .unwrap();
    assert_eq!(column.revision, 2);
    assert_eq!(read.board_revision, 3);
    let names = column
        .labels
        .iter()
        .map(|label| (label.id.as_str(), label.name.as_str(), label.archived))
        .collect::<Vec<_>>();
    assert_eq!(names[0], ("alpha", "Alpha!", false));
    assert_eq!(names[1], ("gamma", "Gamma", false));
    assert_eq!(names[2].0, "beta");
    assert!(names[2].2);
    assert!(read.cells.iter().any(|cell| {
        cell.column_id == dropdown
            && matches!(
                &cell.value,
                store::CellValue::Dropdown(Some(value))
                    if value.label_ids() == ["alpha", "beta"]
            )
    }));
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_dropdown_options(&mut tx, board, dropdown, 2, 2, &options),
        Err(ColumnError::Conflict)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::save_dropdown_options(
            &mut tx,
            board,
            dropdown,
            3,
            2,
            &[DropdownOption {
                id: "alpha".into(),
                name: "Alpha".into(),
                color: "blue".into(),
                position: 0,
                archived: false,
            }],
        ),
        Err(ColumnError::Invalid)
    ));
    tx.rollback().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn people_keeps_assigned_members_and_atomic_history() {
    use boardcraft_board::history;
    use store::{CellValue, ColumnError, ColumnKind, CreateColumn, PeopleValue};
    let config = test_config();
    let schema = format!("people_cells_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}; CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::from_u128(2_581)).unwrap();
    let sketch = ItemId::new(Uuid::from_u128(2_582)).unwrap();
    let ink = ItemId::new(Uuid::from_u128(2_583)).unwrap();
    let actor = Uuid::from_u128(2_585);
    let other = Uuid::from_u128(2_586);
    let people = Uuid::from_u128(2_599);
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)",
        &[&board.as_uuid(), &status, &sketch.as_uuid()],
    )
    .unwrap();
    let definition = CreateColumn {
        id: people,
        board_revision: 1,
        column_revision: 0,
        title: "People".into(),
        kind: ColumnKind::People,
        position: 1,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        formula: None,
        mirror: None,
        extraction: None,
        done_status_labels: None,
        labels: None,
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(&mut tx, board, &definition).unwrap();
    tx.commit().unwrap();
    let write = |tx: &mut postgres::Transaction<'_>,
                 item,
                 value: Option<PeopleValue>|
     -> Result<store::TypedCell, ColumnError> {
        let (saved, previous) =
            store::save_cell(tx, board, people, item, 1, CellValue::People(value))?;
        let durable = store::current_cell(tx, board, people, item)?;
        history::record_cell_change(
            tx,
            board,
            people,
            item,
            saved.revision,
            saved.was_created(),
            &previous,
            &durable.value,
            actor,
            "Review",
        )?;
        Ok(durable)
    };
    let mut tx = db.transaction().unwrap();
    let saved = write(
        &mut tx,
        sketch,
        Some(PeopleValue::new(vec![actor.to_string(), other.to_string()])),
    )
    .unwrap();
    assert_eq!(saved.revision, 2);
    assert!(matches!(saved.value, CellValue::People(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let one = write(
        &mut tx,
        sketch,
        Some(PeopleValue::new(vec![actor.to_string()])),
    )
    .unwrap();
    assert!(matches!(one.value, CellValue::People(Some(_))));
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    let cleared = write(&mut tx, sketch, None).unwrap();
    assert!(matches!(cleared.value, CellValue::People(None)));
    tx.commit().unwrap();
    for value in [
        vec!["not-a-uuid".to_owned()],
        vec![actor.to_string(), actor.to_string()],
    ] {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            write(&mut tx, ink, Some(PeopleValue::new(value))),
            Err(ColumnError::PeopleVoters)
        ));
        tx.rollback().unwrap();
    }
    let history: i64 = db
        .query_one(
            "SELECT count(*) FROM item_activity WHERE column_id=$1",
            &[&people],
        )
        .unwrap()
        .get(0);
    assert_eq!(history, 5);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn board_activity_reads_every_item_newest_first_and_pages() {
    let config = test_config();
    let schema = format!("board_activity_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let sketch = ItemId::new(Uuid::new_v4()).unwrap();
    let ink = ItemId::new(Uuid::new_v4()).unwrap();
    let mut seed = Board::new(board);
    seed.add_item(sketch, "Sketch").unwrap();
    seed.add_item(ink, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let actor = Uuid::new_v4();
    db.batch_execute(&format!(
        "INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,occurred_at,field,before_value,after_value) VALUES
         ('{board}', '{sketch}', 1, '{actor}', 'Review', '2026-12-04T01:00:00Z', 'name', 'Old', 'Sketch'),
         ('{board}', '{ink}', 2, '{actor}', 'Review', '2026-12-04T02:00:00Z', 'name', 'Old', 'Ink'),
         ('{board}', '{sketch}', 3, '{actor}', 'Review', '2026-12-04T03:00:00Z', 'Status', 'Working', 'Done')",
        board = board.as_uuid(),
        sketch = sketch.as_uuid(),
        ink = ink.as_uuid(),
        actor = actor,
    ))
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let newest = history::board_entries(&mut tx, board, 0, 2).unwrap();
    assert_eq!(newest.len(), 2);
    assert_eq!(newest[0].item_id, sketch.as_uuid());
    assert_eq!(newest[0].field, "Status");
    assert_eq!(newest[1].item_id, ink.as_uuid());
    let older = history::board_entries(&mut tx, board, 2, 2).unwrap();
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].item_id, sketch.as_uuid());
    assert_eq!(older[0].field, "name");
    assert_eq!(history::entries(&mut tx, board, sketch).unwrap().len(), 2);
    tx.rollback().unwrap();
}

#[test]
fn imported_links_respect_local_overrides_and_recovery_preserves_source_ids() {
    use boardcraft_board::store::monday;
    let config = test_config();
    let schema = format!("imported_links_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = Uuid::new_v4();
    let item = Uuid::new_v4();
    let mut first = Board::new(BoardId::new(board).unwrap());
    first
        .add_item(ItemId::new(item).unwrap(), "Imported event")
        .unwrap();
    store::create_board(&mut db, &first).unwrap();
    let target = BoardId::new(Uuid::new_v4()).unwrap();
    let target_item = ItemId::new(Uuid::new_v4()).unwrap();
    let mut second = Board::new(target);
    second.add_item(target_item, "Local venue").unwrap();
    store::create_board(&mut db, &second).unwrap();
    let mut tx = db.transaction().unwrap();
    let col = Uuid::new_v4();
    tx.execute("UPDATE board_items SET source_id='1' WHERE id=$1", &[&item])
        .unwrap();
    tx.execute(
        "UPDATE board_items SET source_id='7' WHERE id=$1",
        &[&target_item.as_uuid()],
    )
    .unwrap();
    tx.execute("INSERT INTO board_item_imports(id,board_id,owner_id,file_name,content,state,format,source_board_id,receipt)
        VALUES($1,$2,$3,'account.zip',''::bytea,5,1,'234','{}')",
        &[&Uuid::new_v4(), &target.as_uuid(), &Uuid::new_v4()]).unwrap();
    tx.execute("INSERT INTO board_columns(id,board_id,title,kind,position,revision) VALUES($1,$2,'Venue','text',99,1)",
        &[&col, &board]).unwrap();
    tx.execute(
        "INSERT INTO imported_relationship_columns(column_id,board_id,target_source_board_ids)
        VALUES($1,$2,ARRAY['234'])",
        &[&col, &board],
    )
    .unwrap();
    for source in ["7", "8"] {
        tx.execute("INSERT INTO imported_relationship_edges(id,column_id,source_board_id,source_item_id,target_source_item_id)
            VALUES($1,$2,$3,$4,$5)", &[&Uuid::new_v4(), &col, &board, &item, &source]).unwrap();
    }
    assert!(monday::resolve_connections(&mut tx, board, board, None).is_err());
    assert_eq!(
        monday::resolve_connections(&mut tx, board, target.as_uuid(), Some((col, 1, false)))
            .unwrap(),
        (1, 1, 0, 0)
    );
    assert!(
        monday::resolve_connections(&mut tx, board, target.as_uuid(), Some((col, 1, true)))
            .is_err()
    );
    tx.execute("DELETE FROM item_connections WHERE column_id=$1", &[&col])
        .unwrap();
    tx.execute(
        "INSERT INTO item_connection_overrides(board_id,column_id,item_id) VALUES($1,$2,$3)",
        &[&board, &col, &item],
    )
    .unwrap();
    assert_eq!(
        monday::resolve_connections(&mut tx, board, target.as_uuid(), Some((col, 2, false)))
            .unwrap(),
        (1, 1, 0, 1)
    );
    assert_eq!(
        monday::resolve_connections(&mut tx, board, target.as_uuid(), Some((col, 2, true)))
            .unwrap(),
        (1, 1, 1, 0)
    );
    assert_eq!(
        tx.query_one(
            "SELECT target_item_id FROM item_connections WHERE column_id=$1",
            &[&col]
        )
        .unwrap()
        .get::<_, Uuid>(0),
        target_item.as_uuid()
    );
    tx.commit().unwrap();
    db.execute(
        "UPDATE board_items SET state=1 WHERE board_id=$1 AND id=$2",
        &[&board, &item],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let recovered =
        store::search_recovery_items(&mut tx, BoardId::new(board).unwrap(), false, 0, "1").unwrap();
    assert_eq!(recovered.total, 1);
    assert_eq!(recovered.items[0].id, item);
    assert_eq!(recovered.items[0].source_id.as_deref(), Some("1"));
    tx.commit().unwrap();
    db.batch_execute(&format!(
        "SET search_path TO public; DROP SCHEMA {schema} CASCADE"
    ))
    .unwrap();
}

#[test]
fn status_column_creation_saves_labels_and_archived_labels_stay_readable() {
    use boardcraft_board::store::{CellValue, ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("status_create_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let item = ItemId::new(Uuid::new_v4()).unwrap();
    let mut seed = Board::new(board);
    seed.add_item(item, "Review").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let column = Uuid::new_v4();
    let baseline = store::read_column_structure(&mut db, board).unwrap();
    let labels = |working_state: i16| {
        vec![
            store::ColumnLabelInput {
                id: "working".into(),
                name: "Working on it".into(),
                color: "#579bfc".into(),
                position: 0,
                state: working_state,
                is_done: Some(false),
            },
            store::ColumnLabelInput {
                id: "done".into(),
                name: "Done".into(),
                color: "#00c875".into(),
                position: 1,
                state: 0,
                is_done: Some(true),
            },
            store::ColumnLabelInput {
                id: "stuck".into(),
                name: "Stuck".into(),
                color: "#fdab3d".into(),
                position: 2,
                state: 0,
                is_done: Some(false),
            },
        ]
    };
    let mut tx = db.transaction().unwrap();
    store::create_column(
        &mut tx,
        board,
        &CreateColumn {
            id: column,
            board_revision: baseline.board_revision,
            column_revision: 0,
            title: "Phase".into(),
            kind: ColumnKind::Status,
            position: baseline.columns.len() as i64,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: Some(labels(0)),
        },
    )
    .unwrap();
    store::save_cell(
        &mut tx,
        board,
        column,
        item,
        1,
        CellValue::Status(Some("working".into())),
    )
    .unwrap();
    tx.commit().unwrap();

    let read = store::read_columns(&mut db, board).unwrap();
    let created = read
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    let keys: Vec<_> = created
        .status_completion
        .iter()
        .map(|label| label.key.as_str())
        .collect();
    assert_eq!(keys, ["working", "done", "stuck", "empty"]);
    assert!(
        created
            .status_completion
            .iter()
            .find(|label| label.key == "done")
            .unwrap()
            .is_done
    );

    // Archiving keeps the label and the cell value readable.
    let mut tx = db.transaction().unwrap();
    store::create_column(
        &mut tx,
        board,
        &CreateColumn {
            id: column,
            board_revision: read.board_revision,
            column_revision: created.revision,
            title: "Phase".into(),
            kind: ColumnKind::Status,
            position: created.position,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: Some(labels(1)),
        },
    )
    .unwrap();
    let archived = boardcraft_board::columns::save_status_label(
        &mut tx,
        board,
        column,
        "working",
        Some("Renamed"),
        None,
    );
    assert!(matches!(
        archived,
        Err(boardcraft_board::columns::Error::Invalid)
    ));
    tx.commit().unwrap();

    let read = boardcraft_board::columns::read_status_labels(
        &mut db.transaction().unwrap(),
        board,
        column,
    );
    let read = read.unwrap();
    let working = read.iter().find(|choice| choice.key == "working").unwrap();
    assert_eq!(
        (working.label.as_str(), working.state),
        ("Working on it", 1)
    );
    let read = store::read_columns(&mut db, board).unwrap();
    let created = read
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    assert_eq!(
        created
            .status_completion
            .iter()
            .find(|label| label.key == "working")
            .unwrap()
            .state,
        1
    );
}

#[test]
fn dropdown_column_creation_saves_initial_options() {
    use boardcraft_board::store::{ColumnKind, CreateColumn};
    let config = test_config();
    let schema = format!("dropdown_create_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let mut seed = Board::new(board);
    seed.add_item(ItemId::new(Uuid::new_v4()).unwrap(), "Review")
        .unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let baseline = store::read_column_structure(&mut db, board).unwrap();
    let column = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    let result = store::create_column(
        &mut tx,
        board,
        &CreateColumn {
            id: column,
            board_revision: baseline.board_revision,
            column_revision: 0,
            title: "Options".into(),
            kind: ColumnKind::Dropdown,
            position: baseline.columns.len() as i64,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: Some(vec![
                store::ColumnLabelInput {
                    id: format!("l-{}", Uuid::new_v4()),
                    name: "Option 1".into(),
                    color: "#579BFC".into(),
                    position: 0,
                    state: 0,
                    is_done: None,
                },
                store::ColumnLabelInput {
                    id: format!("l-{}", Uuid::new_v4()),
                    name: "Option 2".into(),
                    color: "#00C875".into(),
                    position: 1,
                    state: 1,
                    is_done: None,
                },
            ]),
        },
    );
    assert!(result.is_ok(), "{result:?}");
    tx.commit().unwrap();
    let read = store::read_columns(&mut db, board).unwrap();
    let created = read
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    assert_eq!(created.labels.len(), 2);
    assert!(!created.labels[0].archived);
    assert!(created.labels[1].archived);
}

#[test]
fn account_status_default_template_is_revisioned_and_validated() {
    use store::{StatusDefaultLabel, StatusDefaultsError};

    let config = test_config();
    let schema = format!("status_defaults_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();

    let mut tx = db.transaction().unwrap();
    let initial = store::read_status_defaults(&mut tx).unwrap();
    assert_eq!(initial.revision, 1);
    assert_eq!(
        initial
            .labels
            .iter()
            .map(|label| (label.id.as_str(), label.name.as_str(), label.color.as_str()))
            .collect::<Vec<_>>(),
        [
            ("working", "Working on it", "#579bfc"),
            ("done", "Done", "#00c875"),
            ("stuck", "Stuck", "#fdab3d"),
        ]
    );
    let labels = vec![
        StatusDefaultLabel::new("todo", "To do", "#c4c4c4"),
        StatusDefaultLabel::new("done", "Finished", "#00c875"),
    ];
    let saved = store::save_status_defaults(&mut tx, initial.revision, &labels).unwrap();
    assert_eq!(saved.revision, initial.revision + 1);
    assert_eq!(saved.labels, labels);
    assert!(matches!(
        store::save_status_defaults(&mut tx, initial.revision, &labels),
        Err(StatusDefaultsError::Conflict)
    ));
    assert!(matches!(
        store::save_status_defaults(&mut tx, saved.revision, &[]),
        Err(StatusDefaultsError::Invalid)
    ));
    tx.commit().unwrap();

    let mut tx = db.transaction().unwrap();
    let reopened = store::read_status_defaults(&mut tx).unwrap();
    assert_eq!(reopened.revision, saved.revision);
    assert_eq!(reopened.labels, labels);
    tx.commit().unwrap();
}

#[test]
fn move_command_settles_automation_with_group_history_and_rolls_back() {
    use automation::{
        Action, ActionKind, ConditionMode, Definition, Outcome, SaveInput, Trigger, TriggerKind,
    };

    let schema = format!("move_command_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&test_config(), "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute(
        "CREATE TABLE accounts(id uuid PRIMARY KEY, username text NOT NULL,
         email text NOT NULL, role text NOT NULL, active boolean NOT NULL)",
    )
    .unwrap();
    let board = BoardId::new(Uuid::from_u128(401)).unwrap();
    let item = ItemId::new(Uuid::from_u128(402)).unwrap();
    let actor = Uuid::from_u128(403);
    let mut seed = Board::new(board);
    seed.add_item(item, "Ink").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    db.execute(
        "INSERT INTO accounts(id,username,email,role,active)
         VALUES($1,'Owner','owner@example.test','owner',true)",
        &[&actor],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active)
         VALUES($1,'target','Target group',1,true),($1,'next','Next group',2,true)",
        &[&board.as_uuid()],
    )
    .unwrap();
    let catalog = automation::catalog(&mut db, board.as_uuid()).unwrap();
    let status = catalog
        .columns
        .iter()
        .find(|column| column.kind == "status")
        .unwrap()
        .clone();
    let status_id = Uuid::parse_str(&status.id).unwrap();
    automation::save(
        &mut db,
        board.as_uuid(),
        &SaveInput {
            id: format!("custom-{}", Uuid::from_u128(404).simple()),
            expected_revision: 0,
            name: "Finish moved work".into(),
            enabled: true,
            definition: Definition {
                trigger: Trigger {
                    kind: TriggerKind::ColumnChanged,
                    column_id: Some("Group".into()),
                    value: Some("target".into()),
                    previous_value: None,
                },
                conditions: Vec::new(),
                actions: vec![Action {
                    kind: ActionKind::ChangeStatus,
                    column_id: Some(status.id.clone()),
                    value: Some("done".into()),
                    person_ids: Vec::new(),
                    days: 0,
                    recipient: None,
                    title: None,
                    message: None,
                    date_basis: None,
                }],
                conditions_mode: ConditionMode::All,
                action_groups: Vec::new(),
            },
        },
        actor,
    )
    .unwrap();
    let status_value = |tx: &mut postgres::Transaction<'_>| -> Option<String> {
        tx.query_opt(
            "SELECT value FROM item_cells
             WHERE board_id=$1 AND item_id=$2 AND column_id=$3",
            &[&board.as_uuid(), &item.as_uuid(), &status_id],
        )
        .unwrap()
        .and_then(|row| row.get(0))
    };

    let mut tx = db.transaction().unwrap();
    let noop = history::move_item(&mut tx, board, item, "main", 1, actor, "Owner").unwrap();
    assert!(!noop.changed);
    assert_eq!(noop.item.item.revision, 1);
    assert_eq!(noop.previous_group, "main");
    assert!(status_value(&mut tx).is_none());
    assert!(history::entries(&mut tx, board, item).unwrap().is_empty());

    let moved = history::move_item(&mut tx, board, item, "target", 1, actor, "Owner").unwrap();
    assert!(moved.changed);
    assert_eq!(moved.previous_group, "main");
    assert_eq!(moved.item.group_id, "target");
    assert_eq!(moved.item.item.revision, 2);
    assert_eq!(status_value(&mut tx).as_deref(), Some("done"));
    let entries = history::entries(&mut tx, board, item).unwrap();
    let group_rows: Vec<_> = entries
        .iter()
        .filter(|entry| entry.field == "GroupId")
        .collect();
    assert_eq!(group_rows.len(), 1);
    assert_eq!(
        (
            group_rows[0].before.as_str(),
            group_rows[0].after.as_str(),
            group_rows[0].revision
        ),
        ("main", "target", 2)
    );
    let status_rows: Vec<_> = entries
        .iter()
        .filter(|entry| entry.field == "Status")
        .collect();
    assert_eq!(status_rows.len(), 1);
    assert_eq!(
        (status_rows[0].after.as_str(), status_rows[0].revision),
        ("Done", 2)
    );

    let stale = history::move_item(&mut tx, board, item, "next", 1, actor, "Owner");
    assert!(matches!(
        stale,
        Err(history::MoveError::Store(store::MoveError::Conflict))
    ));
    tx.commit().unwrap();

    let runs = automation::history(&mut db, board.as_uuid(), None, 0).unwrap();
    assert_eq!(runs.runs.len(), 1);
    assert_eq!(runs.runs[0].outcome, Outcome::Succeeded);
    assert_eq!(runs.runs[0].item_id, item.as_uuid().to_string());

    // A rejected history insert rolls back the move and its automation.
    db.batch_execute(
        "ALTER TABLE item_activity ADD CONSTRAINT reject_group_history
         CHECK (after_value <> 'next') NOT VALID",
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let rejected = history::move_item(&mut tx, board, item, "next", 2, actor, "Owner");
    assert!(matches!(rejected, Err(history::MoveError::Database(_))));
    tx.rollback().unwrap();
    let row = db
        .query_one(
            "SELECT group_id,revision FROM board_items WHERE board_id=$1 AND id=$2",
            &[&board.as_uuid(), &item.as_uuid()],
        )
        .unwrap();
    assert_eq!(
        (row.get::<_, String>(0), row.get::<_, i64>(1)),
        ("target".into(), 2)
    );
    assert_eq!(
        db.query_one("SELECT count(*) FROM item_activity", &[])
            .unwrap()
            .get::<_, i64>(0),
        2
    );
    assert_eq!(
        automation::history(&mut db, board.as_uuid(), None, 0)
            .unwrap()
            .runs
            .len(),
        1
    );
    db.batch_execute("ALTER TABLE item_activity DROP CONSTRAINT reject_group_history")
        .unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

/// A same-board parent move relocates its direct children in the same accepted
/// command, keeping their parent link, lifecycle and cells, and a retry cannot
/// bump them twice.
#[test]
fn parent_move_carries_direct_children_and_retries_without_double_bumping() {
    let schema = format!("parent_move_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&test_config(), "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let [parent, child] = std::array::from_fn(|_| Uuid::new_v4());
    let mut seed = Board::new(board);
    seed.add_item(ItemId::new(parent).unwrap(), "Parent")
        .unwrap();
    seed.add_item(ItemId::new(child).unwrap(), "Child").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let board_id = board.as_uuid();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'target','Next group',1,true)",
        &[&board_id],
    )
    .unwrap();
    let column = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position,state) VALUES($1,$2,'Notes','text',1,0)",
        &[&board_id, &column],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET parent_item_id=$2,state=1 WHERE board_id=$1 AND id=$3",
        &[&board_id, &parent, &child],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision)
         VALUES($1,$2,$3,'text','Accepted child content',1)",
        &[&board_id, &column, &child],
    )
    .unwrap();

    let mut tx = db.transaction().unwrap();
    let (saved, previous, children) = store::move_group_item_with_previous(
        &mut tx,
        board,
        ItemId::new(parent).unwrap(),
        "target",
        1,
    )
    .map_err(|_| ())
    .unwrap();
    assert_eq!(saved.group_id, "target");
    assert_eq!(saved.item.revision, 2);
    assert_eq!(previous, "main");
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].id, child);
    assert_eq!(children[0].previous_group, "main");
    tx.commit().unwrap();

    let row = db
        .query_one(
            "SELECT group_id,parent_item_id,state,revision,group_revision
             FROM board_items WHERE board_id=$1 AND id=$2",
            &[&board_id, &child],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "target");
    assert_eq!(row.get::<_, Uuid>(1), parent);
    assert_eq!(row.get::<_, i32>(2), 1);
    assert_eq!(row.get::<_, i64>(3), 2);
    assert_eq!(row.get::<_, i64>(4), 2);
    assert_eq!(
        db.query_one(
            "SELECT text_value FROM item_cells WHERE board_id=$1 AND item_id=$2 AND column_id=$3",
            &[&board_id, &child, &column],
        )
        .unwrap()
        .get::<_, String>(0),
        "Accepted child content"
    );
    assert_eq!(
        db.query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field='groupId'",
            &[&child],
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );

    let mut tx = db.transaction().unwrap();
    let (unchanged, _, children) = store::move_group_item_with_previous(
        &mut tx,
        board,
        ItemId::new(parent).unwrap(),
        "target",
        saved.item.revision,
    )
    .map_err(|_| ())
    .unwrap();
    assert_eq!(unchanged.item.revision, saved.item.revision);
    assert!(children.is_empty());
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
            &[&board_id, &child],
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::move_group_item_with_previous(
            &mut tx,
            board,
            ItemId::new(parent).unwrap(),
            "target",
            1,
        ),
        Err(store::MoveError::Conflict)
    ));
    tx.rollback().unwrap();
}

/// The selection move carries direct children of each changed root in the same
/// receipt, so an idempotent retry returns the same affected IDs without a
/// second child revision or history row.
#[test]
fn parent_selection_move_carries_direct_children_and_keeps_receipt_identity() {
    let schema = format!("parent_selection_move_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&test_config(), "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let [parent, child] = std::array::from_fn(|_| Uuid::new_v4());
    let mut seed = Board::new(board);
    seed.add_item(ItemId::new(parent).unwrap(), "Parent")
        .unwrap();
    seed.add_item(ItemId::new(child).unwrap(), "Child").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let board_id = board.as_uuid();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'target','Next group',1,true)",
        &[&board_id],
    )
    .unwrap();
    let column = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position,state) VALUES($1,$2,'Notes','text',1,0)",
        &[&board_id, &column],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET parent_item_id=$2,state=1 WHERE board_id=$1 AND id=$3",
        &[&board_id, &parent, &child],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision)
         VALUES($1,$2,$3,'text','Accepted child content',1)",
        &[&board_id, &column, &child],
    )
    .unwrap();

    let operation = Uuid::new_v4();
    let actor = Uuid::new_v4();
    let items = [(parent, 1i64)];
    let command = store::SelectionMove {
        operation,
        group: "target",
        board_revision: 1,
        items: &items,
    };
    let mut tx = db.transaction().unwrap();
    let affected = store::move_selected_items(&mut tx, actor, "Actor", board, &command).unwrap();
    tx.commit().unwrap();
    assert_eq!(affected, vec![parent]);

    let row = db
        .query_one(
            "SELECT group_id,parent_item_id,state,revision,group_revision
             FROM board_items WHERE board_id=$1 AND id=$2",
            &[&board_id, &child],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "target");
    assert_eq!(row.get::<_, Uuid>(1), parent);
    assert_eq!(row.get::<_, i32>(2), 1);
    assert_eq!(row.get::<_, i64>(3), 2);
    assert_eq!(row.get::<_, i64>(4), 2);
    assert_eq!(
        db.query_one(
            "SELECT text_value FROM item_cells WHERE board_id=$1 AND item_id=$2 AND column_id=$3",
            &[&board_id, &child, &column],
        )
        .unwrap()
        .get::<_, String>(0),
        "Accepted child content"
    );
    let history = |db: &mut Client| {
        db.query(
            "SELECT item_id,revision,before_value,after_value FROM item_activity
             WHERE board_id=$1 AND field='GroupId' ORDER BY item_id",
            &[&board_id],
        )
        .unwrap()
        .into_iter()
        .map(|row| {
            (
                row.get::<_, Uuid>(0),
                row.get::<_, i64>(1),
                row.get::<_, String>(2),
                row.get::<_, String>(3),
            )
        })
        .collect::<Vec<_>>()
    };
    let mut actual_history = history(&mut db);
    actual_history.sort_by_key(|row| row.0);
    let mut expected_history = vec![
        (parent, 2, "main".to_owned(), "target".to_owned()),
        (child, 2, "main".to_owned(), "target".to_owned()),
    ];
    expected_history.sort_by_key(|row| row.0);
    assert_eq!(actual_history, expected_history);

    let mut tx = db.transaction().unwrap();
    let retry = store::move_selected_items(&mut tx, actor, "Actor", board, &command).unwrap();
    tx.commit().unwrap();
    assert_eq!(retry, affected);
    assert_eq!(
        db.query_one(
            "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
            &[&board_id, &child],
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    assert_eq!(history(&mut db).len(), 2);
    let receipt: Vec<Uuid> = db
        .query_one(
            "SELECT affected_ids FROM group_reorder_receipts WHERE operation_id=$1",
            &[&operation],
        )
        .unwrap()
        .get(0);
    assert_eq!(receipt, affected);

    // A root already in the destination is a no-op for its descendants even
    // though the application still advances the selected root itself.
    let board_revision: i64 = db
        .query_one("SELECT revision FROM boards WHERE id=$1", &[&board_id])
        .unwrap()
        .get(0);
    let again = store::SelectionMove {
        operation: Uuid::new_v4(),
        group: "target",
        board_revision,
        items: &[(parent, 2i64)],
    };
    let mut tx = db.transaction().unwrap();
    store::move_selected_items(&mut tx, actor, "Actor", board, &again).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
            &[&board_id, &child],
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    assert_eq!(history(&mut db).len(), 2);

    let stale = store::SelectionMove {
        operation: Uuid::new_v4(),
        group: "target",
        board_revision: 1,
        items: &items,
    };
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        store::move_selected_items(&mut tx, actor, "Actor", board, &stale),
        Err(store::ReorderError::Conflict)
    ));
    tx.rollback().unwrap();
}

/// The application filters root items and then reads every matching root's
/// children, so a subitem stays beside its parent through a text search or a
/// Status filter even when the child's own values do not match.
#[test]
fn search_and_filters_keep_a_matching_roots_children() {
    use boardcraft_board::views::ViewFilters;
    let schema = format!("search_children_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&test_config(), "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let [matched, matched_child, other, other_child] = std::array::from_fn(|_| Uuid::new_v4());
    let mut seed = Board::new(board);
    for (id, name) in [
        (matched, "Budget plan"),
        (matched_child, "Budget child"),
        (other, "Holiday plan"),
        (other_child, "Holiday child"),
    ] {
        seed.add_item(ItemId::new(id).unwrap(), name).unwrap();
    }
    store::create_board(&mut db, &seed).unwrap();
    let board_id = board.as_uuid();
    db.execute(
        "UPDATE board_items SET parent_item_id=$1 WHERE id=$2",
        &[&matched, &matched_child],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET parent_item_id=$1 WHERE id=$2",
        &[&other, &other_child],
    )
    .unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND kind='status'",
            &[&board_id],
        )
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value)
         VALUES($1,$2,$3,'status',1,'done') ON CONFLICT DO NOTHING",
        &[&board_id, &status, &matched],
    )
    .unwrap();

    let mut titles = |search: &str, filters: &ViewFilters| {
        let (_, _, _, items) = store::load_main_table_window_with_filters(
            &mut db, board, 0, 50, search, filters, None,
        )
        .unwrap_or_else(|_| panic!("table window"));
        items
            .iter()
            .map(|item| item.title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        titles("budget", &ViewFilters::default()),
        vec!["Budget plan", "Budget child"]
    );
    assert_eq!(
        titles("Holiday", &ViewFilters::default()),
        vec!["Holiday plan", "Holiday child"]
    );
    let status_only_done = ViewFilters {
        status_values: vec!["done".into()],
        ..ViewFilters::default()
    };
    assert_eq!(
        titles("", &status_only_done),
        vec!["Budget plan", "Budget child"]
    );

    let (_, _, groups) = store::load_main_table_structure_with_filters(
        &mut db,
        board,
        "budget",
        &ViewFilters::default(),
    )
    .unwrap_or_else(|_| panic!("structure read"));
    assert_eq!(groups[0].item_count, 2);
    assert_eq!(groups[0].subitem_count, 1);
}

#[test]
fn group_delete_hides_items_and_restores_from_trash() {
    use boardcraft_board::store::Lifecycle;
    let config = test_config();
    let schema = format!("group_delete_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let board_id = board.as_uuid();
    let mut seed = Board::new(board);
    seed.add_item(ItemId::new(Uuid::new_v4()).unwrap(), "Kept")
        .unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let hidden = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'g-gone','Gone',1,true)",
        &[&board_id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$2,'g-gone','Hidden',0)",
        &[&hidden, &board_id],
    )
    .unwrap();
    let baseline: i64 = db
        .query_one("SELECT revision FROM boards WHERE id=$1", &[&board_id])
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    store::delete_group(&mut tx, board, "g-gone", baseline, None).unwrap();
    tx.commit().unwrap();
    assert!(
        store::load_groups(&mut db, board)
            .ok()
            .unwrap()
            .iter()
            .all(|group| group.id != "g-gone")
    );
    let mut tx = db.transaction().unwrap();
    let trash = store::deleted_groups(&mut tx, board, None).unwrap();
    assert_eq!(trash.revision, baseline + 1);
    assert_eq!(trash.groups.len(), 1);
    assert_eq!(trash.groups[0].id, "g-gone");
    assert!(trash.groups[0].deleted);
    assert!(
        store::archive_page(&mut tx, board)
            .unwrap()
            .items
            .is_empty()
    );
    assert!(
        store::trash_page(&mut tx, board)
            .unwrap()
            .items
            .iter()
            .any(|item| item.id == hidden)
    );
    store::transition_group(&mut tx, board, "g-gone", Lifecycle::Restore, baseline + 1).unwrap();
    tx.commit().unwrap();
    let groups = store::load_groups(&mut db, board).ok().unwrap();
    let restored = groups.iter().find(|group| group.id == "g-gone").unwrap();
    assert_eq!(
        restored
            .items
            .iter()
            .map(|item| item.id.as_uuid())
            .collect::<Vec<_>>(),
        [hidden]
    );
    let mut tx = db.transaction().unwrap();
    assert!(
        store::deleted_groups(&mut tx, board, None)
            .unwrap()
            .groups
            .is_empty()
    );
    tx.commit().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn duplicate_board_copies_structure_items_and_files() {
    let config = test_config();
    let schema = format!("duplicate_board_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let source = BoardId::new(Uuid::new_v4()).unwrap();
    let copy = BoardId::new(Uuid::new_v4()).unwrap();
    let source_id = source.as_uuid();
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let mut seed = Board::new(source);
    seed.add_item(ItemId::new(first).unwrap(), "Alpha").unwrap();
    seed.add_item(ItemId::new(second).unwrap(), "Beta").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1",
            &[&source_id],
        )
        .unwrap()
        .get(0);
    let number = Uuid::new_v4();
    let files = Uuid::new_v4();
    let formula = Uuid::new_v4();
    let progress = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES
            ($1,$2,'Score','number',1),($1,$3,'Files','files',2)",
        &[&source_id, &number, &files],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position,formula_expression)
         VALUES($1,$2,'Double','formula',3,$3)",
        &[&source_id, &formula, &format!("{{{number}}}")],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position,progress_sources,progress_weights)
         VALUES($1,$2,'Progress','progress_tracking',4,ARRAY[$3::uuid],ARRAY[10000::smallint])",
        &[&source_id, &progress, &number],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value,number_value)
         VALUES($1,$2,$3,'status',1,'done',NULL),($1,$4,$5,'number',1,NULL,7.5)",
        &[&source_id, &status, &first, &number, &second],
    )
    .unwrap();
    let file_id = Uuid::new_v4();
    let owner = Uuid::new_v4();
    db.execute(
        "INSERT INTO column_files(id,board_id,item_id,column_id,original_column_id,owner_id,
             name,size,content_type,content)
         VALUES($1,$2,$3,$4,$4,$5,'brief.txt',5,'text/plain',$6)",
        &[
            &file_id,
            &source_id,
            &first,
            &files,
            &owner,
            &b"hello".to_vec(),
        ],
    )
    .unwrap();
    let view = Uuid::new_v4();
    db.execute(
        "INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,group_ids,position)
         VALUES($1,$2,'Review','', $3,true,ARRAY['main'],7)",
        &[&view, &source_id, &owner],
    )
    .unwrap();
    let location = Uuid::new_v4();
    db.execute("INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,'Location','location',5)", &[&source_id,&location]).unwrap();
    let mut map_settings = boardcraft_board::views::ViewSettings::default();
    map_settings.location_column_id = Some(location);
    map_settings.group_by_column_id = Some(status);
    map_settings.group_ids = vec!["main".into()];
    let mut group_filter = boardcraft_board::views::ViewFilter::new(
        "$group",
        boardcraft_board::views::ViewFilterOperator::Equals,
    );
    group_filter.values = vec!["main".into()];
    let mut tree = boardcraft_board::views::ViewFilterGroup::default();
    tree.filters.push(group_filter);
    map_settings.filter_group = Some(tree);
    map_settings
        .sorts
        .push(boardcraft_board::views::ViewSort::new(number.to_string()));
    map_settings.hidden_column_ids = vec![files.to_string()];
    map_settings.column_order = vec!["$name".into(), number.to_string()];
    map_settings
        .column_widths
        .push(boardcraft_board::views::ViewColumnWidth::new(
            number.to_string(),
            240,
        ));
    use sha2::{Digest, Sha256};
    map_settings.collapsed_group_ids = vec![
        "main".into(),
        format!("$status:{:x}", Sha256::digest(format!("{status}\ndone"))),
    ];
    let map_json = serde_json::to_string(&map_settings).unwrap();
    db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,kind,settings) VALUES($1,$2,'Map copy','',$3,true,'map',$4::text::jsonb)", &[&Uuid::new_v4(),&source_id,&owner,&map_json]).unwrap();
    db.execute(
        "UPDATE saved_views SET position=4 WHERE board_id=$1 AND name='Map copy'",
        &[&source_id],
    )
    .unwrap();
    let start = Uuid::new_v4();
    let end = Uuid::new_v4();
    for (id, title, position) in [(start, "Starts", 6_i64), (end, "Ends", 7)] {
        db.execute(
            "INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,$3,'date',$4)",
            &[&id, &source_id, &title, &position],
        )
        .unwrap();
    }
    let mut canonical = map_settings.clone();
    canonical.status_column_id = Some(status);
    canonical.date_column_id = Some(start);
    canonical.end_date_column_id = Some(end);
    canonical.chart_widgets=serde_json::from_value(serde_json::json!([
        {"id":"stack","name":"Date total","kind":"stacked_bar","date_column_id":start,"stack_column_id":status,"aggregation":"sum","value_column_id":number,"group_ids":["main"],"filters":[{"column_id":"$group","operator":"equals","values":["main"]}]},
        {"id":"bar","name":"Status total","kind":"bar","breakdown_column_id":status,"aggregation":"sum","value_column_id":number}
    ])).unwrap();
    canonical.form=Some(serde_json::from_value(serde_json::json!({"title":"Intake","destination_group_id":"main","questions":[
        {"column_id":"$name","title":"Name","required":true},
        {"column_id":number,"title":"Score","show_when":{"column_id":status,"values":["done"]}},
        {"column_id":"$files:standalone","title":"Attachment","kind":"files"},
        {"column_id":"$signature:standalone","title":"Signature","kind":"signature"}
    ]})).unwrap());
    let canonical_json = serde_json::to_string(&canonical).unwrap();
    let main_view = Uuid::new_v4();
    db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,kind,settings,revision,position,is_main,is_preset) VALUES($1,$2,'Main table','',$3,true,'table',$4::text::jsonb,5,0,true,true)",&[&main_view,&source_id,&owner,&canonical_json]).unwrap();
    db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,kind,settings,deleted) VALUES(gen_random_uuid(),$1,'Deleted view','',$2,true,'table',$3::text::jsonb,true)",&[&source_id,&owner,&canonical_json]).unwrap();
    db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared) VALUES(gen_random_uuid(),$1,'Another actor private','private query',$2,false)",&[&source_id,&Uuid::new_v4()]).unwrap();
    let baseline: i64 = db
        .query_one("SELECT revision FROM boards WHERE id=$1", &[&source_id])
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    store::duplicate_board_structure(&mut tx, source, copy, true, owner).unwrap();
    tx.commit().unwrap();
    let copy_id = copy.as_uuid();
    let copied_items: Vec<(Uuid, String)> = db
        .query(
            "SELECT id,title FROM board_items WHERE board_id=$1 ORDER BY title",
            &[&copy_id],
        )
        .unwrap()
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    assert_eq!(
        copied_items
            .iter()
            .map(|(_, title)| title.as_str())
            .collect::<Vec<_>>(),
        ["Alpha", "Beta"]
    );
    assert!(
        copied_items
            .iter()
            .all(|(id, _)| *id != first && *id != second)
    );
    let copied_first = copied_items[0].0;
    let copied_number: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND title='Score'",
            &[&copy_id],
        )
        .unwrap()
        .get(0);
    let copied_formula: String = db
        .query_one(
            "SELECT formula_expression FROM board_columns WHERE board_id=$1 AND title='Double'",
            &[&copy_id],
        )
        .unwrap()
        .get(0);
    assert_eq!(copied_formula, format!("{{{copied_number}}}"));
    let copied_sources: Vec<Uuid> = db
        .query_one(
            "SELECT progress_sources FROM board_columns WHERE board_id=$1 AND title='Progress'",
            &[&copy_id],
        )
        .unwrap()
        .get(0);
    assert_eq!(copied_sources, [copied_number]);
    let copied_files: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND title='Files'",
            &[&copy_id],
        )
        .unwrap()
        .get(0);
    let copied_view_groups: Vec<String> = db
        .query_one(
            "SELECT group_ids FROM saved_views WHERE board_id=$1 AND name='Review'",
            &[&copy_id],
        )
        .unwrap()
        .get(0);
    let copied_group: String = db
        .query_one("SELECT id FROM board_groups WHERE board_id=$1", &[&copy_id])
        .unwrap()
        .get(0);
    assert_eq!(copied_view_groups, [copied_group.as_str()]);
    let copied_map: boardcraft_board::views::ViewSettings = serde_json::from_str(
        &db.query_one(
            "SELECT settings::text FROM saved_views WHERE board_id=$1 AND name='Map copy'",
            &[&copy_id],
        )
        .unwrap()
        .get::<_, String>(0),
    )
    .unwrap();
    let copied_status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND kind='status'",
            &[&copy_id],
        )
        .unwrap()
        .get(0);
    assert_ne!(copied_map.location_column_id, Some(location));
    assert!(copied_map.location_column_id.is_some());
    let metadata=db.query("SELECT id,name,position,is_main,is_preset,created_by,revision FROM saved_views WHERE board_id=$1 ORDER BY position",&[&copy_id]).unwrap();
    assert_eq!(
        metadata
            .iter()
            .map(|row| (row.get::<_, String>(1), row.get::<_, i64>(2)))
            .collect::<Vec<_>>(),
        [
            ("Main table".into(), 0),
            ("Map copy".into(), 4),
            ("Review".into(), 7)
        ]
    );
    assert!(metadata[0].get::<_, bool>(3));
    assert_ne!(metadata[0].get::<_, Uuid>(0), main_view);
    assert!(metadata.iter().all(|row| !row.get::<_, bool>(4)
        && row.get::<_, Uuid>(5) == owner
        && row.get::<_, i64>(6) == 1));
    let copied_main: boardcraft_board::views::ViewSettings = serde_json::from_str(
        &db.query_one(
            "SELECT settings::text FROM saved_views WHERE board_id=$1 AND is_main",
            &[&copy_id],
        )
        .unwrap()
        .get::<_, String>(0),
    )
    .unwrap();
    let copied_start: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND title='Starts'",
            &[&copy_id],
        )
        .unwrap()
        .get(0);
    let copied_end: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND title='Ends'",
            &[&copy_id],
        )
        .unwrap()
        .get(0);
    assert_eq!(
        (
            copied_main.status_column_id,
            copied_main.date_column_id,
            copied_main.end_date_column_id
        ),
        (Some(copied_status), Some(copied_start), Some(copied_end))
    );
    let widget = &copied_main.chart_widgets[0];
    assert_eq!(
        widget.date_column_id.as_deref(),
        Some(copied_start.to_string().as_str())
    );
    assert_eq!(
        widget.stack_column_id.as_deref(),
        Some(copied_status.to_string().as_str())
    );
    assert_eq!(
        widget.value_column_id.as_deref(),
        Some(copied_number.to_string().as_str())
    );
    assert_eq!(widget.group_ids, [copied_group.as_str()]);
    assert_eq!(widget.filters[0].values, [copied_group.as_str()]);
    assert_eq!(
        copied_main.chart_widgets[1].breakdown_column_id.as_deref(),
        Some(copied_status.to_string().as_str())
    );
    let form = copied_main.form.as_ref().unwrap();
    assert_eq!(form.destination_group_id, copied_group);
    assert_eq!(form.questions[1].column_id, copied_number.to_string());
    assert_eq!(
        form.questions[1].show_when.as_ref().unwrap().column_id,
        copied_status.to_string()
    );
    assert_eq!(form.questions[2].column_id, "$files:standalone");
    assert_eq!(form.questions[3].column_id, "$signature:standalone");
    assert_eq!(copied_map.group_by_column_id, Some(copied_status));
    assert_eq!(copied_map.group_ids, [copied_group.as_str()]);
    assert_eq!(
        copied_map.filter_group.as_ref().unwrap().filters[0].values,
        [copied_group.as_str()]
    );
    assert_eq!(copied_map.sorts[0].column_id, copied_number.to_string());
    assert_eq!(
        copied_map.column_order,
        ["$name".into(), copied_number.to_string()]
    );
    assert_eq!(copied_map.hidden_column_ids, [copied_files.to_string()]);
    assert_eq!(
        copied_map.column_widths[0].column_id,
        copied_number.to_string()
    );
    assert_eq!(
        copied_map.collapsed_group_ids,
        [
            copied_group,
            format!(
                "$status:{:x}",
                Sha256::digest(format!("{copied_status}\ndone"))
            )
        ]
    );
    let mut tx = db.transaction().unwrap();
    let page = store::read_files(
        &mut tx,
        copy,
        copied_files,
        ItemId::new(copied_first).unwrap(),
        0,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(page.total_count, 1);
    assert_ne!(page.files[0].id, file_id);
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM column_files WHERE board_id=$1 AND item_id=$2",
            &[&copy_id, &copied_first],
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM column_files WHERE board_id=$1",
            &[&source_id]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    let source_revision: i64 = db
        .query_one("SELECT revision FROM boards WHERE id=$1", &[&source_id])
        .unwrap()
        .get(0);
    assert_eq!(source_revision, baseline);
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn selection_duplicate_gives_each_item_its_own_files() {
    use boardcraft_board::store::{SelectionChange, SelectionTool};
    let config = test_config();
    let schema = format!("selection_files_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let board_id = board.as_uuid();
    let item = Uuid::new_v4();
    let mut seed = Board::new(board);
    seed.add_item(ItemId::new(item).unwrap(), "Source").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let files = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position)
         VALUES($1,$2,'Files','files',1)",
        &[&board_id, &files],
    )
    .unwrap();
    let source_file = Uuid::new_v4();
    let owner = Uuid::new_v4();
    db.execute(
        "INSERT INTO column_files(id,board_id,item_id,column_id,original_column_id,owner_id,
             name,size,content_type,content)
         VALUES($1,$2,$3,$4,$4,$5,'source.txt',6,'text/plain',$6)",
        &[
            &source_file,
            &board_id,
            &item,
            &files,
            &owner,
            &b"source".to_vec(),
        ],
    )
    .unwrap();
    let revision: i64 = db
        .query_one("SELECT revision FROM boards WHERE id=$1", &[&board_id])
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    let command = SelectionChange {
        operation: Uuid::new_v4(),
        board_revision: revision,
        items: &[(item, 1)],
        tool: SelectionTool::Duplicate,
    };
    let (affected, _) = store::change_selection(&mut tx, owner, board, &command).unwrap();
    assert_eq!(affected.len(), 1);
    let copy = affected[0];
    assert_ne!(copy, item);
    let page = store::read_files(&mut tx, board, files, ItemId::new(copy).unwrap(), 0).unwrap();
    assert_eq!(page.total_count, 1);
    assert_ne!(page.files[0].id, source_file);
    assert_eq!(page.files[0].name, "source.txt");
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM column_files WHERE board_id=$1 AND item_id=$2",
            &[&board_id, &copy],
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

/// A saved board integration keeps its accepted revision, destination group,
/// typed columns and hashed token; enabling needs a stored token and a stale
/// save or toggle is a conflict, exactly like the product's Aircall setup.
#[test]
fn board_integrations_save_enable_and_reject_stale_revisions() {
    use boardcraft_board::store::integrations::{
        IntegrationError, IntegrationKind, SaveIntegration, list_integrations, save_integration,
        set_integration_enabled,
    };
    let schema = format!("board_integrations_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&test_config(), "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let board_id = board.as_uuid();
    let mut seed = Board::new(board);
    seed.add_item(ItemId::new(Uuid::new_v4()).unwrap(), "Call")
        .unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let phone = Uuid::new_v4();
    let reporter = Uuid::new_v4();
    let mail = Uuid::new_v4();
    for (id, title, kind) in [
        (phone, "Phone", "text"),
        (reporter, "Reported by", "text"),
        (mail, "Email", "email"),
    ] {
        db.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position,state)
             VALUES($1,$2,$3,$4,1,0)",
            &[&board_id, &id, &title, &kind],
        )
        .unwrap();
    }
    let actor = Uuid::new_v4();
    let id = Uuid::new_v4();
    let command = |revision: i64,
                   enabled: bool,
                   token: Option<&'static str>,
                   phone: Uuid|
     -> SaveIntegration<'static> {
        SaveIntegration {
            id,
            board,
            revision,
            name: "Aircall · Log a call",
            kind: IntegrationKind::Call,
            group: "main",
            phone_column_id: Some(phone),
            reported_by_column_id: Some(reporter),
            message_column_id: None,
            enabled,
            token,
        }
    };

    // Enabling without a token and a wrong-typed destination are refused.
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        save_integration(&mut tx, actor, &command(0, true, None, phone)),
        Err(IntegrationError::Invalid)
    ));
    assert!(matches!(
        save_integration(&mut tx, actor, &command(0, false, None, mail)),
        Err(IntegrationError::Invalid)
    ));
    tx.rollback().unwrap();

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        save_integration(&mut tx, actor, &command(0, false, Some("  "), phone)),
        Err(IntegrationError::Invalid)
    ));
    tx.rollback().unwrap();

    let mut tx = db.transaction().unwrap();
    let saved = save_integration(
        &mut tx,
        actor,
        &command(0, false, Some("secret-token"), phone),
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(saved.revision, 1);
    assert!(!saved.enabled);
    assert!(saved.has_token);
    assert_eq!(saved.group_id, "main");

    let mut tx = db.transaction().unwrap();
    let toggled = set_integration_enabled(&mut tx, board, id, true, 1).unwrap();
    tx.commit().unwrap();
    assert!(toggled.enabled);
    assert_eq!(toggled.revision, 2);
    assert!(toggled.has_token);

    // The editor's own save enables with the stored token and no new one. The
    // upsert's proposed insert row must stay disabled without a hash, or the
    // table's token check rejects the statement before the conflict branch.
    let mut tx = db.transaction().unwrap();
    let paused = save_integration(&mut tx, actor, &command(2, false, None, phone)).unwrap();
    tx.commit().unwrap();
    assert!(!paused.enabled);
    assert!(paused.has_token);
    let mut tx = db.transaction().unwrap();
    let enabled = save_integration(&mut tx, actor, &command(3, true, None, phone)).unwrap();
    tx.commit().unwrap();
    assert!(enabled.enabled);
    assert!(enabled.has_token);
    assert_eq!(enabled.revision, 4);

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        save_integration(&mut tx, actor, &command(1, false, None, phone)),
        Err(IntegrationError::Conflict)
    ));
    assert!(matches!(
        set_integration_enabled(&mut tx, board, id, false, 1),
        Err(IntegrationError::Conflict)
    ));
    tx.rollback().unwrap();

    // Saving at the accepted revision keeps the stored token and clears enabled.
    let mut tx = db.transaction().unwrap();
    let paused = save_integration(&mut tx, actor, &command(4, false, None, phone)).unwrap();
    let listed = list_integrations(&mut tx, board).unwrap();
    tx.commit().unwrap();
    assert_eq!(paused.revision, 5);
    assert!(!paused.enabled);
    assert!(paused.has_token);
    assert_eq!(listed, vec![paused]);
    assert_eq!(
        db.query_one(
            "SELECT length(token_hash) FROM board_integrations WHERE id=$1",
            &[&id],
        )
        .unwrap()
        .get::<_, i32>(0),
        32,
        "the token is stored as a SHA-256 digest"
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

fn organization_database() -> (Client, String) {
    let schema = format!("organization_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&test_config(), "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema}; SET search_path TO {schema}"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    db.batch_execute(
        "CREATE TABLE accounts(id uuid PRIMARY KEY,username text NOT NULL,email text NOT NULL,role text NOT NULL,active boolean NOT NULL);
         CREATE TABLE workspaces(id uuid PRIMARY KEY,creator_id uuid NOT NULL,name text NOT NULL,position integer NOT NULL DEFAULT 0,active boolean NOT NULL,is_open boolean NOT NULL);
         CREATE TABLE board_policies(
             board_id uuid PRIMARY KEY,
             workspace_id uuid,
             name text,
             position integer,
             kind text NOT NULL DEFAULT 'private',
             creator_id uuid NOT NULL,
             active boolean NOT NULL DEFAULT true,
             state text NOT NULL DEFAULT 'active',
             folder text,
             is_template boolean NOT NULL DEFAULT false,
             created_at timestamptz,
             modified_at timestamptz
         );
         CREATE TABLE board_subscribers(board_id uuid NOT NULL,account_id uuid NOT NULL,PRIMARY KEY(board_id,account_id));
         CREATE TABLE board_favorites(account_id uuid NOT NULL,board_id uuid NOT NULL,PRIMARY KEY(account_id,board_id));",
    )
    .unwrap();
    (db, schema)
}

fn organization_history_count(db: &mut Client, board: Uuid, field: &str) -> i64 {
    db.query_one(
        "SELECT count(*) FROM board_structure_activity WHERE board_id=$1 AND field=$2",
        &[&board, &field],
    )
    .unwrap()
    .get(0)
}

#[test]
fn board_organization_metadata_owns_revision_history_and_rollback() {
    use boardcraft_board::organization::{self, OrganizationError};
    let (mut db, schema) = organization_database();
    let actor = Uuid::new_v4();
    let peer = Uuid::new_v4();
    let workspace = Uuid::new_v4();
    let other_workspace = Uuid::new_v4();
    let board = Uuid::new_v4();
    db.execute(
        "INSERT INTO accounts(id,username,email,role,active)
         VALUES($1,'owner','owner@example.test','owner',true),($2,'peer','peer@example.test','member',true)",
        &[&actor, &peer],
    )
    .unwrap();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
         VALUES($1,$2,'Review',0,true,true),($3,$2,'Other',1,true,true)",
        &[&workspace, &actor, &other_workspace],
    )
    .unwrap();
    {
        let mut tx = db.transaction().unwrap();
        store::create_empty_board(&mut tx, BoardId::new(board).unwrap()).unwrap();
        tx.execute(
            "INSERT INTO board_policies
             (board_id,workspace_id,name,position,kind,creator_id,active,state,folder,is_template,created_at,modified_at)
             VALUES($1,$2,'Review',1,'private',$3,true,'active',NULL,false,now(),now())",
            &[&board, &workspace, &actor],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO board_favorites(account_id,board_id) VALUES($1,$2)",
            &[&actor, &board],
        )
        .unwrap();
        tx.commit().unwrap();
    }

    let mut tx = db.transaction().unwrap();
    let renamed = organization::rename_board(
        &mut tx,
        board,
        actor,
        1,
        Some(workspace),
        "  Portfolio  ",
        Some(4),
    )
    .unwrap();
    assert_eq!(renamed.name, "Portfolio");
    assert_eq!(renamed.position, 4);
    assert_eq!(renamed.revision, 2);
    assert!(renamed.favorite);
    assert_eq!(renamed.kind, "private");
    tx.commit().unwrap();
    assert_eq!(organization_history_count(&mut db, board, "Name"), 1);
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_structure_activity
             WHERE board_id=$1 AND actor_id=$2 AND field='Name'
               AND before_value='Review' AND after_value='Portfolio'",
            &[&board, &actor],
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );

    // Storing the same name still advances the accepted revision, but the
    // structure snapshot records no changed field.
    let mut tx = db.transaction().unwrap();
    let same =
        organization::rename_board(&mut tx, board, actor, 2, None, "Portfolio", None).unwrap();
    assert_eq!(same.revision, 3);
    tx.commit().unwrap();
    assert_eq!(organization_history_count(&mut db, board, "Name"), 1);

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::rename_board(&mut tx, board, actor, 2, None, "Stale", None),
        Err(OrganizationError::Conflict)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::rename_board(&mut tx, board, actor, 3, None, "  ", None),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::rename_board(
            &mut tx,
            board,
            actor,
            3,
            Some(other_workspace),
            "Elsewhere",
            None
        ),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    let discarded =
        organization::rename_board(&mut tx, board, actor, 3, None, "Discarded", None).unwrap();
    assert_eq!(discarded.revision, 4);
    tx.rollback().unwrap();
    let stored: String = db
        .query_one(
            "SELECT name FROM board_policies WHERE board_id=$1",
            &[&board],
        )
        .unwrap()
        .get(0);
    assert_eq!(stored, "Portfolio");
    assert_eq!(
        db.query_one("SELECT revision FROM boards WHERE id=$1", &[&board])
            .unwrap()
            .get::<_, i64>(0),
        3
    );

    let mut tx = db.transaction().unwrap();
    let archived = organization::set_board_state(&mut tx, board, actor, 3, "archived").unwrap();
    assert_eq!(archived.state, "archived");
    assert_eq!(archived.revision, 4);
    tx.commit().unwrap();
    assert!(
        !db.query_one(
            "SELECT active FROM board_policies WHERE board_id=$1",
            &[&board]
        )
        .unwrap()
        .get::<_, bool>(0)
    );
    assert_eq!(organization_history_count(&mut db, board, "State"), 1);
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::set_board_state(&mut tx, board, actor, 4, "staging"),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    let active = organization::set_board_state(&mut tx, board, actor, 4, "active").unwrap();
    assert_eq!(active.state, "active");
    assert_eq!(active.revision, 5);
    tx.commit().unwrap();

    let mut tx = db.transaction().unwrap();
    let folder =
        organization::set_board_folder(&mut tx, board, actor, 5, Some("  Planning  ")).unwrap();
    assert_eq!(folder.folder.as_deref(), Some("Planning"));
    assert_eq!(folder.revision, 6);
    tx.commit().unwrap();
    // Folder is not part of the board structure snapshot, so it records no
    // structure history entry.
    assert_eq!(organization_history_count(&mut db, board, "Folder"), 0);
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::set_board_folder(&mut tx, board, actor, 6, Some("   ")),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    let same_folder =
        organization::set_board_folder(&mut tx, board, actor, 6, Some("Planning")).unwrap();
    assert_eq!(same_folder.revision, 7);
    tx.commit().unwrap();
    assert_eq!(organization_history_count(&mut db, board, "Folder"), 0);
    let mut tx = db.transaction().unwrap();
    let cleared = organization::set_board_folder(&mut tx, board, actor, 7, None).unwrap();
    assert_eq!(cleared.folder, None);
    assert_eq!(cleared.revision, 8);
    tx.commit().unwrap();

    let mut tx = db.transaction().unwrap();
    let template = organization::set_board_template(&mut tx, board, actor, 8, true).unwrap();
    assert!(template.is_template);
    assert_eq!(template.revision, 9);
    tx.commit().unwrap();

    let mut expected_subscribers = vec![actor, peer];
    expected_subscribers.sort_unstable();
    let mut seen = None;
    let mut tx = db.transaction().unwrap();
    let shared = organization::set_board_access(
        &mut tx,
        board,
        actor,
        9,
        "shareable",
        &[peer, actor, peer],
        |_, kind, ids| {
            seen = Some((kind.to_owned(), ids.to_vec()));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(shared.kind, "shareable");
    assert_eq!(shared.subscriber_ids, expected_subscribers);
    assert_eq!(shared.revision, 10);
    assert_eq!(
        seen,
        Some(("shareable".to_owned(), expected_subscribers.clone()))
    );
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_subscribers WHERE board_id=$1",
            &[&board]
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::set_board_access(
            &mut tx,
            board,
            actor,
            10,
            "secret",
            &[],
            |_, _, _| -> Result<(), OrganizationError> { panic!("validation must not run") },
        ),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::set_board_access(
            &mut tx,
            board,
            actor,
            10,
            "private",
            &[Uuid::nil()],
            |_, _, _| -> Result<(), OrganizationError> { panic!("validation must not run") },
        ),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    let main = organization::set_board_access(
        &mut tx,
        board,
        actor,
        10,
        "main",
        &[peer, actor],
        |_, _, _| Ok(()),
    )
    .unwrap();
    assert_eq!(main.kind, "main");
    assert!(main.subscriber_ids.is_empty());
    assert_eq!(main.revision, 11);
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_subscribers WHERE board_id=$1",
            &[&board]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::set_board_access(&mut tx, board, actor, 11, "private", &[peer], |_, _, _| {
            Err(OrganizationError::Invalid)
        },),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT kind FROM board_policies WHERE board_id=$1",
            &[&board]
        )
        .unwrap()
        .get::<_, String>(0),
        "main"
    );
    // The revision check precedes value and policy validation.
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::set_board_access(
            &mut tx,
            board,
            actor,
            10,
            "secret",
            &[],
            |_, _, _| -> Result<(), OrganizationError> { panic!("validation must not run") },
        ),
        Err(OrganizationError::Conflict)
    ));
    tx.rollback().unwrap();

    let mut checked = false;
    let mut tx = db.transaction().unwrap();
    let moved =
        organization::move_board_to_workspace(&mut tx, board, actor, 11, other_workspace, |_| {
            checked = true;
            Ok(())
        })
        .unwrap();
    assert!(checked);
    assert_eq!(moved.workspace_id, other_workspace);
    assert_eq!(moved.folder, None);
    assert_eq!(moved.revision, 12);
    tx.commit().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::move_board_to_workspace(
            &mut tx,
            board,
            actor,
            12,
            Uuid::nil(),
            |_| -> Result<(), OrganizationError> { panic!("authorization must not run") },
        ),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::move_board_to_workspace(&mut tx, board, actor, 12, workspace, |_| Err(
            OrganizationError::Missing
        )),
        Err(OrganizationError::Missing)
    ));
    tx.rollback().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT workspace_id FROM board_policies WHERE board_id=$1",
            &[&board]
        )
        .unwrap()
        .get::<_, Uuid>(0),
        other_workspace
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::move_board_to_workspace(&mut tx, board, actor, 11, workspace, |_| Err(
            OrganizationError::Missing
        )),
        Err(OrganizationError::Conflict)
    ));
    tx.rollback().unwrap();
    let mut tx = db.transaction().unwrap();
    let restored =
        organization::move_board_to_workspace(&mut tx, board, actor, 12, workspace, |_| Ok(()))
            .unwrap();
    assert_eq!(restored.workspace_id, workspace);
    assert_eq!(restored.revision, 13);
    tx.commit().unwrap();

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::rename_board(&mut tx, Uuid::new_v4(), actor, 1, None, "Missing", None),
        Err(OrganizationError::Missing)
    ));
    tx.rollback().unwrap();
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}

#[test]
fn board_organization_duplicate_and_create_own_metadata_rows() {
    use boardcraft_board::organization::{self, DuplicateContent, OrganizationError};
    let (mut db, schema) = organization_database();
    let actor = Uuid::new_v4();
    let peer = Uuid::new_v4();
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO accounts(id,username,email,role,active)
         VALUES($1,'owner','owner@example.test','owner',true),($2,'peer','peer@example.test','member',true)",
        &[&actor, &peer],
    )
    .unwrap();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
         VALUES($1,$2,'Review',0,true,true)",
        &[&workspace, &actor],
    )
    .unwrap();
    let source = BoardId::new(Uuid::new_v4()).unwrap();
    let mut seed = Board::new(source);
    seed.add_item(ItemId::new(Uuid::new_v4()).unwrap(), "Alpha")
        .unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let source_id = source.as_uuid();
    db.execute(
        "INSERT INTO board_policies
         (board_id,workspace_id,name,position,kind,creator_id,active,state,folder,is_template,created_at,modified_at)
         VALUES($1,$2,'Source',2,'private',$3,true,'active','Design',false,now(),now())",
        &[&source_id, &workspace, &actor],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2),($1,$3)",
        &[&source_id, &actor, &peer],
    )
    .unwrap();
    let revision: i64 = db
        .query_one("SELECT revision FROM boards WHERE id=$1", &[&source_id])
        .unwrap()
        .get(0);

    let copy = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    let copied = organization::duplicate_board(
        &mut tx,
        source_id,
        actor,
        revision,
        copy,
        "  Portfolio copy  ",
        DuplicateContent::Items,
        true,
    )
    .unwrap();
    tx.commit().unwrap();
    let mut expected_subscribers = vec![actor, peer];
    expected_subscribers.sort_unstable();
    assert_eq!(copied.id, copy);
    assert_eq!(copied.name, "Portfolio copy");
    assert_eq!(copied.workspace_id, workspace);
    assert_eq!(copied.kind, "private");
    assert_eq!(copied.folder.as_deref(), Some("Design"));
    assert!(copied.is_template);
    assert_eq!(copied.revision, 1);
    assert_eq!(copied.subscriber_ids, expected_subscribers);
    assert!(!copied.favorite);
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_items WHERE board_id=$1",
            &[&copy]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_groups WHERE board_id=$1",
            &[&copy]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_subscribers WHERE board_id=$1",
            &[&copy]
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    assert_eq!(
        db.query_one("SELECT revision FROM boards WHERE id=$1", &[&source_id])
            .unwrap()
            .get::<_, i64>(0),
        revision
    );

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::duplicate_board(
            &mut tx,
            source_id,
            actor,
            revision,
            copy,
            "Again",
            DuplicateContent::Items,
            false
        ),
        Err(OrganizationError::Conflict)
    ));
    tx.rollback().unwrap();
    let fresh = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::duplicate_board(
            &mut tx,
            source_id,
            actor,
            revision - 1,
            fresh,
            "Stale",
            DuplicateContent::Structure,
            false
        ),
        Err(OrganizationError::Conflict)
    ));
    tx.rollback().unwrap();
    assert!(
        db.query_opt("SELECT 1 FROM boards WHERE id=$1", &[&fresh])
            .unwrap()
            .is_none()
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::duplicate_board(
            &mut tx,
            source_id,
            actor,
            revision,
            fresh,
            "  ",
            DuplicateContent::Structure,
            false
        ),
        Err(OrganizationError::Invalid)
    ));
    assert!(matches!(
        organization::duplicate_board(
            &mut tx,
            source_id,
            actor,
            revision,
            Uuid::nil(),
            "Fine",
            DuplicateContent::Structure,
            false
        ),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();

    db.execute(
        "UPDATE board_policies SET state='archived',active=false WHERE board_id=$1",
        &[&source_id],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::duplicate_board(
            &mut tx,
            source_id,
            actor,
            revision,
            fresh,
            "Archived source",
            DuplicateContent::Structure,
            false
        ),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();
    db.execute(
        "UPDATE board_policies SET state='active',active=true WHERE board_id=$1",
        &[&source_id],
    )
    .unwrap();

    let discarded = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    let pending = organization::duplicate_board(
        &mut tx,
        source_id,
        actor,
        revision,
        discarded,
        "Discarded",
        DuplicateContent::Items,
        false,
    )
    .unwrap();
    assert_eq!(pending.revision, 1);
    tx.rollback().unwrap();
    assert!(
        db.query_opt("SELECT 1 FROM boards WHERE id=$1", &[&discarded])
            .unwrap()
            .is_none()
    );
    assert!(
        db.query_opt(
            "SELECT 1 FROM board_policies WHERE board_id=$1",
            &[&discarded]
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_groups WHERE board_id=$1",
            &[&discarded]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );

    let structure_copy = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    let structured = organization::duplicate_board(
        &mut tx,
        source_id,
        actor,
        revision,
        structure_copy,
        "Structure",
        DuplicateContent::Structure,
        false,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(structured.revision, 1);
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_items WHERE board_id=$1",
            &[&structure_copy]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_groups WHERE board_id=$1",
            &[&structure_copy]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );

    let created = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    let outcome =
        organization::create_board(&mut tx, created, workspace, "  Design review  ", 3, actor)
            .unwrap();
    assert!(outcome.created);
    assert_eq!(outcome.id, created);
    assert_eq!(outcome.workspace_id, workspace);
    assert_eq!(outcome.name, "Design review");
    tx.commit().unwrap();
    let policy = db
        .query_one(
            "SELECT name,kind,position,creator_id,active,state FROM board_policies WHERE board_id=$1",
            &[&created],
        )
        .unwrap();
    assert_eq!(policy.get::<_, String>(0), "Design review");
    assert_eq!(policy.get::<_, String>(1), "main");
    assert_eq!(policy.get::<_, i32>(2), 3);
    assert_eq!(policy.get::<_, Uuid>(3), actor);
    assert!(policy.get::<_, bool>(4));
    assert_eq!(policy.get::<_, String>(5), "active");
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_groups WHERE board_id=$1",
            &[&created]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    let mut tx = db.transaction().unwrap();
    let retry =
        organization::create_board(&mut tx, created, workspace, "Ignored", 9, actor).unwrap();
    assert!(!retry.created);
    assert_eq!(retry.name, "Design review");
    assert_eq!(retry.id, created);
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_policies WHERE board_id=$1",
            &[&created]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_groups WHERE board_id=$1",
            &[&created]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::create_board(&mut tx, created, workspace, "Other creator", 5, peer),
        Err(OrganizationError::Conflict)
    ));
    tx.rollback().unwrap();
    db.execute(
        "UPDATE board_policies SET active=false WHERE board_id=$1",
        &[&created],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::create_board(&mut tx, created, workspace, "Archived", 5, actor),
        Err(OrganizationError::Conflict)
    ));
    tx.rollback().unwrap();
    db.execute(
        "UPDATE board_policies SET active=true WHERE board_id=$1",
        &[&created],
    )
    .unwrap();

    let invalid = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        organization::create_board(&mut tx, invalid, workspace, "   ", 0, actor),
        Err(OrganizationError::Invalid)
    ));
    assert!(matches!(
        organization::create_board(&mut tx, Uuid::nil(), workspace, "Fine", 0, actor),
        Err(OrganizationError::Invalid)
    ));
    assert!(matches!(
        organization::create_board(&mut tx, invalid, workspace, "Bad\0name", 0, actor),
        Err(OrganizationError::Invalid)
    ));
    tx.rollback().unwrap();
    assert!(
        db.query_opt("SELECT 1 FROM boards WHERE id=$1", &[&invalid])
            .unwrap()
            .is_none()
    );
    let rolled_back = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    let pending =
        organization::create_board(&mut tx, rolled_back, workspace, "Rolled back", 0, actor)
            .unwrap();
    assert!(pending.created);
    tx.rollback().unwrap();
    assert!(
        db.query_opt("SELECT 1 FROM boards WHERE id=$1", &[&rolled_back])
            .unwrap()
            .is_none()
    );
    assert!(
        db.query_opt(
            "SELECT 1 FROM board_policies WHERE board_id=$1",
            &[&rolled_back]
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_groups WHERE board_id=$1",
            &[&rolled_back]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}
