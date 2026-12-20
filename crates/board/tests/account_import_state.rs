//! Durable account import state: runs, progress, archives, roster and records.
use boardcraft_board::store;
use boardcraft_board::store::item_import::{
    self, ItemImportFormat, ItemImportListingIssue, ItemImportState,
    account::{self, AccountImportError, AccountImportProgress},
};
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
    schema: String,
    client: Client,
    owner: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let base = test_config();
        let schema = format!("account_import_state_{}", Uuid::new_v4().simple());
        let mut public = base.connect(NoTls).unwrap();
        public
            .batch_execute(&format!("CREATE SCHEMA {schema}"))
            .unwrap();
        let mut config = base;
        config.options(&format!("-c search_path={schema}"));
        let mut client = config.connect(NoTls).unwrap();
        store::migrate(&mut client).unwrap();
        for migration in [
            include_str!("../../account/migrations/0001_account_session.sql"),
            include_str!("../../account/migrations/0002_owner.sql"),
            include_str!("../../boardcraft-server/migrations/0001_private_board_access.sql"),
            include_str!("../../boardcraft-server/migrations/0002_navigation.sql"),
            include_str!("../../jobs/migrations/0001_jobs.sql"),
            include_str!("../../boardcraft-server/migrations/0027_account_import_progress.sql"),
            include_str!("../../boardcraft-server/migrations/0028_account_import_runs.sql"),
            include_str!("../../boardcraft-server/migrations/0029_account_import_details.sql"),
        ] {
            client.batch_execute(migration).unwrap();
        }
        let mut fixture = Self {
            schema,
            client,
            owner: Uuid::nil(),
        };
        fixture.owner = fixture.account("owner");
        fixture
    }

    fn account(&mut self, role: &str) -> Uuid {
        let id = Uuid::new_v4();
        self.client
            .execute(
                "INSERT INTO accounts(id,username,email,role,active) VALUES($1,$2,$3,$4,true)",
                &[
                    &id,
                    &format!("account-{}", id.simple()),
                    &format!("{id}@example.test"),
                    &role,
                ],
            )
            .unwrap();
        id
    }

    fn workspace(&mut self, owner: Uuid) -> Uuid {
        let id = Uuid::new_v4();
        self.client
            .execute(
                "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
                 VALUES($1,$2,'Imported',0,true,false)",
                &[&id, &owner],
            )
            .unwrap();
        id
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(mut db) = test_config().connect(NoTls) {
            let _ = db.batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema));
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Fixture arguments mirror the import row"
)]
fn insert_run(
    db: &mut Client,
    id: Uuid,
    owner: Uuid,
    file_name: &str,
    subdomain: &str,
    state: &str,
    message: &str,
    created_at: &str,
    digest: Option<&str>,
) {
    db.execute(
        "INSERT INTO account_import_runs(
             id,owner_id,file_name,subdomain,state,message,created_at,archive_digest)
         VALUES($1,$2,$3,$4,$5,$6,$7::text::timestamptz,$8)",
        &[
            &id,
            &owner,
            &file_name,
            &subdomain,
            &state,
            &message,
            &created_at,
            &digest,
        ],
    )
    .unwrap();
}

#[test]
fn begin_run_interrupts_running_imports_and_resets_progress() {
    let mut f = Fixture::new();
    let owner = f.owner;
    let other = f.account("owner");

    let interrupted = Uuid::new_v4();
    let completed = Uuid::new_v4();
    let other_run = Uuid::new_v4();
    insert_run(
        &mut f.client,
        interrupted,
        owner,
        "old.zip",
        "old",
        "Running",
        "working",
        "2026-01-01 00:00:00+00",
        None,
    );
    insert_run(
        &mut f.client,
        completed,
        owner,
        "done.zip",
        "done",
        "Completed",
        "Done",
        "2026-01-02 00:00:00+00",
        Some(&"A".repeat(64)),
    );
    insert_run(
        &mut f.client,
        other_run,
        other,
        "other.zip",
        "other",
        "Running",
        "running",
        "2026-01-01 00:00:00+00",
        None,
    );
    f.client
        .execute(
            "INSERT INTO account_import_progress(owner_id,stage,cancelled,paused)
             VALUES($1,'Old stage',true,true),($2,'Other stage',false,true)",
            &[&owner, &other],
        )
        .unwrap();

    let mut tx = f.client.transaction().unwrap();
    let run = account::begin_run(&mut tx, owner, "new.zip", "new-domain").unwrap();
    tx.commit().unwrap();

    assert_ne!(run, interrupted);
    let row = f
        .client
        .query_one(
            "SELECT state,message FROM account_import_runs WHERE id=$1",
            &[&interrupted],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Failed");
    assert_eq!(row.get::<_, String>(1), "Import interrupted.");

    let row = f
        .client
        .query_one(
            "SELECT state,message,archive_digest FROM account_import_runs WHERE id=$1",
            &[&completed],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Completed");
    assert_eq!(row.get::<_, String>(1), "Done");
    assert_eq!(row.get::<_, Option<String>>(2), Some("A".repeat(64)));

    let row = f
        .client
        .query_one(
            "SELECT owner_id,file_name,subdomain,state,message FROM account_import_runs
             WHERE id=$1",
            &[&run],
        )
        .unwrap();
    assert_eq!(row.get::<_, Uuid>(0), owner);
    assert_eq!(row.get::<_, String>(1), "new.zip");
    assert_eq!(row.get::<_, String>(2), "new-domain");
    assert_eq!(row.get::<_, String>(3), "Running");
    assert_eq!(row.get::<_, String>(4), "");

    let row = f
        .client
        .query_one(
            "SELECT state,message FROM account_import_runs WHERE id=$1",
            &[&other_run],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Running");
    assert_eq!(row.get::<_, String>(1), "running");

    let row = f
        .client
        .query_one(
            "SELECT stage,cancelled,paused FROM account_import_progress WHERE owner_id=$1",
            &[&owner],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Reading ZIP");
    assert!(!row.get::<_, bool>(1));
    assert!(!row.get::<_, bool>(2));

    let row = f
        .client
        .query_one(
            "SELECT stage,cancelled,paused FROM account_import_progress WHERE owner_id=$1",
            &[&other],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Other stage");
    assert!(!row.get::<_, bool>(1));
    assert!(row.get::<_, bool>(2));

    // Without an existing progress row, begin_run inserts one.
    f.client
        .execute(
            "DELETE FROM account_import_progress WHERE owner_id=$1",
            &[&owner],
        )
        .unwrap();
    let mut tx = f.client.transaction().unwrap();
    let second = account::begin_run(&mut tx, owner, "third.zip", "third").unwrap();
    tx.commit().unwrap();
    assert_ne!(second, run);
    let row = f
        .client
        .query_one(
            "SELECT stage,cancelled,paused FROM account_import_progress WHERE owner_id=$1",
            &[&owner],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Reading ZIP");
    assert!(!row.get::<_, bool>(1));
    assert!(!row.get::<_, bool>(2));
    let row = f
        .client
        .query_one(
            "SELECT state,message FROM account_import_runs WHERE id=$1",
            &[&run],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Failed");
    assert_eq!(row.get::<_, String>(1), "Import interrupted.");
}

#[test]
fn abort_run_marks_from_progress_and_removes_it() {
    let mut f = Fixture::new();
    let owner = f.owner;

    let cancelled = Uuid::new_v4();
    insert_run(
        &mut f.client,
        cancelled,
        owner,
        "cancel.zip",
        "demo",
        "Running",
        "",
        "2026-01-01 00:00:00+00",
        None,
    );
    f.client
        .execute(
            "INSERT INTO account_import_progress(owner_id,stage,cancelled,paused)
             VALUES($1,'Finishing import',true,false)",
            &[&owner],
        )
        .unwrap();
    account::abort_run(
        &mut f.client,
        owner,
        cancelled,
        Some("2 ZIP entries · Cancelled by owner"),
    )
    .unwrap();
    let row = f
        .client
        .query_one(
            "SELECT state,message FROM account_import_runs WHERE id=$1",
            &[&cancelled],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Cancelled");
    assert_eq!(
        row.get::<_, String>(1),
        "2 ZIP entries · Cancelled by owner"
    );
    assert_eq!(
        f.client
            .query_one(
                "SELECT count(*) FROM account_import_progress WHERE owner_id=$1",
                &[&owner],
            )
            .unwrap()
            .get::<_, i64>(0),
        0
    );

    // Without an explicit failure message the run takes the visible stage.
    let failed = Uuid::new_v4();
    insert_run(
        &mut f.client,
        failed,
        owner,
        "fail.zip",
        "demo",
        "Running",
        "",
        "2026-01-02 00:00:00+00",
        None,
    );
    f.client
        .execute(
            "INSERT INTO account_import_progress(owner_id,stage,cancelled,paused)
             VALUES($1,'Stage reason',false,true)",
            &[&owner],
        )
        .unwrap();
    account::abort_run(&mut f.client, owner, failed, None).unwrap();
    let row = f
        .client
        .query_one(
            "SELECT state,message FROM account_import_runs WHERE id=$1",
            &[&failed],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Failed");
    assert_eq!(row.get::<_, String>(1), "Stage reason");
    assert!(
        f.client
            .query_opt(
                "SELECT 1 FROM account_import_progress WHERE owner_id=$1",
                &[&owner]
            )
            .unwrap()
            .is_none()
    );

    // Only running runs transition; progress is still removed.
    let done = Uuid::new_v4();
    insert_run(
        &mut f.client,
        done,
        owner,
        "done.zip",
        "demo",
        "Completed",
        "Done",
        "2026-01-03 00:00:00+00",
        Some(&"B".repeat(64)),
    );
    f.client
        .execute(
            "INSERT INTO account_import_progress(owner_id,stage) VALUES($1,'Stage')",
            &[&owner],
        )
        .unwrap();
    account::abort_run(&mut f.client, owner, done, Some("ignored")).unwrap();
    let row = f
        .client
        .query_one(
            "SELECT state,message FROM account_import_runs WHERE id=$1",
            &[&done],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Completed");
    assert_eq!(row.get::<_, String>(1), "Done");
    assert!(
        f.client
            .query_opt(
                "SELECT 1 FROM account_import_progress WHERE owner_id=$1",
                &[&owner]
            )
            .unwrap()
            .is_none()
    );

    // A running run without a progress row is left untouched.
    let orphan = Uuid::new_v4();
    insert_run(
        &mut f.client,
        orphan,
        owner,
        "orphan.zip",
        "demo",
        "Running",
        "",
        "2026-01-04 00:00:00+00",
        None,
    );
    account::abort_run(&mut f.client, owner, orphan, Some("reason")).unwrap();
    let row = f
        .client
        .query_one(
            "SELECT state,message FROM account_import_runs WHERE id=$1",
            &[&orphan],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Running");

    // The update failure must not skip deleting the progress row.
    f.client
        .execute(
            "INSERT INTO account_import_progress(owner_id,stage) VALUES($1,'Stage')",
            &[&owner],
        )
        .unwrap();
    f.client
        .batch_execute("ALTER TABLE account_import_runs RENAME TO account_import_runs_hidden")
        .unwrap();
    let result = account::abort_run(&mut f.client, owner, orphan, None);
    f.client
        .batch_execute("ALTER TABLE account_import_runs_hidden RENAME TO account_import_runs")
        .unwrap();
    assert!(matches!(result, Err(AccountImportError::Database(_))));
    assert!(
        f.client
            .query_opt(
                "SELECT 1 FROM account_import_progress WHERE owner_id=$1",
                &[&owner]
            )
            .unwrap()
            .is_none()
    );
}

#[test]
fn progress_stage_tracks_pause_and_cancel_visibility() {
    let mut f = Fixture::new();
    let owner = f.owner;

    assert_eq!(
        account::update_progress_stage(&mut f.client, owner, "Stage").unwrap(),
        None
    );
    assert_eq!(
        account::progress_paused(&mut f.client, owner).unwrap(),
        None
    );
    assert_eq!(account::progress(&mut f.client, owner).unwrap(), None);
    assert_eq!(
        account::set_progress(&mut f.client, owner, true, Some(true)).unwrap(),
        None
    );

    f.client
        .execute(
            "INSERT INTO account_import_progress(owner_id,stage) VALUES($1,'Reading ZIP')",
            &[&owner],
        )
        .unwrap();
    assert_eq!(
        account::update_progress_stage(&mut f.client, owner, "Stage A").unwrap(),
        Some(false)
    );
    assert_eq!(
        account::progress(&mut f.client, owner).unwrap(),
        Some(AccountImportProgress {
            stage: "Stage A".into(),
            cancelled: false,
            paused: false,
        })
    );

    let paused = account::set_progress(&mut f.client, owner, false, Some(true))
        .unwrap()
        .unwrap();
    assert_eq!(
        paused,
        AccountImportProgress {
            stage: "Stage A".into(),
            cancelled: false,
            paused: true,
        }
    );
    assert_eq!(
        account::progress_paused(&mut f.client, owner).unwrap(),
        Some(true)
    );

    // A paused import still records stage updates and reports paused.
    assert_eq!(
        account::update_progress_stage(&mut f.client, owner, "Stage B").unwrap(),
        Some(true)
    );
    assert_eq!(
        account::progress(&mut f.client, owner)
            .unwrap()
            .unwrap()
            .stage,
        "Stage B"
    );

    let resumed = account::set_progress(&mut f.client, owner, false, Some(false))
        .unwrap()
        .unwrap();
    assert!(!resumed.paused);
    assert!(!resumed.cancelled);
    assert_eq!(
        account::progress_paused(&mut f.client, owner).unwrap(),
        Some(false)
    );
    assert_eq!(
        account::update_progress_stage(&mut f.client, owner, "Stage C").unwrap(),
        Some(false)
    );

    let cancelled = account::set_progress(&mut f.client, owner, true, None)
        .unwrap()
        .unwrap();
    assert!(cancelled.cancelled);
    // Cancel is sticky and pause can still change independently.
    let still_cancelled = account::set_progress(&mut f.client, owner, false, Some(true))
        .unwrap()
        .unwrap();
    assert!(still_cancelled.cancelled);
    assert!(still_cancelled.paused);

    assert_eq!(
        account::update_progress_stage(&mut f.client, owner, "Stage D").unwrap(),
        None
    );
    assert_eq!(
        account::progress_paused(&mut f.client, owner).unwrap(),
        None
    );
    assert_eq!(
        account::progress(&mut f.client, owner)
            .unwrap()
            .unwrap()
            .stage,
        "Stage C"
    );

    let mut tx = f.client.transaction().unwrap();
    assert!(!account::clear_finished_progress(&mut tx, owner).unwrap());
    tx.commit().unwrap();

    f.client
        .execute(
            "UPDATE account_import_progress SET cancelled=false,paused=false WHERE owner_id=$1",
            &[&owner],
        )
        .unwrap();
    let mut tx = f.client.transaction().unwrap();
    assert!(account::clear_finished_progress(&mut tx, owner).unwrap());
    tx.commit().unwrap();
    assert_eq!(account::progress(&mut f.client, owner).unwrap(), None);
    let mut tx = f.client.transaction().unwrap();
    assert!(!account::clear_finished_progress(&mut tx, owner).unwrap());
    tx.commit().unwrap();

    // A paused progress row stays for the finishing loop to retry.
    f.client
        .execute(
            "INSERT INTO account_import_progress(owner_id,stage,paused)
             VALUES($1,'Finishing',true)",
            &[&owner],
        )
        .unwrap();
    let mut tx = f.client.transaction().unwrap();
    assert!(!account::clear_finished_progress(&mut tx, owner).unwrap());
    tx.commit().unwrap();
    f.client
        .execute(
            "UPDATE account_import_progress SET paused=false WHERE owner_id=$1",
            &[&owner],
        )
        .unwrap();
    let mut tx = f.client.transaction().unwrap();
    assert!(account::clear_finished_progress(&mut tx, owner).unwrap());
    tx.commit().unwrap();
}

#[test]
fn complete_run_records_message_and_digest() {
    let mut f = Fixture::new();
    let owner = f.owner;
    let run = Uuid::new_v4();
    let digest = "D".repeat(64);
    insert_run(
        &mut f.client,
        run,
        owner,
        "done.zip",
        "demo",
        "Running",
        "",
        "2026-01-01 00:00:00+00",
        None,
    );
    let mut tx = f.client.transaction().unwrap();
    account::complete_run(&mut tx, run, "1 ZIP entry · Imported", &digest).unwrap();
    tx.commit().unwrap();
    let row = f
        .client
        .query_one(
            "SELECT state,message,archive_digest FROM account_import_runs WHERE id=$1",
            &[&run],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Completed");
    assert_eq!(row.get::<_, String>(1), "1 ZIP entry · Imported");
    assert_eq!(row.get::<_, Option<String>>(2), Some(digest.clone()));
    assert_eq!(
        account::completed_digest(&mut f.client, owner, &run.to_string()).unwrap(),
        digest
    );
}

#[test]
fn completed_digest_requires_completed_owner_and_canonical_digest() {
    let mut f = Fixture::new();
    let owner = f.owner;
    let other = f.account("owner");
    let digest = "A".repeat(64);

    let completed = Uuid::new_v4();
    insert_run(
        &mut f.client,
        completed,
        owner,
        "done.zip",
        "demo",
        "Completed",
        "Done",
        "2026-01-01 00:00:00+00",
        Some(&digest),
    );
    assert_eq!(
        account::completed_digest(&mut f.client, owner, &completed.to_string()).unwrap(),
        digest
    );

    let check_unavailable = |f: &mut Fixture, owner: Uuid, run: &str| {
        assert!(matches!(
            account::completed_digest(&mut f.client, owner, run),
            Err(AccountImportError::Unavailable)
        ));
    };

    let lowercase = Uuid::new_v4();
    insert_run(
        &mut f.client,
        lowercase,
        owner,
        "lower.zip",
        "demo",
        "Completed",
        "Done",
        "2026-01-02 00:00:00+00",
        Some(&"a".repeat(64)),
    );
    check_unavailable(&mut f, owner, &lowercase.to_string());

    let running = Uuid::new_v4();
    insert_run(
        &mut f.client,
        running,
        owner,
        "running.zip",
        "demo",
        "Running",
        "",
        "2026-01-03 00:00:00+00",
        Some(&digest),
    );
    check_unavailable(&mut f, owner, &running.to_string());

    check_unavailable(&mut f, other, &completed.to_string());
    check_unavailable(&mut f, owner, "not-a-uuid");
    check_unavailable(&mut f, owner, &Uuid::new_v4().to_string());

    for bad in [
        "A".repeat(63),
        "A".repeat(65),
        format!("{}G", "A".repeat(63)),
        "A".repeat(63) + " ",
    ] {
        let run = Uuid::new_v4();
        insert_run(
            &mut f.client,
            run,
            owner,
            "bad.zip",
            "demo",
            "Completed",
            "Done",
            "2026-01-04 00:00:00+00",
            Some(&bad),
        );
        check_unavailable(&mut f, owner, &run.to_string());
    }

    let missing_digest = Uuid::new_v4();
    insert_run(
        &mut f.client,
        missing_digest,
        owner,
        "missing.zip",
        "demo",
        "Completed",
        "Done",
        "2026-01-05 00:00:00+00",
        None,
    );
    check_unavailable(&mut f, owner, &missing_digest.to_string());
}

#[test]
fn roster_page_searches_names_and_emails_in_source_order() {
    let mut f = Fixture::new();
    let owner = f.owner;
    let workspace = f.workspace(owner);
    f.client
        .execute(
            "INSERT INTO account_import_roster(workspace_id,source_row,profile)
             SELECT $1,n,jsonb_build_object(
                 'Name','Reviewer '||n,'Email',n||'@example.invalid','Team','QA','Empty','')
             FROM generate_series(1,101) n",
            &[&workspace],
        )
        .unwrap();

    let page = account::roster_page(&mut f.client, workspace, "", 0).unwrap();
    assert_eq!(page.len(), 101);
    assert_eq!(page[0].get("Name").unwrap(), "Reviewer 1");
    assert_eq!(page[0].get("Email").unwrap(), "1@example.invalid");
    assert_eq!(page[0].get("Team").unwrap(), "QA");
    assert_eq!(page[0].get("Empty").unwrap(), "");
    assert_eq!(page[100].get("Name").unwrap(), "Reviewer 101");

    let last = account::roster_page(&mut f.client, workspace, "", 100).unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].get("Name").unwrap(), "Reviewer 101");

    let by_name = account::roster_page(&mut f.client, workspace, "rEvIeWeR 101", 0).unwrap();
    assert_eq!(by_name.len(), 1);
    assert_eq!(by_name[0].get("Name").unwrap(), "Reviewer 101");

    let by_email = account::roster_page(&mut f.client, workspace, "99@EXAMPLE", 0).unwrap();
    assert_eq!(by_email.len(), 1);
    assert_eq!(by_email[0].get("Name").unwrap(), "Reviewer 99");

    assert!(
        account::roster_page(&mut f.client, workspace, "nobody", 0)
            .unwrap()
            .is_empty()
    );
    assert!(
        account::roster_page(&mut f.client, workspace, "", 101)
            .unwrap()
            .is_empty()
    );
    assert!(
        account::roster_page(&mut f.client, Uuid::new_v4(), "", 0)
            .unwrap()
            .is_empty()
    );

    // A non-string profile value cannot decode as a string map.
    let broken = f.workspace(owner);
    f.client
        .execute(
            "INSERT INTO account_import_roster(workspace_id,source_row,profile)
             VALUES($1,1,jsonb_build_object('Name',jsonb_build_object('nested',1),
                 'Email','broken@example.invalid'))",
            &[&broken],
        )
        .unwrap();
    assert!(matches!(
        account::roster_page(&mut f.client, broken, "nested", 0),
        Err(AccountImportError::InvalidRoster)
    ));
}

#[test]
fn catalog_orders_runs_and_prefers_live_running_stage() {
    let mut f = Fixture::new();
    let owner = f.owner;
    let other = f.account("owner");
    let oldest = Uuid::new_v4();
    let middle = Uuid::new_v4();
    let newest = Uuid::new_v4();
    let other_run = Uuid::new_v4();
    insert_run(
        &mut f.client,
        oldest,
        owner,
        "oldest.zip",
        "one",
        "Completed",
        "Done old",
        "2026-01-01 00:00:00+00",
        Some(&"A".repeat(64)),
    );
    insert_run(
        &mut f.client,
        middle,
        owner,
        "middle.zip",
        "two",
        "Running",
        "Base message",
        "2026-01-02 03:04:05.678+00",
        None,
    );
    insert_run(
        &mut f.client,
        newest,
        owner,
        "newest.zip",
        "three",
        "Completed",
        "Done new",
        "2026-01-03 00:00:00+00",
        Some(&"B".repeat(64)),
    );
    insert_run(
        &mut f.client,
        other_run,
        other,
        "other.zip",
        "four",
        "Running",
        "Other message",
        "2026-01-04 00:00:00+00",
        None,
    );
    f.client
        .execute(
            "INSERT INTO account_import_progress(owner_id,stage) VALUES($1,'Publishing · 1 of 2')",
            &[&owner],
        )
        .unwrap();

    let runs = account::catalog(&mut f.client, owner).unwrap();
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].id, newest.to_string());
    assert_eq!(runs[1].id, middle.to_string());
    assert_eq!(runs[2].id, oldest.to_string());

    assert_eq!(runs[0].state, "Completed");
    assert_eq!(runs[0].message, "Done new");
    assert_eq!(runs[0].file_name, "newest.zip");
    assert_eq!(runs[0].subdomain, "three");
    assert_eq!(runs[0].created_at, "2026-01-03 00:00:00 UTC");
    assert_eq!(runs[1].state, "Running");
    assert_eq!(runs[1].message, "Publishing · 1 of 2");
    assert_eq!(runs[1].created_at, "2026-01-02 03:04:05 UTC");
    assert_eq!(runs[2].message, "Done old");

    // Without a visible progress row a running run falls back to its message.
    f.client
        .execute(
            "DELETE FROM account_import_progress WHERE owner_id=$1",
            &[&owner],
        )
        .unwrap();
    let runs = account::catalog(&mut f.client, owner).unwrap();
    assert_eq!(runs[1].message, "Base message");

    // Paused progress is still the live stage for a running run, and the raw
    // "1 ZIP entries ·" wording is left for the server to normalise.
    f.client
        .execute(
            "INSERT INTO account_import_progress(owner_id,stage,paused)
             VALUES($1,'1 ZIP entries · Preserving ZIP',true)",
            &[&owner],
        )
        .unwrap();
    let runs = account::catalog(&mut f.client, owner).unwrap();
    assert_eq!(runs[1].message, "1 ZIP entries · Preserving ZIP");
}

#[test]
fn catalog_caps_at_100_newest_runs() {
    let mut f = Fixture::new();
    let owner = f.account("owner");
    for n in 0..105 {
        let id = Uuid::new_v4();
        insert_run(
            &mut f.client,
            id,
            owner,
            &format!("file-{n}.zip"),
            "demo",
            "Completed",
            "Done",
            &format!("2026-02-01 00:{:02}:{:02}+00", n / 60, n % 60),
            Some(&"C".repeat(64)),
        );
    }
    let runs = account::catalog(&mut f.client, owner).unwrap();
    assert_eq!(runs.len(), 100);
    assert_eq!(runs[0].file_name, "file-104.zip");
    assert_eq!(runs[0].created_at, "2026-02-01 00:01:44 UTC");
    assert_eq!(runs[99].file_name, "file-5.zip");
    assert_eq!(runs[99].created_at, "2026-02-01 00:00:05 UTC");
}

#[expect(
    clippy::too_many_arguments,
    reason = "Fixture arguments mirror the listing row"
)]
fn insert_listing_record(
    db: &mut Client,
    id: Uuid,
    owner: Uuid,
    board: Option<Uuid>,
    format: i16,
    state: i16,
    created_at: &str,
    updated_at: &str,
) {
    let config: Option<&str> = (format == 0 && state != 0).then_some("{\"board_revision\":1}");
    let receipt: Option<&str> = (state == 5).then_some("{}");
    let lease_id: Option<Uuid> = (state == 4).then(Uuid::new_v4);
    let lease_until: Option<&str> = (state == 4).then_some("2099-01-01 00:00:00+00");
    let content = b"content".to_vec();
    db.execute(
        "INSERT INTO board_item_imports(
             id,board_id,owner_id,file_name,content,state,format,configuration,receipt,
             lease_id,lease_until,created_at,updated_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8::text::jsonb,$9::text::jsonb,$10,$11::text::timestamptz,
             $12::text::timestamptz,$13::text::timestamptz)",
        &[
            &id,
            &board,
            &owner,
            &format!("file-{}.zip", id.simple()),
            &content,
            &state,
            &format,
            &config,
            &receipt,
            &lease_id,
            &lease_until,
            &created_at,
            &updated_at,
        ],
    )
    .unwrap();
}

#[test]
fn listing_maps_every_state_and_format() {
    let mut f = Fixture::new();
    let owner = f.owner;
    let board = Uuid::new_v4();
    f.client
        .execute("INSERT INTO boards(id) VALUES($1)", &[&board])
        .unwrap();
    let states = [
        ItemImportState::Uploaded,
        ItemImportState::Invalid,
        ItemImportState::Ready,
        ItemImportState::Queued,
        ItemImportState::Running,
        ItemImportState::Completed,
        ItemImportState::Cancelled,
        ItemImportState::Failed,
    ];
    for (index, expected) in states.iter().enumerate() {
        let state = index as i16;
        for format in [0i16, 1i16] {
            let id = Uuid::new_v4();
            insert_listing_record(
                &mut f.client,
                id,
                owner,
                (format == 0).then_some(board),
                format,
                state,
                "2026-01-01 00:00:00+00",
                "2026-01-01 00:00:00+00",
            );
            let rows = item_import::list_records(&mut f.client, owner, Some(id)).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].state, *expected);
            assert_eq!(
                rows[0].format,
                if format == 1 {
                    ItemImportFormat::AccountArchive
                } else {
                    ItemImportFormat::Csv
                }
            );
        }
    }

    // Legacy values 8..=11 also read as Failed; other values reject the row.
    f.client
        .batch_execute(
            "ALTER TABLE board_item_imports DROP CONSTRAINT board_item_imports_state_check",
        )
        .unwrap();
    for state in [8i16, 9, 10, 11] {
        let id = Uuid::new_v4();
        insert_listing_record(
            &mut f.client,
            id,
            owner,
            None,
            1,
            state,
            "2026-01-01 00:00:00+00",
            "2026-01-01 00:00:00+00",
        );
        let rows = item_import::list_records(&mut f.client, owner, Some(id)).unwrap();
        assert_eq!(rows[0].state, ItemImportState::Failed);
    }
    let invalid_state = Uuid::new_v4();
    insert_listing_record(
        &mut f.client,
        invalid_state,
        owner,
        None,
        1,
        12,
        "2026-01-01 00:00:00+00",
        "2026-01-01 00:00:00+00",
    );
    assert!(item_import::list_records(&mut f.client, owner, Some(invalid_state)).is_err());

    // Issues that do not match the stored issue shape reject the listing.
    let invalid_issues = Uuid::new_v4();
    insert_listing_record(
        &mut f.client,
        invalid_issues,
        owner,
        None,
        1,
        5,
        "2026-01-01 00:00:00+00",
        "2026-01-01 00:00:00+00",
    );
    f.client
        .execute(
            "UPDATE board_item_imports SET issues='[1]'::jsonb WHERE id=$1",
            &[&invalid_issues],
        )
        .unwrap();
    assert!(item_import::list_records(&mut f.client, owner, Some(invalid_issues)).is_err());
}

#[test]
fn listing_returns_fields_timestamps_and_owner_scoped_pages() {
    let mut f = Fixture::new();
    let owner = f.owner;
    let other = f.account("owner");
    let board = Uuid::new_v4();
    f.client
        .execute("INSERT INTO boards(id) VALUES($1)", &[&board])
        .unwrap();
    let workspace = f.workspace(owner);

    let rich = Uuid::from_u128(0x100);
    insert_listing_record(
        &mut f.client,
        rich,
        owner,
        None,
        1,
        5,
        "2026-03-02 04:05:06.789+00",
        "2026-03-03 00:00:00.500+00",
    );
    f.client
        .execute(
            "UPDATE board_item_imports SET
                 source_board_url=$2,source_board_id=$3,
                 source_archive_path=$4,content_hash=$5,
                 workspace_id=$6,board_name=$7,
                 total_rows=$8,processed_rows=$9,total_posts=$10,processed_posts=$11,
                 total_files=$12,processed_files=$13,progress_stage=$14,
                 ignored_rows=$15,error_count=$16,error_text=$17,
                 issues=$18::text::jsonb,warnings=$19::text::jsonb,revision=$20
             WHERE id=$1",
            &[
                &rich,
                &"https://demo.monday.com/boards/1",
                &"source-board-1",
                &"/tmp/source.zip",
                &"C".repeat(64),
                &workspace,
                &"Imported board",
                &10i32,
                &7i32,
                &3i32,
                &2i32,
                &4i32,
                &1i32,
                &"Complete",
                &5i32,
                &2i32,
                &Some("One row was skipped."),
                &"[{\"row\":2,\"column\":\"Email\",\"value\":\"bad\",\"message\":\"Invalid\"}]",
                &"[\"One warning\"]",
                &9i64,
            ],
        )
        .unwrap();

    // Ties on created_at break by id ascending; older rows come later.
    let tie_a = Uuid::from_u128(1);
    let tie_b = Uuid::from_u128(2);
    for id in [tie_b, tie_a] {
        insert_listing_record(
            &mut f.client,
            id,
            owner,
            Some(board),
            0,
            2,
            "2026-03-01 00:00:00+00",
            "2026-03-01 00:00:00+00",
        );
    }
    let older = Uuid::from_u128(3);
    insert_listing_record(
        &mut f.client,
        older,
        owner,
        Some(board),
        0,
        0,
        "2026-02-28 00:00:00+00",
        "2026-02-28 00:00:00+00",
    );

    let rows = item_import::list_records(&mut f.client, owner, None).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![rich, tie_a, tie_b, older]
    );
    let rich_row = &rows[0];
    assert_eq!(rich_row.owner_id, owner);
    assert_eq!(rich_row.file_name, format!("file-{}.zip", rich.simple()));
    assert_eq!(rich_row.state, ItemImportState::Completed);
    assert_eq!(rich_row.format, ItemImportFormat::AccountArchive);
    assert_eq!(
        rich_row.source_board_url.as_deref(),
        Some("https://demo.monday.com/boards/1")
    );
    assert_eq!(rich_row.source_board_id.as_deref(), Some("source-board-1"));
    assert_eq!(rich_row.revision, 9);
    assert_eq!(rich_row.workspace_id, Some(workspace));
    assert_eq!(rich_row.board_name, "Imported board");
    assert_eq!(rich_row.board_id, None);
    assert_eq!(rich_row.total_rows, 10);
    assert_eq!(rich_row.processed_rows, 7);
    assert_eq!(rich_row.total_posts, 3);
    assert_eq!(rich_row.processed_posts, 2);
    assert_eq!(rich_row.total_files, 4);
    assert_eq!(rich_row.processed_files, 1);
    assert_eq!(rich_row.progress_stage, "Complete");
    assert_eq!(rich_row.ignored_rows, 5);
    assert_eq!(rich_row.error_count, 2);
    assert_eq!(rich_row.error.as_deref(), Some("One row was skipped."));
    assert_eq!(
        rich_row.issues,
        vec![ItemImportListingIssue {
            row: 2,
            column: "Email".into(),
            value: "bad".into(),
            message: "Invalid".into(),
        }]
    );
    assert_eq!(rich_row.warnings, vec!["One warning".to_string()]);
    assert_eq!(rich_row.created_at, "2026-03-02T04:05:06.789Z");
    assert_eq!(rich_row.updated_at, "2026-03-03T00:00:00.500Z");

    let older_row = &rows[3];
    assert_eq!(older_row.state, ItemImportState::Uploaded);
    assert_eq!(older_row.format, ItemImportFormat::Csv);
    assert_eq!(older_row.board_id, Some(board));
    assert_eq!(older_row.board_name, "");
    assert_eq!(older_row.progress_stage, "");
    assert!(older_row.issues.is_empty());
    assert!(older_row.warnings.is_empty());
    assert_eq!(older_row.error, None);
    assert_eq!(older_row.created_at, "2026-02-28T00:00:00.000Z");

    let only = item_import::list_records(&mut f.client, owner, Some(rich)).unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].id, rich);
    assert!(
        item_import::list_records(&mut f.client, owner, Some(Uuid::new_v4()))
            .unwrap()
            .is_empty()
    );
    assert!(
        item_import::list_records(&mut f.client, other, Some(rich))
            .unwrap()
            .is_empty()
    );

    // Another owner's listing is limited to 100 rows, ordered by created_at
    // descending and then id ascending for ties.
    for n in 1..=105u128 {
        insert_listing_record(
            &mut f.client,
            Uuid::from_u128(1000 + n),
            other,
            Some(board),
            0,
            0,
            "2026-04-01 00:00:00+00",
            "2026-04-01 00:00:00+00",
        );
    }
    let other_rows = item_import::list_records(&mut f.client, other, None).unwrap();
    assert_eq!(other_rows.len(), 100);
    assert_eq!(other_rows[0].id, Uuid::from_u128(1001));
    assert_eq!(other_rows[99].id, Uuid::from_u128(1100));
}

#[test]
fn listing_defaults_missing_legacy_text_fields() {
    let mut f = Fixture::new();
    let owner = f.owner;
    f.client
        .batch_execute(
            "ALTER TABLE board_item_imports ALTER COLUMN board_name DROP NOT NULL;
             ALTER TABLE board_item_imports ALTER COLUMN progress_stage DROP NOT NULL;
             ALTER TABLE board_item_imports ALTER COLUMN issues DROP NOT NULL;
             ALTER TABLE board_item_imports ALTER COLUMN warnings DROP NOT NULL",
        )
        .unwrap();
    let id = Uuid::new_v4();
    insert_listing_record(
        &mut f.client,
        id,
        owner,
        None,
        1,
        5,
        "2026-01-01 00:00:00+00",
        "2026-01-01 00:00:00+00",
    );
    f.client
        .execute(
            "UPDATE board_item_imports SET board_name=NULL,progress_stage=NULL,issues=NULL,warnings=NULL
             WHERE id=$1",
            &[&id],
        )
        .unwrap();
    let rows = item_import::list_records(&mut f.client, owner, Some(id)).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].board_name, "");
    assert_eq!(rows[0].progress_stage, "");
    assert!(rows[0].issues.is_empty());
    assert!(rows[0].warnings.is_empty());
}
