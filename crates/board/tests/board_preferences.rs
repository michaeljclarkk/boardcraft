mod support;

use boardcraft_board::preferences;
use postgres::GenericClient;
use uuid::Uuid;

fn favorite_count(client: &mut impl GenericClient, account: Uuid, board: Uuid) -> i64 {
    client
        .query_one(
            "SELECT count(*) FROM board_favorites WHERE account_id=$1 AND board_id=$2",
            &[&account, &board],
        )
        .unwrap()
        .get(0)
}

fn visit_rows(client: &mut impl GenericClient, account: Uuid, board: Uuid) -> (i64, bool) {
    let row = client
        .query_one(
            "SELECT count(*), coalesce(bool_or(visited_at > now() - interval '5 minutes'), false)
             FROM board_visits WHERE account_id=$1 AND board_id=$2",
            &[&account, &board],
        )
        .unwrap();
    (row.get(0), row.get(1))
}

#[test]
fn favorite_toggle_inserts_once_and_removes_once() {
    let mut database = support::Database::new();
    let account = database.account("member");
    let other = database.account("member");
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
    assert!(
        preferences::set_board_favorite(&mut tx, account, board, true).unwrap(),
        "first favorite inserts"
    );
    assert!(
        !preferences::set_board_favorite(&mut tx, account, board, true).unwrap(),
        "repeated favorite is a no-op"
    );
    assert!(preferences::set_board_favorite(&mut tx, other, board, true).unwrap());
    assert!(preferences::set_board_favorite(&mut tx, account, other_board, true).unwrap());
    tx.commit().unwrap();
    assert_eq!(favorite_count(&mut database.client, account, board), 1);
    assert_eq!(favorite_count(&mut database.client, other, board), 1);
    assert_eq!(
        favorite_count(&mut database.client, account, other_board),
        1
    );

    let mut tx = database.client.transaction().unwrap();
    assert!(
        preferences::set_board_favorite(&mut tx, account, board, false).unwrap(),
        "first clear removes the row"
    );
    assert!(
        !preferences::set_board_favorite(&mut tx, account, board, false).unwrap(),
        "clearing an absent favorite is a no-op"
    );
    let _ = preferences::set_board_favorite(&mut tx, account, other_board, false).unwrap();
    tx.commit().unwrap();
    assert_eq!(favorite_count(&mut database.client, account, board), 0);
    assert_eq!(
        favorite_count(&mut database.client, account, other_board),
        0
    );
    assert_eq!(
        favorite_count(&mut database.client, other, board),
        1,
        "another account's favorite is untouched"
    );
}

#[test]
fn repeated_visit_refreshes_last_visited_instead_of_adding_a_row() {
    let mut database = support::Database::new();
    let account = database.account("member");
    let board = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO boards(id) VALUES($1)", &[&board])
        .unwrap();

    let mut tx = database.client.transaction().unwrap();
    preferences::record_board_visit(&mut tx, account, board).unwrap();
    tx.commit().unwrap();
    assert_eq!(visit_rows(&mut database.client, account, board), (1, true));

    database
        .client
        .execute(
            "UPDATE board_visits SET visited_at = now() - interval '1 hour'
             WHERE account_id=$1 AND board_id=$2",
            &[&account, &board],
        )
        .unwrap();
    assert_eq!(visit_rows(&mut database.client, account, board), (1, false));

    let mut tx = database.client.transaction().unwrap();
    preferences::record_board_visit(&mut tx, account, board).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        visit_rows(&mut database.client, account, board),
        (1, true),
        "the existing visit row is refreshed"
    );
}

#[test]
fn favorite_and_visit_writes_roll_back_with_the_callers_transaction() {
    let mut database = support::Database::new();
    let account = database.account("member");
    let board = Uuid::new_v4();
    database
        .client
        .execute("INSERT INTO boards(id) VALUES($1)", &[&board])
        .unwrap();

    let mut tx = database.client.transaction().unwrap();
    assert!(preferences::set_board_favorite(&mut tx, account, board, true).unwrap());
    preferences::record_board_visit(&mut tx, account, board).unwrap();
    assert_eq!(favorite_count(&mut tx, account, board), 1);
    assert_eq!(visit_rows(&mut tx, account, board), (1, true));
    tx.rollback().unwrap();

    assert_eq!(favorite_count(&mut database.client, account, board), 0);
    assert_eq!(visit_rows(&mut database.client, account, board), (0, false));
}
