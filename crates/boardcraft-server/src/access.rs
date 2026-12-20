use boardcraft_account::{Account, Error, Token};
use boardcraft_api::BoardSummary;
use boardcraft_board::BoardId;
use postgres::{Client, Transaction};

pub(super) fn migrate(db: &mut Client) -> Result<(), postgres::Error> {
    let mut tx = db.transaction()?;
    tx.batch_execute(
        "SELECT pg_advisory_xact_lock(hashtext('boardcraft.board.access.migrations'))",
    )?;
    // Existing deployments predate the ledger. Run the idempotent baseline
    // once, including its backfills, then never replay it on ordinary startup.
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS boardcraft_server_migrations(version integer PRIMARY KEY)",
    )?;
    if tx
        .query_opt(
            "SELECT 1 FROM boardcraft_server_migrations WHERE version=29",
            &[],
        )?
        .is_none()
    {
        if !tx
            .query_one("SELECT to_regclass('board_policies') IS NOT NULL", &[])?
            .get::<_, bool>(0)
        {
            tx.batch_execute(include_str!("../migrations/0001_private_board_access.sql"))?;
            tx.batch_execute(include_str!("../migrations/0002_navigation.sql"))?;
        }
        if !tx
            .query_one("SELECT to_regclass('board_favorites') IS NOT NULL", &[])?
            .get::<_, bool>(0)
        {
            tx.batch_execute(include_str!("../migrations/0003_home.sql"))?;
        }
        if !tx
            .query_one(
                "SELECT to_regclass('account_theme_preferences') IS NOT NULL",
                &[],
            )?
            .get::<_, bool>(0)
        {
            tx.batch_execute(include_str!("../migrations/0004_theme.sql"))?;
        }
        tx.batch_execute(include_str!("../migrations/0005_quick_search.sql"))?;
        tx.batch_execute(include_str!("../migrations/0006_personal_settings.sql"))?;
        tx.batch_execute(include_str!("../migrations/0007_my_work.sql"))?;
        tx.batch_execute(include_str!("../migrations/0008_workspace_details.sql"))?;
        tx.batch_execute(include_str!("../migrations/0009_global_search.sql"))?;
        tx.batch_execute(include_str!(
            "../migrations/0010_notification_deliveries.sql"
        ))?;
        tx.batch_execute(include_str!("../migrations/0011_scheduled_updates.sql"))?;
        tx.batch_execute(include_str!("../migrations/0012_pal_turns.sql"))?;
        tx.batch_execute(include_str!("../migrations/0013_board_state.sql"))?;
        tx.batch_execute(include_str!("../migrations/0014_workspace_chats.sql"))?;
        tx.batch_execute(include_str!(
            "../migrations/0015_scheduled_update_management.sql"
        ))?;
        tx.batch_execute(include_str!(
            "../migrations/0016_scheduled_update_files.sql"
        ))?;
        tx.batch_execute(
            "DO $$ BEGIN
             IF EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid='item_updates'::regclass
                        AND conname='item_updates_board_id_item_id_fkey' AND NOT condeferrable) THEN
                 ALTER TABLE item_updates ALTER CONSTRAINT item_updates_board_id_item_id_fkey DEFERRABLE;
             END IF;
             END $$",
        )?;
        tx.batch_execute(include_str!("../migrations/0017_team_boards.sql"))?;
        tx.batch_execute(include_str!("../migrations/0018_account_access.sql"))?;
        tx.batch_execute(include_str!("../migrations/0019_v2.sql"))?;
        tx.batch_execute(include_str!("../migrations/0020_legacy_approval.sql"))?;
        tx.batch_execute(include_str!("../migrations/0021_workspace_archive.sql"))?;
        tx.batch_execute(include_str!("../migrations/0022_team_dates.sql"))?;
        tx.batch_execute(include_str!("../migrations/0023_account_defaults.sql"))?;
        tx.batch_execute(include_str!("../migrations/0024_monday_people.sql"))?;
        tx.batch_execute(include_str!("../migrations/0025_notification_channels.sql"))?;
        tx.batch_execute(include_str!("../migrations/0026_pal_settings.sql"))?;
        tx.batch_execute(include_str!(
            "../migrations/0027_account_import_progress.sql"
        ))?;
        tx.batch_execute(include_str!("../migrations/0028_account_import_runs.sql"))?;
        tx.batch_execute(include_str!(
            "../migrations/0029_account_import_details.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_server_migrations VALUES (29)", &[])?;
    }
    tx.commit()
}

pub(super) fn bearer(req: &dyn crate::wire::WireRequest) -> Result<Token, u16> {
    let mut values = req
        .headers()
        .iter()
        .filter(|h| h.field.equiv("Authorization"));
    let (scheme, raw) = values
        .next()
        .and_then(|h| h.value.as_str().split_once(' '))
        .ok_or(401u16)?;
    if values.next().is_some() || !scheme.eq_ignore_ascii_case("Bearer") {
        return Err(401);
    }
    Token::from_encoded(raw).map_err(|_| 401)
}

#[derive(Clone)]
pub(super) enum Actor {
    Session(Token),
    PersonalKey(Vec<u8>),
    ReviewOwner,
}

impl Actor {
    pub(super) fn resolve(&self, tx: &mut Transaction<'_>) -> Result<Account, u16> {
        match self {
            Self::Session(token) => {
                boardcraft_account::resolve_on(tx, token).map_err(account_status)
            }
            Self::PersonalKey(digest) => crate::api_keys::resolve(tx, digest),
            Self::ReviewOwner => {
                tx.query_opt(
                    "SELECT 1 FROM accounts WHERE id=$1 AND active AND role='owner' FOR SHARE",
                    &[&crate::REVIEW_OWNER],
                )
                .map_err(|_| 503u16)?
                .ok_or(403u16)?;
                Ok(Account {
                    id: crate::REVIEW_OWNER,
                    role: boardcraft_account::Role::Owner,
                })
            }
        }
    }
}

pub(super) fn account_status(e: Error) -> u16 {
    match e {
        Error::Rejected => 401,
        Error::Unavailable => 503,
    }
}

// The target operation locks each row supplying access through commit. Listing
// needs only a statement snapshot and never acquires a durable grant.
pub(super) fn workspace_visible(lock: &str) -> String {
    format!("w.active AND {}", workspace_allowed(lock))
}
pub(super) fn workspace_allowed(lock: &str) -> String {
    format!(
        "CASE WHEN EXISTS (SELECT 1 FROM accounts adm WHERE adm.id=$1 AND adm.role='owner' AND adm.active) THEN true WHEN EXISTS (SELECT 1 FROM accounts guest WHERE guest.id=$1 AND guest.role='guest')
        THEN EXISTS (SELECT 1 FROM board_policies invited JOIN board_subscribers invitation ON invitation.board_id=invited.board_id
            WHERE invited.workspace_id=w.id AND invited.active AND invited.kind='shareable' AND invitation.account_id=$1 {lock})
        ELSE (w.is_open OR w.creator_id=$1 OR EXISTS (
        SELECT 1 FROM workspace_members WHERE workspace_id=w.id AND account_id=$1 {lock})) END"
    )
}

pub(super) fn board_visible(lock: &str) -> String {
    format!("b.active AND {}", board_allowed(lock))
}
pub(super) fn board_allowed(lock: &str) -> String {
    format!(
        "CASE WHEN EXISTS (SELECT 1 FROM accounts adm WHERE adm.id=$1 AND adm.role='owner' AND adm.active) THEN true WHEN EXISTS (SELECT 1 FROM accounts guest WHERE guest.id=$1 AND guest.role='guest')
        THEN b.kind='shareable' AND EXISTS (SELECT 1 FROM board_subscribers WHERE board_id=b.board_id AND account_id=$1 {lock})
        ELSE (b.kind='main' OR b.creator_id=$1 OR EXISTS (
        SELECT 1 FROM board_subscribers WHERE board_id=b.board_id AND account_id=$1 {lock})) END"
    )
}

pub(super) fn navigation_unavailable(_: postgres::Error) -> u16 {
    log::error!("list_visible_boards unavailable");
    503
}

pub(super) fn list_visible_boards(
    tx: &mut Transaction<'_>,
    account: Account,
) -> Result<Vec<BoardSummary>, u16> {
    let sql = format!(
        "WITH visible_workspaces AS (
        SELECT w.id FROM workspaces w WHERE {} ORDER BY w.position,w.name,w.id LIMIT 2000
    ) SELECT b.board_id,b.workspace_id,b.name FROM board_policies b
        JOIN visible_workspaces w ON w.id=b.workspace_id WHERE {}
        ORDER BY b.position,b.name,b.board_id LIMIT 2000",
        workspace_visible(""),
        board_visible("")
    );
    Ok(tx
        .query(&sql, &[&account.id])
        .map_err(navigation_unavailable)?
        .into_iter()
        .map(|row| BoardSummary {
            id: row.get(0),
            workspace_id: row.get(1),
            name: row.get(2),
        })
        .collect())
}

/// Suggestions search all visible Main boards, not just the navigation page.
/// Keep both visibility predicates identical to navigation and authorization.
pub(super) fn list_tag_source_boards(
    tx: &mut Transaction<'_>,
    account: &Account,
    target: BoardId,
) -> Result<Vec<uuid::Uuid>, u16> {
    let sql = format!(
        "SELECT b.board_id FROM board_policies b
         JOIN workspaces w ON w.id=b.workspace_id
         JOIN board_policies target ON target.board_id=$2
         WHERE {} AND {}
         AND (b.board_id=target.board_id OR (b.kind='main' AND target.kind='main'))
         ORDER BY b.board_id",
        board_visible(""),
        workspace_visible("")
    );
    Ok(tx
        .query(&sql, &[&account.id, &target.as_uuid()])
        .map_err(navigation_unavailable)?
        .into_iter()
        .map(|row| row.get(0))
        .collect())
}

#[derive(Clone, Copy)]
pub(super) enum Operation {
    ScopedRead,
    ScopedRename,
    SelectedRead,
    SelectedWrite,
    SelectedOwner,
}

/// Resolve only metadata requested by the loaded grid/configuration/cell.
/// Visibility stays identical to selected-board authorization, without a Main-only restriction.
pub(super) fn visible_connection_boards(
    tx: &mut Transaction<'_>,
    account_id: uuid::Uuid,
    board_ids: &[uuid::Uuid],
) -> Result<Vec<boardcraft_api::ConnectionBoardChoice>, u16> {
    connection_boards_with_grants(tx, account_id, board_ids, "")
}

pub(super) fn visible_mirror_boards(
    tx: &mut Transaction<'_>,
    account_id: uuid::Uuid,
    board_ids: &[uuid::Uuid],
) -> Result<Vec<boardcraft_api::ConnectionBoardChoice>, u16> {
    connection_boards_with_grants(tx, account_id, board_ids, "FOR SHARE")
}

fn connection_boards_with_grants(
    tx: &mut Transaction<'_>,
    account_id: uuid::Uuid,
    board_ids: &[uuid::Uuid],
    lock: &str,
) -> Result<Vec<boardcraft_api::ConnectionBoardChoice>, u16> {
    if board_ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT b.board_id,b.name,w.name FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id WHERE b.board_id=ANY($2) AND {} AND {} ORDER BY b.name,b.board_id {lock}",
        board_visible(lock),
        workspace_visible(lock)
    );
    Ok(tx
        .query(&sql, &[&account_id, &board_ids])
        .map_err(navigation_unavailable)?
        .into_iter()
        .map(|row| boardcraft_api::ConnectionBoardChoice::new(row.get(0), row.get(1), row.get(2)))
        .collect())
}

/// Search the full authorized catalog while materializing at most one 51-row page.
pub(super) fn connection_board_page(
    tx: &mut Transaction<'_>,
    account_id: uuid::Uuid,
    search: &str,
    offset: u32,
) -> Result<boardcraft_api::ConnectionBoardPage, u16> {
    let sql = format!(
        "SELECT b.board_id,b.name,w.name FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id WHERE {} AND {} AND strpos(lower(b.name),lower($2))>0 ORDER BY b.name,b.board_id LIMIT 51 OFFSET $3",
        board_visible(""),
        workspace_visible("")
    );
    let rows = tx
        .query(&sql, &[&account_id, &search, &i64::from(offset)])
        .map_err(navigation_unavailable)?;
    let has_more = rows.len() > 50;
    let items = rows
        .into_iter()
        .take(50)
        .map(|row| boardcraft_api::ConnectionBoardChoice::new(row.get(0), row.get(1), row.get(2)))
        .collect();
    Ok(boardcraft_api::ConnectionBoardPage::new(items, has_more))
}

/// Current board visibility for a recipient named by a durable notification.
/// This is the same Main/private rule as navigation and `authorize`, returned as
/// a boolean so a lost grant suppresses the notification instead of failing.
pub(super) fn can_read_board(
    tx: &mut Transaction<'_>,
    account_id: uuid::Uuid,
    board: BoardId,
) -> Result<bool, postgres::Error> {
    Ok(tx
        .query_opt(
            &format!(
                "SELECT 1 FROM board_policies b LEFT JOIN workspaces w ON w.id=b.workspace_id
             WHERE b.board_id=$2 AND {} AND (b.workspace_id IS NULL OR ({}))",
                board_visible(""),
                workspace_visible("")
            ),
            &[&account_id, &board.as_uuid()],
        )?
        .is_some())
}

/// Every active account that may read this board right now. A live board event
/// is delivered only to this set, so a reader that lost board access stops
/// receiving hints without waiting for a reconnect.
pub(super) fn board_audience(
    db: &mut Client,
    board: uuid::Uuid,
) -> Result<std::collections::HashSet<uuid::Uuid>, postgres::Error> {
    Ok(db
        .query(
            &format!(
                "SELECT a.id FROM accounts a JOIN board_policies b ON b.board_id=$1
             LEFT JOIN workspaces w ON w.id=b.workspace_id
             WHERE a.active AND {} AND (b.workspace_id IS NULL OR ({}))",
                board_visible("").replace("$1", "a.id"),
                workspace_visible("").replace("$1", "a.id")
            ),
            &[&board],
        )?
        .into_iter()
        .map(|row| row.get(0))
        .collect())
}

/// Which of these opaque session keys still belong to an active account.
/// Bounded by the number of open feeds.
pub(super) fn live_session_digests(
    db: &mut Client,
    digests: &[Vec<u8>],
) -> Result<std::collections::HashSet<Vec<u8>>, postgres::Error> {
    if digests.is_empty() {
        return Ok(std::collections::HashSet::new());
    }
    Ok(db
        .query(
            "SELECT s.token_digest FROM account_sessions s
             JOIN accounts a ON a.id=s.account_id
             WHERE a.active AND s.token_digest=ANY($1)",
            &[&digests],
        )?
        .into_iter()
        .map(|row| row.get(0))
        .collect())
}

pub(super) fn authorize(
    tx: &mut Transaction<'_>,
    account: &Account,
    board: BoardId,
    operation: Operation,
) -> Result<bool, u16> {
    let can_edit = !account.role.is_read_only();
    if matches!(operation, Operation::SelectedOwner)
        && account.role != boardcraft_account::Role::Owner
    {
        return Err(403);
    }
    if matches!(
        operation,
        Operation::ScopedRename | Operation::SelectedWrite
    ) && !can_edit
    {
        return Err(403);
    }
    let board = board.as_uuid();
    let unavailable = |_| {
        log::error!("authorize board={board} unavailable");
        503u16
    };
    let allow_legacy = matches!(operation, Operation::ScopedRead | Operation::ScopedRename);
    let sql = format!(
        "SELECT 1 FROM board_policies b WHERE b.board_id=$2 AND {}
        AND (($3 AND b.workspace_id IS NULL) OR EXISTS (SELECT 1 FROM workspaces w
             WHERE w.id=b.workspace_id AND {} FOR SHARE)) FOR SHARE",
        board_visible("FOR SHARE"),
        workspace_visible("FOR SHARE")
    );
    tx.query_opt(&sql, &[&account.id, &board, &allow_legacy])
        .map_err(unavailable)?
        .ok_or(403u16)?;
    Ok(can_edit)
}

/// Only explicit board people who still have current board/workspace visibility.
/// Do not expand this into the account-wide directory on Main/open boards.
pub(super) fn connection_people(
    tx: &mut Transaction<'_>,
    board: BoardId,
) -> Result<Vec<boardcraft_api::DirectoryUser>, u16> {
    let sql = format!(
        "SELECT a.id,a.username,a.email,a.role FROM accounts a
         JOIN board_policies b ON b.board_id=$1
         JOIN workspaces w ON w.id=b.workspace_id
         WHERE a.active AND (b.creator_id=a.id OR EXISTS (
             SELECT 1 FROM board_subscribers s WHERE s.board_id=b.board_id AND s.account_id=a.id))
         AND {} AND {} ORDER BY lower(a.username),a.id LIMIT 200",
        board_visible("").replace("$1", "a.id"),
        workspace_visible("").replace("$1", "a.id"),
    );
    Ok(tx
        .query(&sql, &[&board.as_uuid()])
        .map_err(navigation_unavailable)?
        .into_iter()
        .map(|row| boardcraft_api::DirectoryUser {
            id: row.get(0),
            username: row.get(1),
            email: row.get(2),
            role: row.get(3),
            active: true,
            teams: Vec::new(),
        })
        .collect())
}

pub(super) fn founding_owner(
    tx: &mut Transaction<'_>,
    board: uuid::Uuid,
    actor: uuid::Uuid,
) -> Result<(), postgres::Error> {
    boardcraft_board::organization::add_founding_owner(tx, board, actor)?;
    Ok(())
}
