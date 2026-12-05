//! Due scheduled updates become one durable item update and one receipt.
//! [Boardcraft] The publisher is the only writer that turns an intent into a
//! visible post; replaying a published receipt is a no-op.
use postgres::{Client, Transaction};
use uuid::Uuid;

pub const MAXIMUM_AUTOMATIC_ATTEMPTS: i32 = 5;

pub fn publish_due(db: &mut Client) -> Result<usize, postgres::Error> {
    let ids: Vec<Uuid> = db
        .query(
            "SELECT id FROM scheduled_updates
             WHERE state IN ('pending','failed')
               AND automatic_attempts < $1
               AND next_attempt_at IS NOT NULL
               AND next_attempt_at <= now()
             ORDER BY next_attempt_at, id
             LIMIT 50",
            &[&MAXIMUM_AUTOMATIC_ATTEMPTS],
        )?
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    let mut published = 0;
    for id in ids {
        match publish_one(db, id) {
            Ok(true) => published += 1,
            Ok(false) => {}
            Err(error) => {
                mark_failed(db, id, &error)?;
            }
        }
    }
    Ok(published)
}

/// One lock, one post identity and one receipt commit together. The item must
/// still be active on the same board; a removed item fails permanently.
fn publish_one(db: &mut Client, id: Uuid) -> Result<bool, postgres::Error> {
    let mut tx = db.transaction()?;
    let row = tx.query_opt(
        "SELECT board_id,item_id,parent_id,author_id,body,revision
         FROM scheduled_updates
         WHERE id=$1 AND state IN ('pending','failed')
           AND automatic_attempts < $2
           AND next_attempt_at IS NOT NULL AND next_attempt_at <= now()
         FOR UPDATE SKIP LOCKED",
        &[&id, &MAXIMUM_AUTOMATIC_ATTEMPTS],
    )?;
    let Some(row) = row else {
        tx.commit()?;
        return Ok(false);
    };
    let board: Uuid = row.get(0);
    let item: Uuid = row.get(1);
    let parent: Option<Uuid> = row.get(2);
    let author: Uuid = row.get(3);
    let body: String = row.get(4);
    let revision: i32 = row.get(5);
    let active: bool = tx
        .query_one(
            "SELECT EXISTS(SELECT 1 FROM board_items WHERE board_id=$1 AND id=$2 AND state=0)",
            &[&board, &item],
        )?
        .get(0);
    if !active {
        tx.execute(
            "UPDATE scheduled_updates
             SET state='failed',attempts=attempts+1,automatic_attempts=automatic_attempts+1,
                 next_attempt_at=NULL,revision=revision+1,
                 error='The item is no longer active on this board.'
             WHERE id=$1",
            &[&id],
        )?;
        tx.commit()?;
        return Ok(false);
    }
    if let Some(parent) = parent {
        let owned: bool = tx
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM item_updates
                 WHERE id=$1 AND board_id=$2 AND item_id=$3)",
                &[&parent, &board, &item],
            )?
            .get(0);
        if !owned {
            tx.execute(
                "UPDATE scheduled_updates
                 SET state='failed',attempts=attempts+1,automatic_attempts=automatic_attempts+1,
                     next_attempt_at=NULL,revision=revision+1,
                     error='The replied-to update is no longer available.'
                 WHERE id=$1",
                &[&id],
            )?;
            tx.commit()?;
            return Ok(false);
        }
    }
    // The scheduled identity is the post identity, so a lost response or a
    // retried claim can never publish the same update twice.
    tx.execute(
        "INSERT INTO item_updates(id,board_id,item_id,parent_id,author_id,body,source_id)
         VALUES($1,$2,$3,$4,$5,$6,$7)
         ON CONFLICT(id) DO NOTHING",
        &[
            &id,
            &board,
            &item,
            &parent,
            &author,
            &body,
            &format!("scheduled:{id}"),
        ],
    )?;
    tx.execute(
        "UPDATE scheduled_updates
         SET state='published',attempts=attempts+1,automatic_attempts=automatic_attempts+1,
             next_attempt_at=NULL,error=NULL,revision=revision+1
         WHERE id=$1 AND revision=$2",
        &[&id, &revision],
    )?;
    tx.commit()?;
    Ok(true)
}

fn mark_failed(db: &mut Client, id: Uuid, error: &postgres::Error) -> Result<(), postgres::Error> {
    log::error!("scheduled update {} failed sqlstate={:?}", id, error.code());
    db.execute(
        "UPDATE scheduled_updates
         SET state='failed',attempts=attempts+1,automatic_attempts=automatic_attempts+1,
             next_attempt_at=CASE WHEN automatic_attempts+1 >= $2 THEN NULL
                 ELSE now() + (power(2, automatic_attempts) * interval '1 minute') END,
             error='Publishing could not be completed. Your scheduled content is retained. Retry or choose another time.',
             revision=revision+1
         WHERE id=$1 AND state IN ('pending','failed')",
        &[&id, &MAXIMUM_AUTOMATIC_ATTEMPTS],
    )?;
    Ok(())
}

/// Product entry point for "Post now" (delay 0) and a scheduled post. The job
/// claims the row at `next_attempt_at`; the intent is durable immediately.
#[allow(clippy::too_many_arguments)]
pub fn schedule(
    tx: &mut Transaction<'_>,
    id: Uuid,
    board: Uuid,
    item: Uuid,
    author: Uuid,
    body: &str,
    delay_seconds: i32,
) -> Result<(), postgres::Error> {
    let delay_seconds = delay_seconds.max(0);
    tx.execute(
        "INSERT INTO scheduled_updates(
            id,board_id,item_id,author_id,body,scheduled_at,state,next_attempt_at)
         VALUES($1,$2,$3,$4,$5,now()+($6::int * interval '1 second'),'pending',
                now()+($6::int * interval '1 second'))",
        &[&id, &board, &item, &author, &body, &delay_seconds],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardcraft_board::{Board, BoardId, ItemId, store};

    struct Fixture {
        config: postgres::Config,
        schema: String,
    }

    impl Fixture {
        fn new() -> Self {
            let url = std::env::var("RUSTDAY_TEST_DATABASE_URL")
                .expect("RUSTDAY_TEST_DATABASE_URL must name a disposable test database");
            let config: postgres::Config = url.parse().unwrap();
            assert_eq!(config.get_dbname(), Some("rustday_test"));
            let schema = format!("scheduled_{}", Uuid::new_v4().simple());
            let mut db = reconnect(&config, "public");
            db.batch_execute(&format!(
                "CREATE SCHEMA {schema}; SET search_path TO {schema}"
            ))
            .unwrap();
            store::migrate(&mut db).unwrap();
            let mut tx = db.transaction().unwrap();
            tx.batch_execute(include_str!("../migrations/0011_scheduled_updates.sql"))
                .unwrap();
            tx.commit().unwrap();
            Self { config, schema }
        }

        fn client(&self) -> Client {
            reconnect(&self.config, &self.schema)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let mut db = reconnect(&self.config, "public");
            let _ = db.batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema));
        }
    }

    fn reconnect(config: &postgres::Config, schema: &str) -> Client {
        let mut client = config.connect(postgres::NoTls).unwrap();
        client
            .batch_execute(&format!("SET search_path TO {schema}"))
            .unwrap();
        client
    }

    fn seed(db: &mut Client) -> (Uuid, Uuid, Uuid) {
        let board = BoardId::new(Uuid::new_v4()).unwrap();
        let item = ItemId::new(Uuid::new_v4()).unwrap();
        let author = Uuid::new_v4();
        let mut seed = Board::new(board);
        seed.add_item(item, "Scheduled item").unwrap();
        store::create_board(db, &seed).unwrap();
        (board.as_uuid(), item.as_uuid(), author)
    }

    #[test]
    fn a_due_update_publishes_once_and_a_future_one_stays_pending() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let (board, item, author) = seed(&mut db);
        let due = Uuid::new_v4();
        let future = Uuid::new_v4();
        let mut tx = db.transaction().unwrap();
        schedule(&mut tx, due, board, item, author, "Due body", 0).unwrap();
        tx.execute(
            "INSERT INTO scheduled_updates(
                id,board_id,item_id,author_id,body,scheduled_at,state,next_attempt_at)
             VALUES($1,$2,$3,$4,'Future body',now()+interval '1 hour','pending',now()+interval '1 hour')",
            &[&future, &board, &item, &author],
        )
        .unwrap();
        tx.commit().unwrap();

        assert_eq!(publish_due(&mut db).unwrap(), 1);
        let state: String = db
            .query_one("SELECT state FROM scheduled_updates WHERE id=$1", &[&due])
            .unwrap()
            .get(0);
        assert_eq!(state, "published");
        assert_eq!(
            db.query_one(
                "SELECT count(*) FROM item_updates WHERE id=$1 AND body='Due body'",
                &[&due]
            )
            .unwrap()
            .get::<_, i64>(0),
            1
        );
        let pending: String = db
            .query_one(
                "SELECT state FROM scheduled_updates WHERE id=$1",
                &[&future],
            )
            .unwrap()
            .get(0);
        assert_eq!(pending, "pending");

        // A replay of the same receipt publishes nothing again.
        db.execute(
            "UPDATE scheduled_updates SET state='pending',next_attempt_at=now() WHERE id=$1",
            &[&due],
        )
        .unwrap();
        assert_eq!(publish_due(&mut db).unwrap(), 1);
        assert_eq!(
            db.query_one("SELECT count(*) FROM item_updates WHERE id=$1", &[&due])
                .unwrap()
                .get::<_, i64>(0),
            1
        );
    }

    #[test]
    fn a_removed_item_fails_permanently_without_publishing() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let (board, item, author) = seed(&mut db);
        let due = Uuid::new_v4();
        let mut tx = db.transaction().unwrap();
        schedule(&mut tx, due, board, item, author, "Removed body", 0).unwrap();
        tx.commit().unwrap();
        db.execute(
            "UPDATE board_items SET state=1 WHERE board_id=$1 AND id=$2",
            &[&board, &item],
        )
        .unwrap();
        assert_eq!(publish_due(&mut db).unwrap(), 0);
        let row = db
            .query_one(
                "SELECT state,next_attempt_at IS NULL,error FROM scheduled_updates WHERE id=$1",
                &[&due],
            )
            .unwrap();
        assert_eq!(row.get::<_, String>(0), "failed");
        assert!(row.get::<_, bool>(1));
        assert!(row.get::<_, Option<String>>(2).is_some());
        assert_eq!(
            db.query_one("SELECT count(*) FROM item_updates", &[])
                .unwrap()
                .get::<_, i64>(0),
            0
        );
    }
}
