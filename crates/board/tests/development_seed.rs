mod support;

use boardcraft_board::development;
use uuid::Uuid;

#[test]
fn seed_workspace_lookup_and_creation_are_idempotent() {
    let mut database = support::Database::new();
    let owner = database.account("owner");
    assert_eq!(
        development::find_active_workspace_named(&mut database.client, "Review").unwrap(),
        None
    );
    let id = Uuid::new_v4();
    development::create_closed_workspace(&mut database.client, id, owner, "Review").unwrap();
    assert_eq!(
        development::find_active_workspace_named(&mut database.client, "Review").unwrap(),
        Some(id)
    );
    let row = database
        .client
        .query_one(
            "SELECT position,active,is_open,access_revision,creator_id
             FROM workspaces WHERE id=$1",
            &[&id],
        )
        .unwrap();
    assert_eq!(row.get::<_, i32>(0), 0);
    assert!(row.get::<_, bool>(1));
    assert!(!row.get::<_, bool>(2));
    assert_eq!(row.get::<_, i32>(3), 0);
    assert_eq!(row.get::<_, Uuid>(4), owner);

    database
        .client
        .execute("UPDATE workspaces SET active=false WHERE id=$1", &[&id])
        .unwrap();
    assert_eq!(
        development::find_active_workspace_named(&mut database.client, "Review").unwrap(),
        None,
        "an inactive workspace is not recovered"
    );
}

#[test]
fn seed_board_lookup_and_policy_attach_are_idempotent() {
    let mut database = support::Database::new();
    let owner = database.account("owner");
    let workspace = Uuid::new_v4();
    let other_workspace = Uuid::new_v4();
    database
        .client
        .execute(
            "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
             VALUES($1,$2,'Review',0,true,false),($3,$2,'Other',1,true,false)",
            &[&workspace, &owner, &other_workspace],
        )
        .unwrap();
    let board = Uuid::new_v4();
    assert!(!development::board_exists(&mut database.client, board).unwrap());
    database
        .client
        .execute("INSERT INTO boards(id) VALUES($1)", &[&board])
        .unwrap();
    assert!(development::board_exists(&mut database.client, board).unwrap());
    assert_eq!(
        development::board_policy_for(&mut database.client, board).unwrap(),
        None
    );
    assert_eq!(
        development::active_board_named_in_workspace(&mut database.client, workspace, "Review")
            .unwrap(),
        None
    );

    assert!(
        development::attach_board_policy(&mut database.client, board, workspace, "Review", owner)
            .unwrap()
    );
    assert!(
        !development::attach_board_policy(&mut database.client, board, workspace, "Review", owner)
            .unwrap(),
        "attaching the same board again keeps the accepted policy"
    );
    let row = database
        .client
        .query_one(
            "SELECT workspace_id,name,position,kind,creator_id,active
             FROM board_policies WHERE board_id=$1",
            &[&board],
        )
        .unwrap();
    assert_eq!(row.get::<_, Uuid>(0), workspace);
    assert_eq!(row.get::<_, String>(1), "Review");
    assert_eq!(row.get::<_, i32>(2), 0);
    assert_eq!(row.get::<_, String>(3), "private");
    assert_eq!(row.get::<_, Uuid>(4), owner);
    assert!(row.get::<_, bool>(5));
    assert_eq!(
        development::board_policy_for(&mut database.client, board).unwrap(),
        Some(board)
    );
    assert_eq!(
        development::active_board_named_in_workspace(&mut database.client, workspace, "Review")
            .unwrap(),
        Some(board)
    );

    let second = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO boards(id) VALUES($1)", &[&second])
        .unwrap();
    assert!(
        development::attach_board_policy(&mut database.client, second, workspace, "Second", owner)
            .unwrap()
    );
    let position: i32 = database
        .client
        .query_one(
            "SELECT position FROM board_policies WHERE board_id=$1",
            &[&second],
        )
        .unwrap()
        .get(0);
    assert_eq!(position, 1);
    assert!(
        !development::attach_board_policy(
            &mut database.client,
            board,
            other_workspace,
            "Moved",
            owner
        )
        .unwrap(),
        "a board identity keeps its existing policy"
    );
    let attached: Uuid = database
        .client
        .query_one(
            "SELECT workspace_id FROM board_policies WHERE board_id=$1",
            &[&board],
        )
        .unwrap()
        .get(0);
    assert_eq!(attached, workspace);
    database
        .client
        .execute(
            "UPDATE board_policies SET active=false WHERE board_id=$1",
            &[&second],
        )
        .unwrap();
    assert_eq!(
        development::active_board_named_in_workspace(&mut database.client, workspace, "Second")
            .unwrap(),
        None
    );
}

#[test]
fn seed_policy_attach_rolls_back_with_the_callers_transaction() {
    let mut database = support::Database::new();
    let owner = database.account("owner");
    let workspace = Uuid::new_v4();
    database
        .client
        .execute(
            "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
             VALUES($1,$2,'Review',0,true,false)",
            &[&workspace, &owner],
        )
        .unwrap();
    let board = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO boards(id) VALUES($1)", &[&board])
        .unwrap();
    let mut tx = database.client.transaction().unwrap();
    assert!(development::attach_board_policy(&mut tx, board, workspace, "Review", owner).unwrap());
    tx.rollback().unwrap();
    assert_eq!(
        development::board_policy_for(&mut database.client, board).unwrap(),
        None
    );
}
