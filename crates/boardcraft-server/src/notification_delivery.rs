//! DeliverNotifications: the recurring sweep that turns accepted notification
//! intents into recipient-scoped inbox rows. The receipt and the visible row
//! commit together; a failed attempt keeps the product's bounded backoff.
//!
//! Commit the submission receipt before handing a message to the relay. A
//! disconnect after DATA is ambiguous and must never trigger a duplicate.
mod relay;
pub(super) use relay::Relay;

use boardcraft_board::{
    BoardId,
    notifications::{self, Delivery, DeliveryState},
};
use postgres::{Client, Transaction};

const MAXIMUM_BATCH: usize = 50;
const FAILURE_TEXT: &str = "Local inbox delivery failed. Accepted item data is preserved. Automatic retries are bounded; the Owner can retry failed work.";

pub(super) fn deliver_connected(
    db: &mut Client,
    hub: &crate::realtime::Hub,
) -> Result<usize, postgres::Error> {
    deliver(db, Relay::configured().as_ref(), Some(hub))
}

pub fn deliver_due(db: &mut Client) -> Result<usize, postgres::Error> {
    deliver(db, Relay::configured().as_ref(), None)
}

#[cfg(test)]
fn deliver_with(db: &mut Client, relay: Option<&Relay>) -> Result<usize, postgres::Error> {
    deliver(db, relay, None)
}

fn deliver(
    db: &mut Client,
    relay: Option<&Relay>,
    hub: Option<&crate::realtime::Hub>,
) -> Result<usize, postgres::Error> {
    let inbound = crate::conversations::mail::Addresses::configured()
        .ok()
        .flatten();
    db.execute(
        "WITH interrupted AS (UPDATE notification_deliveries SET email_status='unconfirmed'
         WHERE email_status='submitting' AND delivered_at < now() - interval '10 minutes' RETURNING id)
         UPDATE inbox_notifications SET email_status='unconfirmed' WHERE delivery_id IN (SELECT id FROM interrupted)",
        &[],
    )?;
    let mut delivered = 0;
    for _ in 0..MAXIMUM_BATCH {
        let mut tx = db.transaction()?;
        let Some(delivery) = notifications::claim_due(&mut tx)? else {
            tx.commit()?;
            break;
        };
        let mut recipient = None;
        let mut inserted = false;
        match deliver_one(
            &mut tx,
            &delivery,
            relay.is_some(),
            &mut recipient,
            &mut inserted,
        ) {
            Ok(()) => {
                let reply_to =
                    inbound
                        .as_ref()
                        .filter(|_| recipient.is_some())
                        .and_then(|(_, addresses)| {
                            let (board, _, _) =
                                crate::conversations::mail::destination(&mut tx, delivery.item_id)
                                    .ok()?;
                            (board.as_uuid() == delivery.board_id)
                                .then(|| addresses.address(delivery.item_id))
                        });
                tx.commit()?;
                if inserted && let Some(hub) = hub {
                    hub.notifications_changed(delivery.recipient_id, Some(delivery.id));
                }
                if let (Some(address), Some(relay)) = (recipient, relay) {
                    let status = if relay
                        .submit(&address, &delivery, reply_to.as_deref())
                        .is_ok()
                    {
                        "submitted"
                    } else {
                        "unconfirmed"
                    };
                    db.execute("WITH sent AS (UPDATE notification_deliveries SET email_status=$2
                        WHERE id=$1 AND email_status='submitting' RETURNING id)
                        UPDATE inbox_notifications SET email_status=$2 WHERE delivery_id IN (SELECT id FROM sent)",
                        &[&delivery.id,&status])?;
                }
                delivered += 1;
            }
            Err(error) => {
                tx.rollback()?;
                log::error!(
                    "notification delivery {} failed sqlstate={:?}",
                    delivery.id,
                    error.code()
                );
                notifications::fail_delivery(db, &delivery, FAILURE_TEXT)?;
            }
        }
    }
    Ok(delivered)
}

fn deliver_one(
    tx: &mut Transaction<'_>,
    delivery: &Delivery,
    configured: bool,
    recipient: &mut Option<String>,
    inserted: &mut bool,
) -> Result<(), postgres::Error> {
    let Some(preferences) = tx.query_opt(
        "SELECT COALESCE(p.email_enabled,false), COALESCE(p.push_enabled,true),
                COALESCE(p.mentions,true), COALESCE(p.assignments,true),
                COALESCE(p.replies,true), COALESCE(p.reactions,true),
                COALESCE(p.automations,true), COALESCE(p.channels,'{}')::text,
                COALESCE((s.working_status->>'disable_notifications_while_away')::boolean
                    AND s.working_status->>'kind'<>'IN_OFFICE'
                    AND (s.working_status->>'start_date' IS NULL OR (now() AT TIME ZONE s.time_zone)::date
                    BETWEEN (s.working_status->>'start_date')::date AND (s.working_status->>'end_date')::date),false)
                ,coalesce(p.email,a.email)
         FROM accounts a
         LEFT JOIN personal_profiles s ON s.account_id=a.id
         LEFT JOIN account_notification_preferences p ON p.account_id=a.id
         WHERE a.id=$1 AND a.active",
        &[&delivery.recipient_id],
    )?
    else {
        return finish(tx, delivery, DeliveryState::Suppressed, "not_requested");
    };
    let email_enabled: bool = preferences.get(0);
    let push_enabled: bool = preferences.get(1);
    let allowed = match delivery.kind.as_str() {
        "mention" => preferences.get::<_, bool>(2),
        "assignment" => preferences.get::<_, bool>(3),
        "reply" => preferences.get::<_, bool>(4),
        "reaction" => preferences.get::<_, bool>(5),
        "owned_item_update" => true,
        "automation" | "creation" => preferences.get::<_, bool>(6),
        _ => false,
    };
    if !allowed {
        return finish(tx, delivery, DeliveryState::Suppressed, "not_requested");
    }
    let Some(board) = BoardId::new(delivery.board_id) else {
        return finish(tx, delivery, DeliveryState::Suppressed, "not_requested");
    };
    let board_visible = crate::access::can_read_board(tx, delivery.recipient_id, board)?;
    let item_visible = tx
        .query_opt(
            "SELECT 1 FROM board_items i
             JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
             WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active",
            &[&delivery.board_id, &delivery.item_id],
        )?
        .is_some();
    if !board_visible || !item_visible {
        return finish(tx, delivery, DeliveryState::Suppressed, "not_requested");
    }

    let channels: serde_json::Value = serde_json::from_str(preferences.get(7)).unwrap_or_default();
    let quiet: bool = preferences.get(8);
    let kind = match delivery.kind.as_str() {
        "creation" => "automation",
        kind => kind,
    };
    let flag = |suffix: &str| {
        channels[format!("{kind}_{suffix}")]
            .as_bool()
            .unwrap_or(kind != "owned_item_update")
    };
    let in_app = kind == "mention" || flag("in_app");
    let email = email_enabled && !quiet && kind != "reaction" && flag("email");
    let push = in_app && push_enabled && !quiet;
    let email_status = if email && configured {
        *recipient = crate::settings::email(preferences.get(9)).ok().flatten();
        if recipient.is_some() {
            "submitting"
        } else {
            "no_address"
        }
    } else if email {
        "not_configured"
    } else {
        "not_requested"
    };
    let state = if in_app || email {
        DeliveryState::Delivered
    } else {
        DeliveryState::Suppressed
    };
    if state == DeliveryState::Delivered && in_app {
        *inserted = tx.execute(
            "INSERT INTO inbox_notifications(
                 id,board_id,item_id,automation_id,recipient_id,kind,title,message,
                 delivery_id,email_status,push_eligible)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$1,$9,$10)
             ON CONFLICT (id) DO NOTHING",
            &[
                &delivery.id,
                &delivery.board_id,
                &delivery.item_id,
                &delivery.automation_id,
                &delivery.recipient_id,
                &delivery.kind,
                &delivery.title,
                &delivery.message,
                &email_status,
                &push,
            ],
        )? == 1;
    }
    finish(tx, delivery, state, email_status)
}

fn finish(
    tx: &mut Transaction<'_>,
    delivery: &Delivery,
    state: DeliveryState,
    email_status: &str,
) -> Result<(), postgres::Error> {
    notifications::complete_delivery(tx, delivery, state, email_status)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardcraft_board::notifications::{DeliveryIntent, enqueue_delivery};
    use postgres::{Client, Config, NoTls};
    use uuid::Uuid;

    struct Fixture {
        config: Config,
        schema: String,
        board: Uuid,
        workspace: Uuid,
        owner: Uuid,
        member: Uuid,
        item: Uuid,
    }

    impl Fixture {
        fn new() -> Self {
            let url = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
                .expect("BOARDCRAFT_TEST_DATABASE_URL must name a disposable test database");
            let base: Config = url.parse().unwrap();
            assert_eq!(base.get_dbname(), Some("boardcraft_test"));
            let schema = format!("delivery_{}", Uuid::new_v4().simple());
            let mut public = base.connect(NoTls).unwrap();
            public
                .batch_execute(&format!(
                    "CREATE SCHEMA {schema}; SET search_path TO {schema}"
                ))
                .unwrap();
            let mut config = base;
            config.options(&format!("-c search_path={schema}"));
            crate::Host::migrate(&config).unwrap();

            let board = Uuid::new_v4();
            let owner = Uuid::new_v4();
            let member = Uuid::new_v4();
            let workspace = Uuid::new_v4();
            let item = Uuid::new_v4();
            let mut db = config.connect(NoTls).unwrap();
            for (id, username, role) in [(owner, "owner", "owner"), (member, "member", "member")] {
                db.execute(
                    "INSERT INTO accounts(id,username,email,role,active)
                     VALUES($1,$2,$2 || '@example.test',$3,true)",
                    &[&id, &username, &role],
                )
                .unwrap();
            }
            db.execute(
                "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
                 VALUES($1,$2,'Delivery',0,true,false)",
                &[&workspace, &owner],
            )
            .unwrap();
            db.execute("INSERT INTO boards(id) VALUES($1)", &[&board])
                .unwrap();
            db.execute(
                "INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active)
                 VALUES($1,$2,'Delivery',0,'private',$3,true)",
                &[&board, &workspace, &owner],
            )
            .unwrap();
            db.execute(
                "INSERT INTO board_groups(board_id,id,name,position,active)
                 VALUES($1,'main','Items',0,true)",
                &[&board],
            )
            .unwrap();
            db.execute(
                "INSERT INTO board_items(id,board_id,group_id,title,position)
                 VALUES($1,$2,'main','Ink',0)",
                &[&item, &board],
            )
            .unwrap();
            Self {
                config,
                schema,
                board,
                workspace,
                owner,
                member,
                item,
            }
        }

        fn client(&self) -> Client {
            self.config.connect(NoTls).unwrap()
        }

        fn intent(&self, recipient: Uuid, key: &str) -> DeliveryIntent {
            DeliveryIntent {
                board_id: self.board,
                item_id: self.item,
                automation_id: None,
                recipient_id: recipient,
                actor_id: Some(self.owner),
                kind: "automation",
                title: "Automation notification".into(),
                message: "Ink was renamed".into(),
                idempotency_key: key.into(),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let base: Config = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
                .unwrap()
                .parse()
                .unwrap();
            let _ = base
                .connect(NoTls)
                .unwrap()
                .batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema));
        }
    }

    fn enqueue(db: &mut Client, fixture: &Fixture, recipient: Uuid, key: &str) -> Uuid {
        let mut tx = db.transaction().unwrap();
        let id = enqueue_delivery(&mut tx, &fixture.intent(recipient, key)).unwrap();
        tx.commit().unwrap();
        id
    }

    #[test]
    fn an_allowed_delivery_creates_one_inbox_row_and_replays_safely() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let id = enqueue(&mut db, &fixture, fixture.owner, "delivery:allowed");
        assert_eq!(deliver_due(&mut db).unwrap(), 1);
        assert_eq!(deliver_due(&mut db).unwrap(), 0);

        let delivery = db
            .query_one(
                "SELECT state,email_status,attempts,automatic_attempts,delivered_at IS NOT NULL
                 FROM notification_deliveries WHERE id=$1",
                &[&id],
            )
            .unwrap();
        assert_eq!(delivery.get::<_, String>(0), "delivered");
        assert_eq!(delivery.get::<_, String>(1), "not_requested");
        assert_eq!(delivery.get::<_, i32>(2), 1);
        assert_eq!(delivery.get::<_, i32>(3), 1);
        assert!(delivery.get::<_, bool>(4));

        let inbox = db
            .query_one(
                "SELECT id,delivery_id,kind,title,message,email_status,push_eligible
                 FROM inbox_notifications WHERE delivery_id=$1",
                &[&id],
            )
            .unwrap();
        assert_eq!(inbox.get::<_, Uuid>(0), id);
        assert_eq!(inbox.get::<_, Uuid>(1), id);
        assert_eq!(inbox.get::<_, String>(2), "automation");
        assert_eq!(inbox.get::<_, String>(3), "Automation notification");
        assert_eq!(inbox.get::<_, String>(4), "Ink was renamed");
        assert_eq!(inbox.get::<_, String>(5), "not_requested");
        assert!(inbox.get::<_, bool>(6));
        assert_eq!(
            db.query_one("SELECT count(*) FROM inbox_notifications", &[])
                .unwrap()
                .get::<_, i64>(0),
            1
        );
    }

    #[test]
    fn inbox_projects_live_threads_and_pages_without_replaying_rows() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let post = Uuid::new_v4();
        db.execute(
            "INSERT INTO item_updates(id,board_id,item_id,author_id,body,rendered_html)
            VALUES ($1,$2,$3,$4,'hello','<p>Hello &amp; welcome</p>')",
            &[&post, &fixture.board, &fixture.item, &fixture.member],
        )
        .unwrap();
        let mut intent = fixture.intent(
            fixture.owner,
            &format!("post:{post}:1:mention:{}", fixture.owner),
        );
        intent.actor_id = Some(fixture.member);
        intent.kind = "mention";
        enqueue_delivery(&mut db, &intent).unwrap();
        assert_eq!(deliver_due(&mut db).unwrap(), 1);
        let page = notifications::list(&mut db, fixture.owner, false)
            .ok()
            .unwrap();
        assert_eq!(page.rows[0].sender_name, "member");
        assert_eq!(page.rows[0].excerpt.as_deref(), Some("Hello & welcome"));
        assert_eq!(page.rows[0].dont_miss_root, Some(post));
        let ids = [page.rows[0].id];
        let mut tx = db.transaction().unwrap();
        let token = notifications::read_batch(&mut tx, fixture.owner, &ids, None)
            .ok()
            .unwrap();
        tx.commit().unwrap();
        assert_eq!(
            notifications::list(&mut db, fixture.owner, false)
                .ok()
                .unwrap()
                .unread,
            0
        );
        let mut tx = db.transaction().unwrap();
        assert!(notifications::read_batch(&mut tx, fixture.owner, &ids, Some("stale")).is_err());
        tx.rollback().unwrap();
        let mut tx = db.transaction().unwrap();
        notifications::read_batch(&mut tx, fixture.owner, &ids, Some(&token))
            .ok()
            .unwrap();
        tx.commit().unwrap();
        db.execute("UPDATE item_updates SET deleted=true WHERE id=$1", &[&post])
            .unwrap();
        let page = notifications::list(&mut db, fixture.owner, false)
            .ok()
            .unwrap();
        assert_eq!(page.rows[0].excerpt, None);
        assert_eq!(page.rows[0].dont_miss_root, None);
        db.execute("INSERT INTO inbox_notifications(id,board_id,item_id,recipient_id,kind,title,message)
            SELECT md5(i::text)::uuid,$1,$2,$3,'assignment','Assigned','Review' FROM generate_series(1,200) i",
            &[&fixture.board,&fixture.item,&fixture.owner]).unwrap();
        let first = notifications::list(&mut db, fixture.owner, false)
            .ok()
            .unwrap();
        assert!(first.has_more);
        assert_eq!(first.unread, 201);
        let cursor = first.rows.last().unwrap().id;
        let second = notifications::list_page(&mut db, fixture.owner, false, Some(cursor))
            .ok()
            .unwrap();
        assert!(!second.has_more);
        assert_eq!(second.rows, page.rows);
        assert!(
            notifications::list_page(&mut db, fixture.member, false, Some(cursor))
                .ok()
                .unwrap()
                .rows
                .is_empty()
        );
    }

    #[test]
    fn dont_miss_graphql_pages_threads_and_guards_captured_receipts() {
        use serde_json::{Value, json};
        let f = Fixture::new();
        let mut db = f.client();
        let reader = crate::REVIEW_OWNER;
        db.execute("INSERT INTO accounts(id,username,email,role,active) VALUES($1,'Reader','reader@example.test','owner',true)",&[&reader]).unwrap();
        let hub = crate::realtime::Hub::new();
        let query = |document: &str, variables: Value| -> Value {
            let request =
                serde_json::from_value(json!({"query":document,"variables":variables})).unwrap();
            let (body, _) = crate::graphql::compatible_request(
                &f.config,
                BoardId::new(f.board).unwrap(),
                crate::Mode::Navigation,
                crate::access::Actor::ReviewOwner,
                &hub,
                request,
            )
            .ok()
            .unwrap();
            serde_json::from_slice(&body).unwrap()
        };
        let root = Uuid::new_v4();
        db.execute(
            "INSERT INTO item_updates(id,board_id,item_id,author_id,body,rendered_html)
          VALUES($1,$2,$3,$4,'Review','<p>Review</p>')",
            &[&root, &f.board, &f.item, &f.owner],
        )
        .unwrap();
        db.execute(
            "INSERT INTO item_updates(id,board_id,item_id,author_id,parent_id,body)
          SELECT gen_random_uuid(),$1,$2,$3,$4,'Reply '||n FROM generate_series(1,21) n",
            &[&f.board, &f.item, &f.owner, &root],
        )
        .unwrap();
        db.execute(
            "INSERT INTO item_update_reactions(post_id,account_id,kind) VALUES($1,$2,'like')",
            &[&root, &reader],
        )
        .unwrap();
        let mut intent = f.intent(reader, &format!("post:{root}:1:mention:{reader}"));
        intent.kind = "mention";
        let id = enqueue_delivery(&mut db, &intent).unwrap();
        deliver_due(&mut db).unwrap();
        let page = "{dontMiss{unreadCount cards{postId notificationIds} creators{id} hasMore}}";
        let response = query(page, json!({}));
        assert_eq!(
            response["data"]["dontMiss"]["cards"][0]["notificationIds"],
            json!([id]),
            "{response}"
        );
        let thread = "query($id:UUID!,$offset:Int!){dontMissThread(postId:$id,offset:$offset){card{postId} posts{id postReactions{reactionType createdAt}} files{id} me{id} hasMore}}";
        let first = query(thread, json!({"id":root,"offset":0}));
        let first = &first["data"]["dontMissThread"];
        assert_eq!(first["hasMore"], true, "{first}");
        assert_eq!(
            first["posts"][0]["postReactions"][0]["reactionType"],
            "like"
        );
        assert_eq!(first["posts"].as_array().unwrap().len(), 21);
        let next = query(thread, json!({"id":root,"offset":20}));
        assert_eq!(
            next["data"]["dontMissThread"]["posts"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let change = "mutation($post:UUID!,$ids:[UUID!]!,$undo:DateTime){setDontMissRead(postId:$post,ids:$ids,undoReadAt:$undo){ids readAt}}";
        let wrong = query(change, json!({"post":Uuid::new_v4(),"ids":[id]}));
        assert!(wrong["errors"].is_array(), "{wrong}");
        let read = query(change, json!({"post":root,"ids":[id]}));
        let token = &read["data"]["setDontMissRead"]["readAt"];
        assert!(token.is_string(), "{read}");
        assert_eq!(query(page, json!({}))["data"]["dontMiss"]["unreadCount"], 0);
        let stale = query(
            change,
            json!({"post":root,"ids":[id],"undo":"2000-01-01T00:00:00Z"}),
        );
        assert_eq!(
            stale["data"]["setDontMissRead"]["ids"],
            json!([]),
            "{stale}"
        );
        let undo = query(change, json!({"post":root,"ids":[id],"undo":token}));
        assert_eq!(
            undo["data"]["setDontMissRead"]["ids"],
            json!([id]),
            "{undo}"
        );
        assert_eq!(query(page, json!({}))["data"]["dontMiss"]["unreadCount"], 1);
    }

    #[test]
    fn a_lost_grant_suppresses_without_an_inbox_row() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let id = enqueue(&mut db, &fixture, fixture.member, "delivery:lost-grant");
        assert_eq!(deliver_due(&mut db).unwrap(), 1);
        assert_eq!(
            db.query_one(
                "SELECT state FROM notification_deliveries WHERE id=$1",
                &[&id]
            )
            .unwrap()
            .get::<_, String>(0),
            "suppressed"
        );
        assert_eq!(
            db.query_one("SELECT count(*) FROM inbox_notifications", &[])
                .unwrap()
                .get::<_, i64>(0),
            0
        );

        // A current workspace member and board subscriber receives the receipt.
        db.execute(
            "INSERT INTO workspace_members(workspace_id,account_id) VALUES($1,$2)",
            &[&fixture.workspace, &fixture.member],
        )
        .unwrap();
        db.execute(
            "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
            &[&fixture.board, &fixture.member],
        )
        .unwrap();
        let id = enqueue(&mut db, &fixture, fixture.member, "delivery:granted");
        assert_eq!(deliver_due(&mut db).unwrap(), 1);
        assert_eq!(
            db.query_one(
                "SELECT state FROM notification_deliveries WHERE id=$1",
                &[&id]
            )
            .unwrap()
            .get::<_, String>(0),
            "delivered"
        );
    }

    #[test]
    #[ignore = "requires a temporary test CA and loopback server certificate"]
    fn local_starttls_delivery_records_one_submission() {
        use rustls::{
            ServerConfig, ServerConnection, StreamOwned,
            pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
        };
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::Arc,
            time::Duration,
        };
        let dir = std::path::PathBuf::from(std::env::var_os("BOARDCRAFT_TEST_SMTP_CERTS").unwrap());
        let tls = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from_pem_file(dir.join("server.pem")).unwrap()],
                PrivateKeyDer::from_pem_file(dir.join("server.key")).unwrap(),
            )
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay =
            relay::local_test_relay(listener.local_addr().unwrap().port(), &dir.join("ca.pem"));
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let (bind, addresses) = crate::conversations::mail::Addresses::configured()
            .unwrap()
            .unwrap();
        assert!(bind.ip().is_loopback());
        let mut hub = crate::realtime::Hub::new();
        let _receiver = crate::conversations::mail::Listener::start(&fixture.config, &mut hub)
            .unwrap()
            .unwrap();
        let address = addresses.address(fixture.item);
        assert!(
            crate::conversations::mail::destination(&mut db.transaction().unwrap(), fixture.item)
                .is_err()
        );
        db.execute(
            "UPDATE workspaces SET is_open=true WHERE id=$1",
            &[&fixture.workspace],
        )
        .unwrap();
        db.execute(
            "UPDATE board_policies SET kind='main' WHERE board_id=$1",
            &[&fixture.board],
        )
        .unwrap();
        db.execute("INSERT INTO account_notification_preferences(account_id,automations,email_enabled)
            VALUES($1,true,true) ON CONFLICT(account_id) DO UPDATE SET automations=true,email_enabled=true",&[&fixture.owner]).unwrap();
        let id = enqueue(&mut db, &fixture, fixture.owner, "delivery:local-smtp");
        let server = std::thread::spawn(move || {
            let (socket, peer) = listener.accept().unwrap();
            assert!(peer.ip().is_loopback());
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut conn = BufReader::new(socket);
            fn line(r: &mut impl BufRead) -> String {
                let mut s = String::new();
                assert!(r.read_line(&mut s).unwrap() > 0);
                s
            }
            conn.get_mut().write_all(b"220 local\r\n").unwrap();
            assert!(line(&mut conn).starts_with("EHLO "));
            conn.get_mut()
                .write_all(b"250-local\r\n250 STARTTLS\r\n")
                .unwrap();
            assert_eq!(line(&mut conn), "STARTTLS\r\n");
            conn.get_mut().write_all(b"220 ready\r\n").unwrap();
            let mut conn = BufReader::new(StreamOwned::new(
                ServerConnection::new(Arc::new(tls)).unwrap(),
                conn.into_inner(),
            ));
            for (command, reply) in [
                ("EHLO ", "250 AUTH PLAIN"),
                ("AUTH PLAIN ", "235 ok"),
                ("MAIL FROM:<updates@example.test>", "250 ok"),
                ("RCPT TO:<owner@example.test>", "250 ok"),
                ("DATA", "354 ready"),
            ] {
                assert!(line(&mut conn).starts_with(command));
                write!(conn.get_mut(), "{reply}\r\n").unwrap();
                conn.get_mut().flush().unwrap();
            }
            let mut data = String::new();
            loop {
                let s = line(&mut conn);
                if s == ".\r\n" {
                    break;
                }
                data.push_str(&s);
            }
            let mail = mail_parser::MessageParser::default()
                .parse(data.as_bytes())
                .unwrap();
            assert_eq!(mail.subject(), Some("Automation notification"));
            let reply_to = mail.header_raw("Reply-To").unwrap().trim().to_owned();
            assert_eq!(mail.body_text(0).unwrap().trim(), "Ink was renamed");
            conn.get_mut().write_all(b"250 accepted\r\n").unwrap();
            conn.get_mut().flush().unwrap();
            reply_to
        });
        assert_eq!(deliver_with(&mut db, Some(&relay)).unwrap(), 1);
        let row=db.query_one("SELECT d.email_status,i.email_status FROM notification_deliveries d JOIN inbox_notifications i ON i.delivery_id=d.id WHERE d.id=$1",&[&id]).unwrap();
        assert_eq!(row.get::<_, String>(0), "submitted");
        assert_eq!(row.get::<_, String>(1), "submitted");
        let reply_to = server.join().unwrap();
        assert!(reply_to == address);
        assert_eq!(deliver_with(&mut db, Some(&relay)).unwrap(), 0);
        let reply = |id: &str, status: &str| {
            let socket = std::net::TcpStream::connect(bind).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut io = BufReader::new(socket);
            let mut line = String::new();
            io.read_line(&mut line).unwrap();
            assert!(line.starts_with("220"));
            for (command, code) in [
                ("EHLO localhost".to_string(), "250"),
                ("MAIL FROM:<owner@example.test>".into(), "250"),
                (format!("RCPT TO:<{reply_to}>"), "250"),
                ("DATA".into(), "354"),
                (
                    format!(
                        "From: owner@example.test\r\nMessage-ID: <{id}@example.test>\r\nSubject: Reply\r\n\r\nAccepted on loopback\r\n."
                    ),
                    status,
                ),
                ("QUIT".into(), "221"),
            ] {
                write!(io.get_mut(), "{command}\r\n").unwrap();
                loop {
                    line.clear();
                    io.read_line(&mut line).unwrap();
                    assert!(line.starts_with(code), "{line}");
                    if line.as_bytes()[3] != b'-' {
                        break;
                    }
                }
            }
        };
        reply("reply-1", "250");
        reply("reply-1", "250");
        db.execute(
            "UPDATE board_policies SET kind='private' WHERE board_id=$1",
            &[&fixture.board],
        )
        .unwrap();
        reply("reply-2", "550");
        assert_eq!(
            db.query_one(
                "SELECT count(*) FROM item_updates WHERE item_id=$1 AND source_id='inbound-email'",
                &[&fixture.item]
            )
            .unwrap()
            .get::<_, i64>(0),
            1
        );
    }

    #[test]
    fn a_category_opt_out_suppresses_and_email_enabled_still_delivers_in_app() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        db.execute(
            "INSERT INTO account_notification_preferences(account_id,automations)
             VALUES($1,false)",
            &[&fixture.owner],
        )
        .unwrap();
        let id = enqueue(&mut db, &fixture, fixture.owner, "delivery:opt-out");
        assert_eq!(deliver_due(&mut db).unwrap(), 1);
        assert_eq!(
            db.query_one(
                "SELECT state FROM notification_deliveries WHERE id=$1",
                &[&id]
            )
            .unwrap()
            .get::<_, String>(0),
            "suppressed"
        );

        db.execute(
            "INSERT INTO account_notification_preferences(account_id,automations,email_enabled)
             VALUES($1,true,true)
             ON CONFLICT (account_id) DO UPDATE SET automations=true,email_enabled=true",
            &[&fixture.owner],
        )
        .unwrap();
        let id = enqueue(&mut db, &fixture, fixture.owner, "delivery:email");
        assert_eq!(deliver_due(&mut db).unwrap(), 1);
        let row = db
            .query_one(
                "SELECT d.state,d.email_status,i.email_status
                 FROM notification_deliveries d
                 JOIN inbox_notifications i ON i.delivery_id=d.id
                 WHERE d.id=$1",
                &[&id],
            )
            .unwrap();
        assert_eq!(row.get::<_, String>(0), "delivered");
        assert_eq!(row.get::<_, String>(1), "not_configured");
        assert_eq!(row.get::<_, String>(2), "not_configured");
    }

    #[test]
    fn a_failure_keeps_a_retry_receipt_then_recovers() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let id = enqueue(&mut db, &fixture, fixture.owner, "delivery:retry");
        db.batch_execute(
            "ALTER TABLE inbox_notifications
             ADD CONSTRAINT reject_delivery CHECK (title <> 'Automation notification') NOT VALID",
        )
        .unwrap();
        assert_eq!(deliver_due(&mut db).unwrap(), 0);
        let failed = db
            .query_one(
                "SELECT state,attempts,automatic_attempts,error,next_attempt_at > now()
                 FROM notification_deliveries WHERE id=$1",
                &[&id],
            )
            .unwrap();
        assert_eq!(failed.get::<_, String>(0), "failed");
        assert_eq!(failed.get::<_, i32>(1), 1);
        assert_eq!(failed.get::<_, i32>(2), 1);
        assert!(failed.get::<_, String>(3).contains("bounded"));
        assert!(failed.get::<_, bool>(4));
        assert_eq!(
            db.query_one("SELECT count(*) FROM inbox_notifications", &[])
                .unwrap()
                .get::<_, i64>(0),
            0
        );

        db.batch_execute("ALTER TABLE inbox_notifications DROP CONSTRAINT reject_delivery")
            .unwrap();
        db.execute(
            "UPDATE notification_deliveries SET next_attempt_at=now() WHERE id=$1",
            &[&id],
        )
        .unwrap();
        assert_eq!(deliver_due(&mut db).unwrap(), 1);
        let delivered = db
            .query_one(
                "SELECT state,attempts,automatic_attempts,error
                 FROM notification_deliveries WHERE id=$1",
                &[&id],
            )
            .unwrap();
        assert_eq!(delivered.get::<_, String>(0), "delivered");
        assert_eq!(delivered.get::<_, i32>(1), 2);
        assert_eq!(delivered.get::<_, i32>(2), 2);
        assert_eq!(delivered.get::<_, Option<String>>(3), None);
        assert_eq!(
            db.query_one("SELECT count(*) FROM inbox_notifications", &[])
                .unwrap()
                .get::<_, i64>(0),
            1
        );
    }

    #[test]
    fn an_idempotency_key_returns_the_same_receipt() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let first = enqueue(&mut db, &fixture, fixture.owner, "delivery:same");
        let second = enqueue(&mut db, &fixture, fixture.owner, "delivery:same");
        assert_eq!(first, second);
        assert_eq!(
            db.query_one("SELECT count(*) FROM notification_deliveries", &[])
                .unwrap()
                .get::<_, i64>(0),
            1
        );
    }

    #[test]
    fn backoff_matches_the_policy_and_stops_after_five_attempts() {
        assert_eq!(notifications::backoff_seconds(1), Some(60.0));
        assert_eq!(notifications::backoff_seconds(2), Some(120.0));
        assert_eq!(notifications::backoff_seconds(3), Some(240.0));
        assert_eq!(notifications::backoff_seconds(4), Some(480.0));
        assert_eq!(notifications::backoff_seconds(5), None);
        assert_eq!(notifications::backoff_seconds(20), None);
    }
}
