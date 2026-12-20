use boardcraft_account::{directory, teams};
use postgres::{Client, Config, GenericClient, NoTls};
use uuid::Uuid;

fn test_config() -> Config {
    let url = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
        .expect("BOARDCRAFT_TEST_DATABASE_URL must name a disposable boardcraft test database");
    let config: Config = url.parse().expect("invalid PostgreSQL connection settings");
    assert_eq!(config.get_dbname(), Some("boardcraft_test"));
    config
}

struct Database {
    schema: String,
    client: Client,
}

impl Database {
    fn new() -> Self {
        let base = test_config();
        let schema = format!("account_directory_{}", Uuid::new_v4().simple());
        let mut public = base.connect(NoTls).unwrap();
        public
            .batch_execute(&format!("CREATE SCHEMA {schema}"))
            .unwrap();
        let mut config = base;
        config.options(&format!("-c search_path={schema}"));
        let mut client = config.connect(NoTls).unwrap();
        for migration in [
            include_str!("../migrations/0001_account_session.sql"),
            include_str!("../migrations/0002_owner.sql"),
            include_str!("../migrations/0003_teams.sql"),
            include_str!("../migrations/0004_directory.sql"),
        ] {
            client.batch_execute(migration).unwrap();
        }
        // Stub only the unrelated tables the server migrations reference; the
        // account-owned tables and columns are created by the real migrations.
        client
            .batch_execute(
                "CREATE TABLE boards(id uuid PRIMARY KEY);
                 CREATE TABLE workspaces(id uuid PRIMARY KEY);
                 CREATE TABLE board_policies(board_id uuid PRIMARY KEY);
                 CREATE TABLE notification_deliveries(id uuid PRIMARY KEY);",
            )
            .unwrap();
        for migration in [
            include_str!("../../boardcraft-server/migrations/0006_personal_settings.sql"),
            include_str!("../../boardcraft-server/migrations/0017_team_boards.sql"),
            include_str!("../../boardcraft-server/migrations/0022_team_dates.sql"),
            include_str!("../../boardcraft-server/migrations/0023_account_defaults.sql"),
            include_str!("../../boardcraft-server/migrations/0025_notification_channels.sql"),
        ] {
            client.batch_execute(migration).unwrap();
        }
        Self { schema, client }
    }

    fn named_account(&mut self, username: &str, role: &str, active: bool) -> Uuid {
        let id = Uuid::new_v4();
        self.client
            .execute(
                "INSERT INTO accounts(id,username,email,role,active) VALUES($1,$2,$3,$4,$5)",
                &[
                    &id,
                    &username,
                    &format!("{username}@example.test"),
                    &role,
                    &active,
                ],
            )
            .unwrap();
        id
    }

    fn account(&mut self, role: &str) -> Uuid {
        let id = Uuid::new_v4();
        self.named_account(&format!("account-{}", id.simple()), role, true)
    }

    fn session(&mut self, account: Uuid, marker: u8) {
        self.client
            .execute(
                "INSERT INTO account_sessions(token_digest,account_id) VALUES($1,$2)",
                &[&vec![marker; 32], &account],
            )
            .unwrap();
    }

    fn set_password(&mut self, account: Uuid) {
        let salt = vec![1u8; 16];
        let verifier = vec![2u8; 32];
        self.client
            .execute(
                "UPDATE accounts SET password_salt=$2,password_verifier=$3 WHERE id=$1",
                &[&account, &&salt[..], &&verifier[..]],
            )
            .unwrap();
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        if let Ok(mut db) = test_config().connect(NoTls) {
            let _ = db.batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema));
        }
    }
}

fn row_count(client: &mut impl GenericClient, sql: &str, account: Uuid) -> i64 {
    client.query_one(sql, &[&account]).unwrap().get::<_, i64>(0)
}

fn session_count(client: &mut impl GenericClient, account: Uuid) -> i64 {
    row_count(
        client,
        "SELECT count(*) FROM account_sessions WHERE account_id=$1",
        account,
    )
}

fn account_count(client: &mut impl GenericClient, account: Uuid) -> i64 {
    row_count(client, "SELECT count(*) FROM accounts WHERE id=$1", account)
}

fn preference_count(client: &mut impl GenericClient, account: Uuid) -> i64 {
    row_count(
        client,
        "SELECT count(*) FROM account_notification_preferences WHERE account_id=$1",
        account,
    )
}

fn team_member_count(client: &mut impl GenericClient, team: Uuid, account: Uuid) -> i64 {
    client
        .query_one(
            "SELECT count(*) FROM team_members WHERE team_id=$1 AND account_id=$2",
            &[&team, &account],
        )
        .unwrap()
        .get::<_, i64>(0)
}

fn team_count(client: &mut impl GenericClient, team: Uuid) -> i64 {
    row_count(client, "SELECT count(*) FROM teams WHERE id=$1", team)
}

#[test]
fn end_sessions_checks_the_account_revision_and_deletes_all_sessions() {
    let mut database = Database::new();
    let account = database.account("member");
    database.session(account, 1);
    database.session(account, 2);

    let mut tx = database.client.transaction().unwrap();
    assert_eq!(directory::end_sessions(&mut tx, account, 99).unwrap(), None);
    assert_eq!(session_count(&mut tx, account), 2);
    tx.rollback().unwrap();

    let mut tx = database.client.transaction().unwrap();
    assert_eq!(
        directory::end_sessions(&mut tx, account, 1).unwrap(),
        Some(2)
    );
    tx.rollback().unwrap();
    assert_eq!(session_count(&mut database.client, account), 2);

    let mut tx = database.client.transaction().unwrap();
    assert_eq!(
        directory::end_sessions(&mut tx, account, 1).unwrap(),
        Some(2)
    );
    tx.commit().unwrap();
    assert_eq!(session_count(&mut database.client, account), 0);

    let mut tx = database.client.transaction().unwrap();
    assert_eq!(
        directory::end_sessions(&mut tx, account, 1).unwrap(),
        Some(0),
        "ending sessions again is a no-op"
    );
    tx.commit().unwrap();
}

#[test]
fn delete_user_checks_revision_and_cascades_account_owned_rows() {
    let mut database = Database::new();
    let account = database.account("member");
    database.session(account, 3);
    database
        .client
        .execute(
            "INSERT INTO account_notification_preferences(account_id) VALUES($1)",
            &[&account],
        )
        .unwrap();
    let team = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO teams(id,name) VALUES($1,'Team')", &[&team])
        .unwrap();
    database
        .client
        .execute(
            "INSERT INTO team_members(team_id,account_id) VALUES($1,$2)",
            &[&team, &account],
        )
        .unwrap();
    let request = Uuid::new_v4();
    database
        .client
        .execute(
            "INSERT INTO team_requests(id,team_id,account_id,state) VALUES($1,$2,$3,'pending')",
            &[&request, &team, &account],
        )
        .unwrap();

    let mut tx = database.client.transaction().unwrap();
    assert!(
        !directory::delete_user(&mut tx, account, 2).unwrap(),
        "a stale revision does not delete"
    );
    assert_eq!(account_count(&mut tx, account), 1);
    assert!(directory::delete_user(&mut tx, account, 1).unwrap());
    assert_eq!(account_count(&mut tx, account), 0);
    assert_eq!(session_count(&mut tx, account), 0);
    assert_eq!(preference_count(&mut tx, account), 0);
    assert_eq!(team_member_count(&mut tx, team, account), 0);
    assert_eq!(
        tx.query_one(
            "SELECT count(*) FROM team_requests WHERE id=$1",
            &[&request]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    tx.rollback().unwrap();
    assert_eq!(account_count(&mut database.client, account), 1);
    assert_eq!(session_count(&mut database.client, account), 1);

    let mut tx = database.client.transaction().unwrap();
    assert!(directory::delete_user(&mut tx, account, 1).unwrap());
    tx.commit().unwrap();
    assert_eq!(account_count(&mut database.client, account), 0);
    assert_eq!(session_count(&mut database.client, account), 0);
    assert_eq!(preference_count(&mut database.client, account), 0);
    assert_eq!(team_member_count(&mut database.client, team, account), 0);
    let mut tx = database.client.transaction().unwrap();
    assert!(
        !directory::delete_user(&mut tx, account, 1).unwrap(),
        "deleting again reports no change"
    );
    tx.commit().unwrap();
}

#[test]
fn password_reset_marks_only_matching_unrequested_password_accounts() {
    let mut database = Database::new();
    let member = database.account("member");
    database.set_password(member);
    let other = database.account("member");
    database.set_password(other);
    let plain = database.account("member");
    let (username, email): (String, String) = {
        let row = database
            .client
            .query_one(
                "SELECT username,email FROM accounts WHERE id=$1",
                &[&member],
            )
            .unwrap();
        (row.get(0), row.get(1))
    };

    assert_eq!(
        directory::request_password_reset(&mut database.client, &username.to_uppercase()).unwrap(),
        1
    );
    let row = database
        .client
        .query_one(
            "SELECT reset_requested,revision FROM accounts WHERE id=$1",
            &[&member],
        )
        .unwrap();
    assert!(row.get::<_, bool>(0));
    assert_eq!(row.get::<_, i32>(1), 2);
    assert_eq!(
        directory::request_password_reset(&mut database.client, &email).unwrap(),
        0,
        "an already-marked account is unchanged"
    );
    assert_eq!(
        directory::request_password_reset(&mut database.client, &format!("unknown-{username}"))
            .unwrap(),
        0
    );
    let row = database
        .client
        .query_one(
            "SELECT reset_requested,revision FROM accounts WHERE id=$1",
            &[&other],
        )
        .unwrap();
    assert!(!row.get::<_, bool>(0));
    assert_eq!(row.get::<_, i32>(1), 1);
    let plain_name: String = database
        .client
        .query_one("SELECT username FROM accounts WHERE id=$1", &[&plain])
        .unwrap()
        .get(0);
    assert_eq!(
        directory::request_password_reset(&mut database.client, &plain_name).unwrap(),
        0,
        "an account without a password is not reset"
    );
}

#[test]
fn notification_preferences_copy_the_account_and_account_defaults() {
    let mut database = Database::new();
    let account = database.account("member");
    let email: String = database
        .client
        .query_one("SELECT email FROM accounts WHERE id=$1", &[&account])
        .unwrap()
        .get(0);
    database
        .client
        .batch_execute(
            "UPDATE account_defaults SET mentions=false,push_enabled=false,automations=false",
        )
        .unwrap();

    let mut tx = database.client.transaction().unwrap();
    assert_eq!(
        directory::create_notification_preferences(&mut tx, account).unwrap(),
        1
    );
    tx.rollback().unwrap();
    assert_eq!(preference_count(&mut database.client, account), 0);

    let mut tx = database.client.transaction().unwrap();
    assert_eq!(
        directory::create_notification_preferences(&mut tx, account).unwrap(),
        1
    );
    tx.commit().unwrap();
    let row = database
        .client
        .query_one(
            "SELECT email,email_enabled,mentions,assignments,replies,reactions,automations,push_enabled
             FROM account_notification_preferences WHERE account_id=$1",
            &[&account],
        )
        .unwrap();
    assert_eq!(
        row.get::<_, Option<String>>(0).as_deref(),
        Some(email.as_str())
    );
    assert!(!row.get::<_, bool>(1));
    assert!(!row.get::<_, bool>(2));
    assert!(row.get::<_, bool>(3));
    assert!(row.get::<_, bool>(4));
    assert!(row.get::<_, bool>(5));
    assert!(!row.get::<_, bool>(6));
    assert!(!row.get::<_, bool>(7));
}

#[test]
fn user_listing_filters_orders_and_clamps_the_page() {
    let mut database = Database::new();
    let zed = database.named_account("Zed", "owner", true);
    database.set_password(zed);
    let alice = database.named_account("alice", "member", true);
    database.session(alice, 4);
    database.session(alice, 5);
    database
        .client
        .execute(
            "UPDATE accounts SET reset_requested=true WHERE id=$1",
            &[&alice],
        )
        .unwrap();
    let bob = database.named_account("Bob", "viewer", false);

    let listing = directory::user_listing(&mut database.client, "", "", 0).unwrap();
    assert_eq!(listing.total, 3);
    assert_eq!(listing.active_admins, 1);
    let names: Vec<&str> = listing
        .users
        .iter()
        .map(|user| user.username.as_str())
        .collect();
    assert_eq!(names, ["alice", "Bob", "Zed"]);
    let alice_row = listing.users.iter().find(|user| user.id == alice).unwrap();
    assert_eq!(alice_row.session_count, 2);
    assert!(alice_row.needs_password);
    assert!(alice_row.reset_requested);
    let zed_row = listing.users.iter().find(|user| user.id == zed).unwrap();
    assert!(!zed_row.needs_password);
    assert!(!zed_row.reset_requested);
    let bob_row = listing.users.iter().find(|user| user.id == bob).unwrap();
    assert!(!bob_row.active);
    assert!(bob_row.needs_password);

    let filtered = directory::user_listing(&mut database.client, "AL", "", 0).unwrap();
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.users[0].id, alice);
    let viewers = directory::user_listing(&mut database.client, "", "viewer", 0).unwrap();
    assert_eq!(viewers.total, 1);
    assert_eq!(viewers.users[0].id, bob);
    let clamped = directory::user_listing(&mut database.client, "", "", 10_000).unwrap();
    assert_eq!(clamped.total, 3);
    assert_eq!(clamped.users.len(), 3);
}

#[test]
fn workspace_people_limit_scope_and_order() {
    let mut database = Database::new();
    let creator = database.named_account("creator", "owner", true);
    let member = database.named_account("member", "member", true);
    let outsider = database.named_account("outsider", "member", true);
    let guest = database.named_account("guest", "guest", true);
    let inactive = database.named_account("inactive", "member", false);
    database
        .client
        .execute(
            "INSERT INTO personal_profiles(account_id,title) VALUES($1,'Design lead')",
            &[&member],
        )
        .unwrap();

    let people =
        directory::workspace_people(&mut database.client, false, creator, &[member]).unwrap();
    let ids: Vec<Uuid> = people.iter().map(|person| person.id).collect();
    assert_eq!(ids, [creator, member]);
    assert_eq!(people[1].title, "Design lead");
    assert_eq!(people[0].title, "");
    assert_eq!(people[1].email, "member@example.test");

    let managed =
        directory::workspace_people(&mut database.client, true, creator, &[member]).unwrap();
    let ids: Vec<Uuid> = managed.iter().map(|person| person.id).collect();
    assert_eq!(ids, [creator, member, outsider]);
    assert!(!ids.contains(&guest));
    assert!(!ids.contains(&inactive));
}

#[test]
fn inspect_user_reports_the_sign_in_state() {
    let mut database = Database::new();
    let account = database.account("member");
    let inspect = directory::inspect_user(&mut database.client, account)
        .unwrap()
        .unwrap();
    assert!(inspect.active);
    assert!(!inspect.can_sign_in);
    assert_eq!(inspect.role, "member");
    database.set_password(account);
    assert!(
        directory::inspect_user(&mut database.client, account)
            .unwrap()
            .unwrap()
            .can_sign_in
    );
    assert_eq!(
        directory::inspect_user(&mut database.client, Uuid::new_v4()).unwrap(),
        None
    );
}

#[test]
fn team_creation_retry_is_idempotent_and_conflicts_on_a_changed_fingerprint() {
    let mut database = Database::new();
    let creator = database.account("member");
    let member = database.account("member");
    let inactive = database.named_account("inactive", "member", false);
    let mut members = vec![member, creator];
    members.sort();

    let team = Uuid::new_v4();
    let mut tx = database.client.transaction().unwrap();
    teams::create_team(&mut tx, team, creator, "Sales", None, b"one", &members).unwrap();
    assert_eq!(team_count(&mut tx, team), 1);
    assert_eq!(team_member_count(&mut tx, team, creator), 1);
    assert_eq!(team_member_count(&mut tx, team, member), 1);
    let owner: bool = tx
        .query_one(
            "SELECT is_owner FROM team_members WHERE team_id=$1 AND account_id=$2",
            &[&team, &creator],
        )
        .unwrap()
        .get(0);
    assert!(owner);
    teams::create_team(
        &mut tx,
        team,
        creator,
        "Ignored retry name",
        Some("avatar"),
        b"one",
        &[creator],
    )
    .unwrap();
    assert_eq!(team_member_count(&mut tx, team, member), 1);
    tx.commit().unwrap();

    let mut tx = database.client.transaction().unwrap();
    assert!(matches!(
        teams::create_team(&mut tx, team, creator, "Sales", None, b"two", &members),
        Err(teams::TeamError::Conflict)
    ));
    assert!(matches!(
        teams::create_team(&mut tx, team, member, "Sales", None, b"one", &members),
        Err(teams::TeamError::Conflict)
    ));
    tx.rollback().unwrap();

    let invalid = Uuid::new_v4();
    let mut tx = database.client.transaction().unwrap();
    assert!(matches!(
        teams::create_team(
            &mut tx,
            invalid,
            creator,
            "Invalid",
            None,
            b"three",
            &[creator, inactive],
        ),
        Err(teams::TeamError::InvalidPerson)
    ));
    tx.rollback().unwrap();
    assert_eq!(team_count(&mut database.client, invalid), 0);

    database
        .client
        .execute("UPDATE teams SET deleted=true WHERE id=$1", &[&team])
        .unwrap();
    let mut tx = database.client.transaction().unwrap();
    assert!(matches!(
        teams::create_team(&mut tx, team, creator, "Sales", None, b"one", &members),
        Err(teams::TeamError::Missing)
    ));
    tx.rollback().unwrap();
}

#[test]
fn team_member_changes_enforce_ownership_membership_and_read_only_rules() {
    let mut database = Database::new();
    let owner = database.named_account("Owner", "owner", true);
    let member = database.named_account("Member", "member", true);
    let viewer = database.named_account("Viewer", "viewer", true);
    let outsider = database.named_account("Outsider", "member", true);
    let inactive = database.named_account("Inactive", "member", false);
    let team = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO teams(id,name) VALUES($1,'Team')", &[&team])
        .unwrap();
    database
        .client
        .batch_execute(&format!(
            "INSERT INTO team_members(team_id,account_id,is_owner) VALUES
             ('{team}','{owner}',true),('{team}','{member}',false),('{team}','{viewer}',false)"
        ))
        .unwrap();

    let mut tx = database.client.transaction().unwrap();
    assert!(matches!(
        teams::change_team_member(&mut tx, team, owner, teams::MemberRoleChange::Remove),
        Err(teams::TeamError::LastOwner)
    ));
    assert!(matches!(
        teams::change_team_member(&mut tx, team, owner, teams::MemberRoleChange::Demote),
        Err(teams::TeamError::LastOwner)
    ));
    assert_eq!(
        teams::change_team_member(&mut tx, team, member, teams::MemberRoleChange::Promote).unwrap(),
        1
    );
    assert_eq!(
        teams::change_team_member(&mut tx, team, member, teams::MemberRoleChange::Promote).unwrap(),
        0,
        "promoting an existing owner is a no-op"
    );
    assert_eq!(
        teams::change_team_member(&mut tx, team, owner, teams::MemberRoleChange::Remove).unwrap(),
        1
    );
    assert_eq!(team_member_count(&mut tx, team, owner), 0);
    assert!(matches!(
        teams::change_team_member(&mut tx, team, member, teams::MemberRoleChange::Demote),
        Err(teams::TeamError::LastOwner)
    ));
    assert!(matches!(
        teams::change_team_member(&mut tx, team, outsider, teams::MemberRoleChange::Promote),
        Err(teams::TeamError::NotMember)
    ));
    assert_eq!(
        teams::change_team_member(&mut tx, team, outsider, teams::MemberRoleChange::Remove)
            .unwrap(),
        0
    );
    assert!(matches!(
        teams::change_team_member(&mut tx, team, viewer, teams::MemberRoleChange::Promote),
        Err(teams::TeamError::ReadOnlyMember)
    ));
    assert_eq!(
        teams::change_team_member(&mut tx, team, viewer, teams::MemberRoleChange::Demote).unwrap(),
        0
    );
    assert!(matches!(
        teams::change_team_member(&mut tx, team, inactive, teams::MemberRoleChange::Remove),
        Err(teams::TeamError::InvalidPerson)
    ));
    tx.rollback().unwrap();

    assert_eq!(team_member_count(&mut database.client, team, owner), 1);
    assert_eq!(team_member_count(&mut database.client, team, member), 1);
    assert_eq!(team_member_count(&mut database.client, team, viewer), 1);
    let owners: i64 = database
        .client
        .query_one(
            "SELECT count(*) FROM team_members WHERE team_id=$1 AND is_owner",
            &[&team],
        )
        .unwrap()
        .get(0);
    assert_eq!(owners, 1);
}

#[test]
fn team_membership_add_claim_delete_restore_and_bump() {
    let mut database = Database::new();
    let actor = database.named_account("Actor", "owner", true);
    let creator = database.named_account("Creator", "member", true);
    let candidate = database.named_account("Candidate", "member", true);
    let inactive = database.named_account("Inactive", "member", false);
    let team = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO teams(id,name) VALUES($1,'Team')", &[&team])
        .unwrap();
    database
        .client
        .execute(
            "INSERT INTO team_members(team_id,account_id,is_owner) VALUES($1,$2,true)",
            &[&team, &creator],
        )
        .unwrap();
    let request = Uuid::new_v4();
    database
        .client
        .execute(
            "INSERT INTO team_requests(id,team_id,account_id,state) VALUES($1,$2,$3,'pending')",
            &[&request, &team, &candidate],
        )
        .unwrap();

    let mut tx = database.client.transaction().unwrap();
    assert_eq!(
        teams::add_team_member(&mut tx, team, candidate, actor).unwrap(),
        1
    );
    assert_eq!(
        teams::add_team_member(&mut tx, team, candidate, actor).unwrap(),
        0,
        "adding the same member twice is a no-op"
    );
    let row = tx
        .query_one(
            "SELECT state,resolved_by,resolved_at IS NOT NULL FROM team_requests WHERE id=$1",
            &[&request],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "approved");
    assert_eq!(row.get::<_, Option<Uuid>>(1), Some(actor));
    assert!(row.get::<_, bool>(2));
    assert!(matches!(
        teams::add_team_member(&mut tx, team, inactive, actor),
        Err(teams::TeamError::InvalidPerson)
    ));

    assert_eq!(teams::claim_team(&mut tx, team, candidate).unwrap(), 1);
    assert_eq!(teams::claim_team(&mut tx, team, candidate).unwrap(), 0);
    let creator_owner: bool = tx
        .query_one(
            "SELECT is_owner FROM team_members WHERE team_id=$1 AND account_id=$2",
            &[&team, &creator],
        )
        .unwrap()
        .get(0);
    assert!(!creator_owner);

    let pending = Uuid::new_v4();
    tx.execute(
        "INSERT INTO team_requests(id,team_id,account_id,state) VALUES($1,$2,$3,'pending')",
        &[&pending, &team, &actor],
    )
    .unwrap();
    assert_eq!(teams::delete_team(&mut tx, team, actor).unwrap(), 1);
    let row = tx
        .query_one(
            "SELECT state,cancelled_by_deletion,resolved_by,resolved_at IS NOT NULL FROM team_requests WHERE id=$1",
            &[&pending],
        )
        .unwrap()
        .get::<_, String>(0);
    assert_eq!(row, "cancelled");
    let row = tx
        .query_one(
            "SELECT cancelled_by_deletion,resolved_by,resolved_at IS NOT NULL FROM team_requests WHERE id=$1",
            &[&pending],
        )
        .unwrap();
    assert!(row.get::<_, bool>(0));
    assert_eq!(row.get::<_, Option<Uuid>>(1), Some(actor));
    assert!(row.get::<_, bool>(2));
    let row = tx
        .query_one(
            "SELECT deleted,deleted_at IS NOT NULL FROM teams WHERE id=$1",
            &[&team],
        )
        .unwrap();
    assert!(row.get::<_, bool>(0));
    assert!(row.get::<_, bool>(1));

    assert_eq!(teams::restore_team(&mut tx, team).unwrap(), 1);
    assert_eq!(teams::restore_team(&mut tx, team).unwrap(), 0);
    let row = tx
        .query_one(
            "SELECT deleted,deleted_at IS NULL FROM teams WHERE id=$1",
            &[&team],
        )
        .unwrap();
    assert!(!row.get::<_, bool>(0));
    assert!(row.get::<_, bool>(1));

    let revision: i32 = tx
        .query_one("SELECT revision FROM teams WHERE id=$1", &[&team])
        .unwrap()
        .get(0);
    teams::bump_team(&mut tx, team).unwrap();
    let bumped: i32 = tx
        .query_one("SELECT revision FROM teams WHERE id=$1", &[&team])
        .unwrap()
        .get(0);
    assert_eq!(bumped, revision + 1);
    tx.execute("UPDATE teams SET revision=2147483647 WHERE id=$1", &[&team])
        .unwrap();
    assert!(matches!(
        teams::bump_team(&mut tx, team),
        Err(teams::TeamError::Conflict)
    ));
    tx.rollback().unwrap();
    assert_eq!(team_member_count(&mut database.client, team, candidate), 0);
    assert_eq!(
        teams::lock_team(&mut database.client, team)
            .unwrap()
            .unwrap()
            .deleted,
        false
    );
}

#[test]
fn join_requests_are_pending_idempotent_and_resolved() {
    let mut database = Database::new();
    let actor = database.named_account("Actor", "owner", true);
    let requester = database.named_account("Requester", "member", true);
    let inactive = database.named_account("Inactive", "member", false);
    let team = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO teams(id,name) VALUES($1,'Team')", &[&team])
        .unwrap();
    let revision = teams::lock_joinable_team(&mut database.client, team)
        .unwrap()
        .unwrap();
    assert_eq!(revision, 1);
    let request = Uuid::new_v4();
    let mut tx = database.client.transaction().unwrap();
    assert!(teams::create_join_request(&mut tx, request, team, requester).unwrap());
    tx.rollback().unwrap();
    assert_eq!(
        teams::join_request(&mut database.client, request).unwrap(),
        None
    );

    let mut tx = database.client.transaction().unwrap();
    assert!(teams::create_join_request(&mut tx, request, team, requester).unwrap());
    assert!(!teams::create_join_request(&mut tx, request, team, requester).unwrap());
    assert!(
        !teams::create_join_request(&mut tx, Uuid::new_v4(), team, requester).unwrap(),
        "one pending request per account and team"
    );
    let state = teams::join_request(&mut tx, request).unwrap().unwrap();
    assert_eq!(state.team_id, team);
    assert_eq!(state.account_id, requester);
    assert_eq!(state.state, "pending");
    assert_eq!(state.resolved_by, None);
    assert!(!state.cancelled_by_deletion);
    teams::resolve_join_request(&mut tx, request, "rejected", actor).unwrap();
    let state = teams::join_request(&mut tx, request).unwrap().unwrap();
    assert_eq!(state.state, "rejected");
    assert_eq!(state.resolved_by, Some(actor));
    assert!(state.cancelled_by_deletion == false);
    teams::add_join_member(&mut tx, team, requester).unwrap();
    assert_eq!(team_member_count(&mut tx, team, requester), 1);
    teams::add_join_member(&mut tx, team, requester).unwrap();
    assert_eq!(team_member_count(&mut tx, team, requester), 1);
    assert!(matches!(
        teams::add_join_member(&mut tx, team, inactive),
        Err(teams::TeamError::InvalidPerson)
    ));
    tx.commit().unwrap();
    assert_eq!(
        teams::join_request(&mut database.client, request)
            .unwrap()
            .unwrap()
            .state,
        "rejected"
    );

    let deleted = Uuid::new_v4();
    database
        .client
        .execute(
            "INSERT INTO teams(id,name,deleted) VALUES($1,'Gone',true)",
            &[&deleted],
        )
        .unwrap();
    assert_eq!(
        teams::lock_joinable_team(&mut database.client, deleted).unwrap(),
        None
    );
}

#[test]
fn team_board_subscriptions_are_idempotent_and_bounded() {
    let mut database = Database::new();
    let team = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO teams(id,name) VALUES($1,'Team')", &[&team])
        .unwrap();
    database
        .client
        .batch_execute(
            "INSERT INTO boards(id) SELECT gen_random_uuid() FROM generate_series(1,102)",
        )
        .unwrap();
    let boards: Vec<Uuid> = database
        .client
        .query("SELECT id FROM boards ORDER BY id", &[])
        .unwrap()
        .into_iter()
        .map(|row| row.get(0))
        .collect();

    let mut tx = database.client.transaction().unwrap();
    assert_eq!(teams::add_team_board(&mut tx, team, boards[0]).unwrap(), 1);
    assert_eq!(
        teams::add_team_board(&mut tx, team, boards[0]).unwrap(),
        0,
        "subscribing twice is a no-op"
    );
    assert_eq!(
        teams::team_board_ids(&mut tx, team).unwrap(),
        vec![boards[0]]
    );
    assert_eq!(
        teams::remove_team_board(&mut tx, team, boards[0]).unwrap(),
        1
    );
    assert_eq!(
        teams::remove_team_board(&mut tx, team, boards[0]).unwrap(),
        0
    );
    tx.commit().unwrap();

    database
        .client
        .execute(
            "INSERT INTO team_boards(team_id,board_id)
             SELECT $1,id FROM boards ORDER BY id LIMIT 100",
            &[&team],
        )
        .unwrap();
    let mut tx = database.client.transaction().unwrap();
    assert!(matches!(
        teams::add_team_board(&mut tx, team, boards[100]),
        Err(teams::TeamError::BoardLimit)
    ));
    tx.rollback().unwrap();
    let count: i64 = database
        .client
        .query_one(
            "SELECT count(*) FROM team_boards WHERE team_id=$1",
            &[&team],
        )
        .unwrap()
        .get(0);
    assert_eq!(count, 100);
}

#[test]
fn team_reads_filter_pages_members_requests_and_memberships() {
    let mut database = Database::new();
    let actor = database.named_account("Actor", "owner", true);
    let bob = database.named_account("Bob", "member", true);
    let outsider = database.named_account("Outsider", "member", true);
    let alpha = Uuid::new_v4();
    let beta = Uuid::new_v4();
    let deleted = Uuid::new_v4();
    database
        .client
        .execute(
            "INSERT INTO teams(id,name) VALUES($1,'Alpha'),($2,'Beta'),($3,'Deleted')",
            &[&alpha, &beta, &deleted],
        )
        .unwrap();
    database
        .client
        .execute(
            "INSERT INTO team_members(team_id,account_id,is_owner) VALUES
             ($1,$2,true),($1,$3,false),($4,$5,true)",
            &[&alpha, &actor, &bob, &beta, &outsider],
        )
        .unwrap();
    let board = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO boards(id) VALUES($1)", &[&board])
        .unwrap();
    database
        .client
        .execute(
            "INSERT INTO team_boards(team_id,board_id) VALUES($1,$2)",
            &[&alpha, &board],
        )
        .unwrap();
    let pending = Uuid::new_v4();
    let rejected = Uuid::new_v4();
    database
        .client
        .execute(
            "INSERT INTO team_requests(id,team_id,account_id,state,resolved_by,resolved_at) VALUES
             ($1,$2,$3,'pending',NULL,NULL),
             ($4,$2,$3,'rejected',$5,now())",
            &[&pending, &alpha, &outsider, &rejected, &actor],
        )
        .unwrap();
    database
        .client
        .execute(
            "UPDATE teams SET deleted=true,deleted_at=now() WHERE id=$1",
            &[&deleted],
        )
        .unwrap();

    let page = teams::team_page(
        &mut database.client,
        &teams::TeamPageQuery {
            actor,
            deleted: false,
            target: None,
            search: "",
            offset: 0,
            take: 50,
        },
    )
    .unwrap();
    assert_eq!(page.total, 2);
    let names: Vec<&str> = page.teams.iter().map(|team| team.name.as_str()).collect();
    assert_eq!(names, ["Alpha", "Beta"]);
    assert!(page.teams[0].member && page.teams[0].owner);
    assert_eq!(page.teams[0].count, 2);
    assert!(!page.teams[1].member && !page.teams[1].owner);
    let target = teams::team_page(
        &mut database.client,
        &teams::TeamPageQuery {
            actor,
            deleted: false,
            target: Some(bob),
            search: "alp",
            offset: 0,
            take: 50,
        },
    )
    .unwrap();
    assert_eq!(target.total, 1);
    assert_eq!(target.teams[0].id, alpha);
    let deleted_page = teams::team_page(
        &mut database.client,
        &teams::TeamPageQuery {
            actor,
            deleted: true,
            target: None,
            search: "",
            offset: 0,
            take: 50,
        },
    )
    .unwrap();
    assert_eq!(deleted_page.total, 1);
    assert!(deleted_page.teams[0].deleted);

    let members = teams::team_members(&mut database.client, Some(alpha)).unwrap();
    let member_ids: Vec<Uuid> = members.iter().map(|member| member.id).collect();
    assert_eq!(member_ids, [actor, bob, outsider]);
    assert_eq!(members[0].owner, Some(true));
    assert_eq!(members[1].owner, Some(false));
    assert_eq!(members[2].owner, None);
    assert!(members[0].joined_at.is_some());

    let head = teams::team_detail_head(&mut database.client, actor, alpha, false)
        .unwrap()
        .unwrap();
    assert_eq!(head.team.id, alpha);
    assert_eq!(head.deleted_at, None);
    assert_eq!(
        teams::team_detail_head(&mut database.client, actor, deleted, false).unwrap(),
        None
    );
    assert!(
        teams::team_detail_head(&mut database.client, actor, deleted, true)
            .unwrap()
            .unwrap()
            .deleted_at
            .is_some()
    );

    let requests = teams::team_requests(&mut database.client, alpha, true, actor).unwrap();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.id)
            .collect::<Vec<_>>(),
        [pending, rejected]
    );
    assert_eq!(requests[1].resolved_by, Some(actor));
    assert!(requests[1].resolved_at.is_some());
    let own = teams::team_requests(&mut database.client, alpha, false, outsider).unwrap();
    assert_eq!(own.len(), 2);
    let none = teams::team_requests(&mut database.client, alpha, false, actor).unwrap();
    assert!(none.is_empty());
    assert_eq!(
        teams::team_request_status(&mut database.client, alpha, outsider)
            .unwrap()
            .as_deref(),
        Some("pending")
    );
    assert_eq!(
        teams::team_request_status(&mut database.client, alpha, bob).unwrap(),
        None
    );
    assert_eq!(
        teams::team_board_ids(&mut database.client, alpha).unwrap(),
        vec![board]
    );
    let memberships = teams::account_team_memberships(&mut database.client, actor).unwrap();
    assert_eq!(memberships.len(), 1);
    assert_eq!(memberships[0].name, "Alpha");
    assert!(memberships[0].is_owner);
    assert_eq!(memberships[0].board_count, 1);
}
