mod support;

use boardcraft_board::workspaces::{self, WorkspaceState};
use uuid::Uuid;

#[test]
fn workspace_create_retry_recovers_the_creators_row_without_overwriting_it() {
    let mut database = support::Database::new();
    let owner = database.account("owner");
    let other = database.account("owner");
    let id = Uuid::new_v4();

    let mut tx = database.client.transaction().unwrap();
    let created = workspaces::create_workspace(&mut tx, id, owner, "Planning", Some(3))
        .unwrap()
        .unwrap();
    assert_eq!(created.id, id);
    assert_eq!(created.name, "Planning");
    assert_eq!(created.revision, 1);
    assert!(created.active && created.open && !created.archived);
    let retried = workspaces::create_workspace(&mut tx, id, owner, "Overwrite", Some(9))
        .unwrap()
        .unwrap();
    assert_eq!(retried, created, "retry returns the accepted row");
    tx.commit().unwrap();

    let row = database
        .client
        .query_one(
            "SELECT name,position,creator_id FROM workspaces WHERE id=$1",
            &[&id],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Planning");
    assert_eq!(row.get::<_, i32>(1), 3);
    assert_eq!(row.get::<_, Uuid>(2), owner);

    let mut tx = database.client.transaction().unwrap();
    assert!(
        workspaces::create_workspace(&mut tx, id, other, "Hijack", Some(0))
            .unwrap()
            .is_none(),
        "a different creator cannot recover somebody else's workspace"
    );
    tx.commit().unwrap();
    let name: String = database
        .client
        .query_one("SELECT name FROM workspaces WHERE id=$1", &[&id])
        .unwrap()
        .get(0);
    assert_eq!(name, "Planning");

    let default_position = Uuid::new_v4();
    let mut tx = database.client.transaction().unwrap();
    workspaces::create_workspace(&mut tx, default_position, owner, "Default", None)
        .unwrap()
        .unwrap();
    tx.commit().unwrap();
    let position: i32 = database
        .client
        .query_one(
            "SELECT position FROM workspaces WHERE id=$1",
            &[&default_position],
        )
        .unwrap()
        .get(0);
    assert_eq!(position, 0);
}

#[test]
fn workspace_revision_conflicts_and_lifecycle_transitions_leave_accepted_rows_intact() {
    let mut database = support::Database::new();
    let owner = database.account("owner");
    let id = Uuid::new_v4();
    let mut tx = database.client.transaction().unwrap();
    let created = workspaces::create_workspace(&mut tx, id, owner, "Planning", None)
        .unwrap()
        .unwrap();

    let stale =
        workspaces::rename_workspace(&mut tx, id, created.revision + 1, "Stale", None).unwrap();
    assert!(stale.is_none());
    let renamed = workspaces::rename_workspace(&mut tx, id, created.revision, "Delivery", Some(5))
        .unwrap()
        .unwrap();
    assert_eq!(renamed.name, "Delivery");
    assert_eq!(renamed.revision, 2);
    assert_eq!(renamed.position, 5);

    let saved = workspaces::rename_workspace(&mut tx, id, 2, "Launch", None)
        .unwrap()
        .unwrap();
    assert_eq!(saved.name, "Launch");
    assert_eq!(saved.revision, 3);
    assert_eq!(saved.position, 5, "saving without a position keeps it");

    assert!(
        workspaces::set_workspace_state(&mut tx, id, 2, WorkspaceState::Archived)
            .unwrap()
            .is_none()
    );
    let archived = workspaces::set_workspace_state(&mut tx, id, 3, WorkspaceState::Archived)
        .unwrap()
        .unwrap();
    assert!(!archived.active && archived.archived && archived.open);
    assert_eq!(archived.revision, 4);

    assert!(
        workspaces::rename_workspace(&mut tx, id, 4, "No move", None)
            .unwrap()
            .is_none(),
        "an archived workspace only accepts a save that also moves it"
    );
    let moved = workspaces::rename_workspace(&mut tx, id, 4, "Moved", Some(7))
        .unwrap()
        .unwrap();
    assert_eq!(moved.name, "Moved");
    assert_eq!(moved.revision, 5);
    assert_eq!(moved.position, 7);

    let deleted = workspaces::set_workspace_state(&mut tx, id, 5, WorkspaceState::Deleted)
        .unwrap()
        .unwrap();
    assert!(!deleted.active && !deleted.archived && deleted.open);
    assert_eq!(deleted.revision, 6);
    let restored = workspaces::set_workspace_state(&mut tx, id, 6, WorkspaceState::Active)
        .unwrap()
        .unwrap();
    assert!(restored.active && !restored.archived && restored.open);
    assert_eq!(restored.revision, 7);
    tx.commit().unwrap();
}

#[test]
fn workspace_membership_and_open_changes_are_idempotent_and_advance_the_revision() {
    let mut database = support::Database::new();
    let owner = database.account("owner");
    let member = database.account("member");
    let other = database.account("member");
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();

    let mut tx = database.client.transaction().unwrap();
    workspaces::create_workspace(&mut tx, first, owner, "First", None)
        .unwrap()
        .unwrap();
    workspaces::create_workspace(&mut tx, second, owner, "Second", None)
        .unwrap()
        .unwrap();
    assert!(workspaces::set_workspace_member(&mut tx, first, member, true).unwrap());
    assert!(
        !workspaces::set_workspace_member(&mut tx, first, member, true).unwrap(),
        "joining twice is a no-op"
    );
    assert!(workspaces::set_workspace_member(&mut tx, second, member, true).unwrap());
    assert!(workspaces::set_workspace_member(&mut tx, second, other, true).unwrap());
    assert_eq!(
        workspaces::set_workspace_open(&mut tx, first, false).unwrap(),
        2,
        "an accepted change advances the access revision"
    );
    let open: bool = tx
        .query_one("SELECT is_open FROM workspaces WHERE id=$1", &[&first])
        .unwrap()
        .get(0);
    assert!(!open);
    assert!(workspaces::set_workspace_member(&mut tx, first, member, false).unwrap());
    assert!(
        !workspaces::set_workspace_member(&mut tx, first, member, false).unwrap(),
        "leaving twice is a no-op"
    );
    assert!(!workspaces::set_workspace_member(&mut tx, first, other, false).unwrap());
    tx.commit().unwrap();

    let mut tx = database.client.transaction().unwrap();
    assert_eq!(
        workspaces::delete_account_memberships(&mut tx, member).unwrap(),
        1
    );
    tx.commit().unwrap();
    let remaining: Vec<Uuid> = database
        .client
        .query(
            "SELECT account_id FROM workspace_members WHERE workspace_id=$1 ORDER BY account_id",
            &[&second],
        )
        .unwrap()
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(remaining, vec![other]);
    let remaining_first: i64 = database
        .client
        .query_one(
            "SELECT count(*) FROM workspace_members WHERE workspace_id=$1",
            &[&first],
        )
        .unwrap()
        .get(0);
    assert_eq!(remaining_first, 0);
}

#[test]
fn workspace_writes_roll_back_with_the_callers_transaction() {
    let mut database = support::Database::new();
    let owner = database.account("owner");
    let member = database.account("member");
    let id = Uuid::new_v4();

    let mut tx = database.client.transaction().unwrap();
    let created = workspaces::create_workspace(&mut tx, id, owner, "Rollback", None)
        .unwrap()
        .unwrap();
    assert!(
        workspaces::rename_workspace(&mut tx, id, created.revision, "Reverted", Some(1))
            .unwrap()
            .is_some()
    );
    assert!(workspaces::set_workspace_member(&mut tx, id, member, true).unwrap());
    assert_eq!(
        workspaces::set_workspace_open(&mut tx, id, false).unwrap(),
        3
    );
    tx.rollback().unwrap();

    assert_eq!(
        database
            .client
            .query_one("SELECT count(*) FROM workspaces WHERE id=$1", &[&id])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    assert_eq!(
        database
            .client
            .query_one(
                "SELECT count(*) FROM workspace_members WHERE workspace_id=$1",
                &[&id],
            )
            .unwrap()
            .get::<_, i64>(0),
        0
    );
}
