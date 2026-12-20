//! Account directory persistence: credentials' reset marker, sessions,
//! notification preference defaults and the admin directory projections.
//!
//! The caller owns authorization, request parsing and the wire records. These
//! operations own the stored account rows and optimistic revisions inside the
//! caller's transaction.

use postgres::{GenericClient, Transaction};
use uuid::Uuid;

/// One person eligible to appear in a workspace sharing list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryPerson {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub role: String,
    pub title: String,
}

/// One account row in the administrator user directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedUserRecord {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub role: String,
    pub active: bool,
    pub revision: i32,
    pub needs_password: bool,
    pub reset_requested: bool,
    pub session_count: usize,
}

/// The accepted page of the administrator user directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserListing {
    pub total: usize,
    pub active_admins: usize,
    pub users: Vec<ManagedUserRecord>,
}

/// The sign-in state of one inspected account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectUser {
    pub username: String,
    pub role: String,
    pub active: bool,
    pub can_sign_in: bool,
}

/// Mark matching active password accounts as requesting a password reset.
///
/// Repeating the request leaves the already-marked account unchanged.
pub fn request_password_reset(
    db: &mut impl GenericClient,
    login: &str,
) -> Result<u64, postgres::Error> {
    db.execute(
        "UPDATE accounts SET reset_requested=true,revision=revision+1 WHERE active AND password_verifier IS NOT NULL AND NOT reset_requested AND (lower(username)=lower($1) OR lower(email)=lower($1))",
        &[&login],
    )
}

/// Give a newly created account its notification preference defaults.
pub fn create_notification_preferences(
    db: &mut impl GenericClient,
    account: Uuid,
) -> Result<u64, postgres::Error> {
    db.execute(
        "INSERT INTO account_notification_preferences
            (account_id,email,mentions,assignments,replies,reactions,automations,push_enabled)
            SELECT a.id,a.email,d.mentions,d.assignments,d.replies,d.reactions,d.automations,d.push_enabled
            FROM accounts a CROSS JOIN account_defaults d WHERE a.id=$1",
        &[&account],
    )
}

/// End every session for an account at the expected account revision.
///
/// Returns None when the account changed or no longer exists. The caller
/// keeps the authorization and confirmation checks around this operation.
pub fn end_sessions(
    tx: &mut Transaction<'_>,
    account: Uuid,
    expected_revision: i32,
) -> Result<Option<usize>, postgres::Error> {
    if tx
        .query_opt(
            "SELECT 1 FROM accounts WHERE id=$1 AND revision=$2 FOR UPDATE",
            &[&account, &expected_revision],
        )?
        .is_none()
    {
        return Ok(None);
    }
    Ok(Some(tx.execute(
        "DELETE FROM account_sessions WHERE account_id=$1",
        &[&account],
    )? as usize))
}

/// Delete an account at the expected account revision.
///
/// Returns false when the account changed or was already deleted. Sessions,
/// notification preferences, team memberships and pending requests cascade
/// through their account foreign keys. The caller coordinates team revision
/// bumps and board-owned workspace memberships around the same transaction.
pub fn delete_user(
    tx: &mut Transaction<'_>,
    account: Uuid,
    expected_revision: i32,
) -> Result<bool, postgres::Error> {
    Ok(tx.execute(
        "DELETE FROM accounts WHERE id=$1 AND revision=$2",
        &[&account, &expected_revision],
    )? == 1)
}

/// Read one bounded page of the administrator user directory.
///
/// The filter is a case-insensitive substring of username or email together
/// with an optional exact role; an out-of-range offset clamps to the last
/// page as the directory always has.
pub fn user_listing(
    db: &mut impl GenericClient,
    search: &str,
    role: &str,
    offset: usize,
) -> Result<UserListing, postgres::Error> {
    let text = search.trim();
    let args: &[&(dyn postgres::types::ToSql + Sync)] = &[&text, &role];
    let filter = "FROM accounts WHERE ($2='' OR role=$2) AND (strpos(lower(username),lower($1))>0 OR strpos(lower(email),lower($1))>0)";
    let total = db
        .query_one(&format!("SELECT count(*) {filter}"), args)?
        .get::<_, i64>(0) as usize;
    let active_admins = db
        .query_one(
            "SELECT count(*) FROM accounts WHERE active AND role='owner' AND password_verifier IS NOT NULL",
            &[],
        )?
        .get::<_, i64>(0) as usize;
    let offset = offset.min(total.saturating_sub(1) / 50 * 50) as i64;
    let users = db
        .query(
            &format!(
                "SELECT id,username,email,role,active,revision,password_verifier IS NULL,reset_requested,(SELECT count(*) FROM account_sessions s WHERE s.account_id=accounts.id) {filter} ORDER BY lower(username),id LIMIT 50 OFFSET $3"
            ),
            &[&text, &role, &offset],
        )?
        .into_iter()
        .map(|row| ManagedUserRecord {
            id: row.get(0),
            username: row.get(1),
            email: row.get(2),
            role: row.get(3),
            active: row.get(4),
            revision: row.get(5),
            needs_password: row.get(6),
            reset_requested: row.get(7),
            session_count: row.get::<_, i64>(8) as usize,
        })
        .collect();
    Ok(UserListing {
        total,
        active_admins,
        users,
    })
}

/// The account fields shown when an administrator inspects one person.
pub fn inspect_user(
    db: &mut impl GenericClient,
    account: Uuid,
) -> Result<Option<InspectUser>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT username,role,active,password_verifier IS NOT NULL FROM accounts WHERE id=$1",
            &[&account],
        )?
        .map(|row| InspectUser {
            username: row.get(0),
            role: row.get(1),
            active: row.get(2),
            can_sign_in: row.get(3),
        }))
}

/// The active non-guest people offered in a workspace's sharing panel.
pub fn workspace_people(
    db: &mut impl GenericClient,
    manager: bool,
    creator: Uuid,
    members: &[Uuid],
) -> Result<Vec<DirectoryPerson>, postgres::Error> {
    let members = members.to_vec();
    Ok(db
        .query(
            "SELECT a.id,a.username,a.email,a.role,coalesce(p.title,'') FROM accounts a LEFT JOIN personal_profiles p ON p.account_id=a.id WHERE a.active AND a.role!='guest' AND ($1 OR a.id=$2 OR a.id=ANY($3)) ORDER BY lower(a.username),a.id",
            &[&manager, &creator, &members],
        )?
        .into_iter()
        .map(|row| DirectoryPerson {
            id: row.get(0),
            username: row.get(1),
            email: row.get(2),
            role: row.get(3),
            title: row.get(4),
        })
        .collect())
}
