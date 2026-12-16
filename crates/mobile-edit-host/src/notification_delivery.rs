//! DeliverNotifications: the recurring sweep that turns accepted notification
//! intents into recipient-scoped inbox rows. The receipt and the visible row
//! commit together; a failed attempt keeps the reference's bounded backoff.
//!
//! This build has no mail sender, so an email request records the reference's
//! `not_configured` outcome and never blocks in-app delivery.

use boardcraft_board::{
    BoardId,
    notifications::{self, Delivery, DeliveryState},
};
use postgres::{Client, Transaction};

const MAXIMUM_BATCH: usize = 50;
const FAILURE_TEXT: &str = "Local inbox delivery failed. Accepted item data is preserved. Automatic retries are bounded; the Owner can retry failed work.";

pub fn deliver_due(db: &mut Client) -> Result<usize, postgres::Error> {
    // A submission interrupted by a process stop becomes unconfirmed instead of
    // staying Submitting forever. There is no sender yet, but the receipt rule
    // is the same one the reference applies before its delivery sweep.
    db.execute(
        "UPDATE notification_deliveries SET email_status='unconfirmed'
         WHERE email_status='submitting' AND created_at < now() - interval '10 minutes'",
        &[],
    )?;
    let mut delivered = 0;
    for _ in 0..MAXIMUM_BATCH {
        let mut tx = db.transaction()?;
        let Some(delivery) = notifications::claim_due(&mut tx)? else {
            tx.commit()?;
            break;
        };
        match deliver_one(&mut tx, &delivery) {
            Ok(()) => {
                tx.commit()?;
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

fn deliver_one(tx: &mut Transaction<'_>, delivery: &Delivery) -> Result<(), postgres::Error> {
    let Some(preferences) = tx.query_opt(
        "SELECT COALESCE(p.email_enabled,false), COALESCE(p.push_enabled,true),
                COALESCE(p.mentions,true), COALESCE(p.assignments,true),
                COALESCE(p.replies,true), COALESCE(p.reactions,true),
                COALESCE(p.automations,true), COALESCE(p.channels,'{}')::text,
                COALESCE((s.working_status->>'disable_notifications_while_away')::boolean
                    AND s.working_status->>'kind'<>'IN_OFFICE'
                    AND (s.working_status->>'start_date' IS NULL OR (now() AT TIME ZONE s.time_zone)::date
                    BETWEEN (s.working_status->>'start_date')::date AND (s.working_status->>'end_date')::date),false)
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

    let channels:serde_json::Value=serde_json::from_str(preferences.get(7)).unwrap_or_default();
    let quiet:bool=preferences.get(8);
    let kind=match delivery.kind.as_str(){"creation"=>"automation",kind=>kind};
    let flag=|suffix:&str|channels[format!("{kind}_{suffix}")].as_bool().unwrap_or(kind!="owned_item_update");
    let in_app=kind=="mention" || flag("in_app");
    let email=email_enabled && !quiet && kind!="reaction" && flag("email");
    let push=in_app && push_enabled && !quiet;
    let email_status = if email {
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
        tx.execute(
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
        )?;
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
            let url = std::env::var("RUSTDAY_TEST_DATABASE_URL")
                .expect("RUSTDAY_TEST_DATABASE_URL must name a disposable test database");
            let base: Config = url.parse().unwrap();
            assert_eq!(base.get_dbname(), Some("rustday_test"));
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
            let base: Config = std::env::var("RUSTDAY_TEST_DATABASE_URL")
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
    fn backoff_matches_the_reference_and_stops_after_five_attempts() {
        assert_eq!(notifications::backoff_seconds(1), Some(60.0));
        assert_eq!(notifications::backoff_seconds(2), Some(120.0));
        assert_eq!(notifications::backoff_seconds(3), Some(240.0));
        assert_eq!(notifications::backoff_seconds(4), Some(480.0));
        assert_eq!(notifications::backoff_seconds(5), None);
        assert_eq!(notifications::backoff_seconds(20), None);
    }
}
