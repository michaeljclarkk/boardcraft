mod support;

use boardcraft_board::organization;
use postgres::GenericClient;
use uuid::Uuid;

fn owner_count(client: &mut impl GenericClient, board: Uuid, account: Uuid) -> i64 {
    client
        .query_one(
            "SELECT count(*) FROM board_owners WHERE board_id=$1 AND account_id=$2",
            &[&board, &account],
        )
        .unwrap()
        .get(0)
}

#[test]
fn granting_board_ownership_inserts_once_and_reports_whether_it_changed() {
    let mut database = support::Database::new();
    let recipient = database.account("member");
    let peer = database.account("member");
    let board = Uuid::new_v4();
    let other_board = Uuid::new_v4();
    database
        .client
        .execute(
            "INSERT INTO boards(id) VALUES($1),($2)",
            &[&board, &other_board],
        )
        .unwrap();

    let mut tx = database.client.transaction().unwrap();
    assert!(organization::grant_board_owner(&mut tx, board, recipient).unwrap());
    assert!(
        !organization::grant_board_owner(&mut tx, board, recipient).unwrap(),
        "an existing ownership row is a no-op"
    );
    assert!(organization::grant_board_owner(&mut tx, board, peer).unwrap());
    assert!(organization::grant_board_owner(&mut tx, other_board, recipient).unwrap());
    tx.commit().unwrap();

    assert_eq!(owner_count(&mut database.client, board, recipient), 1);
    assert_eq!(owner_count(&mut database.client, board, peer), 1);
    assert_eq!(owner_count(&mut database.client, other_board, recipient), 1);
}

#[test]
fn ownership_grant_rolls_back_with_the_callers_transaction() {
    let mut database = support::Database::new();
    let recipient = database.account("member");
    let board = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO boards(id) VALUES($1)", &[&board])
        .unwrap();

    let mut tx = database.client.transaction().unwrap();
    assert!(organization::grant_board_owner(&mut tx, board, recipient).unwrap());
    assert_eq!(owner_count(&mut tx, board, recipient), 1);
    tx.rollback().unwrap();
    assert_eq!(owner_count(&mut database.client, board, recipient), 0);
}
