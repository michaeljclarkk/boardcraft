//! The people directory. Listing never changes an account; writes stay with the
//! account and board rules that already own them.
use crate::{Error, Role, unavailable};
use postgres::GenericClient;
use uuid::Uuid;

/// One search returns at most this many people. The directory is a local
/// workspace list, not a paged remote API.
pub const DIRECTORY_LIMIT: i64 = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSummary {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub role: Role,
    pub active: bool,
    pub teams: Vec<String>,
}

/// Blank input lists everyone; otherwise a case-insensitive substring of the
/// username or email matches. The search text is data, never SQL.
pub fn search(db: &mut impl GenericClient, query: &str) -> Result<Vec<UserSummary>, Error> {
    let query = query.trim();
    if query.encode_utf16().take(321).count() > 320 || query.contains('\0') {
        return Ok(Vec::new());
    }
    let rows = db
        .query(
            "SELECT a.id, a.username, a.email, a.role, a.active,
                    coalesce(array_agg(t.name ORDER BY lower(t.name), t.id)
                        FILTER (WHERE t.id IS NOT NULL), '{}')
             FROM accounts a
             LEFT JOIN team_members m ON m.account_id = a.id
             LEFT JOIN teams t ON t.id = m.team_id AND NOT t.deleted
             WHERE $1 = '' OR strpos(lower(a.username), lower($1)) > 0
                OR strpos(lower(a.email), lower($1)) > 0
             GROUP BY a.id
             ORDER BY lower(a.username), a.id
             LIMIT $2",
            &[&query, &DIRECTORY_LIMIT],
        )
        .map_err(unavailable("list users"))?;
    rows.into_iter()
        .map(|row| {
            let role = match row.get::<_, &str>(3) {
                "viewer" => Role::Viewer,
                "guest" => Role::Guest,
                "member" => Role::Member,
                "owner" => Role::Owner,
                _ => return Err(unavailable("list users")(())),
            };
            Ok(UserSummary {
                id: row.get(0),
                username: row.get(1),
                email: row.get(2),
                role,
                active: row.get(4),
                teams: row.get(5),
            })
        })
        .collect()
}

pub const CONFLICT: &str =
    "CONFLICT: This account changed. Reload the user list before editing again.";

pub struct UserEdit<'a> {
    pub id: Option<Uuid>,
    pub revision: i32,
    pub username: &'a str,
    pub email: &'a str,
    pub role: &'a str,
    pub active: bool,
    pub password: &'a str,
}

pub fn save(
    db: &mut postgres::Transaction<'_>,
    actor: &crate::Account,
    edit: UserEdit<'_>,
) -> Result<Uuid, &'static str> {
    if actor.role != Role::Owner {
        return Err("ACCESS: Only administrators can manage users.");
    }
    let UserEdit {
        id,
        revision,
        username,
        email,
        role,
        active,
        password,
    } = edit;
    let username = username.trim();
    let email = email.trim();
    if username.is_empty()
        || username.encode_utf16().count() > 160
        || email.encode_utf16().count() > 320
        || password.encode_utf16().count() > 1024
        || id.is_none() && password.is_empty()
        || !matches!(role, "owner" | "member" | "viewer" | "guest")
        || username.contains('\0')
        || email.contains('\0')
    {
        return Err(
            "Enter a username (up to 160 characters), an optional email (up to 320) and a non-empty password for a new user (up to 1024).",
        );
    }
    if id == Some(actor.id) && (!active || role != "owner") {
        return Err("Another administrator must change your role or disable your account.");
    }
    let fail = |_: postgres::Error| "Could not save user. Retry.";
    let key = id.unwrap_or_else(Uuid::new_v4);
    if let Some(id) = id {
        if db
            .query_opt(
                "SELECT 1 FROM accounts WHERE id=$1 AND revision=$2 FOR UPDATE",
                &[&id, &revision],
            )
            .map_err(fail)?
            .is_none()
        {
            return Err(CONFLICT);
        }
    } else if revision != 0 {
        return Err(CONFLICT);
    }
    if db.query_opt("SELECT 1 FROM accounts WHERE id<>$1 AND (lower(username) IN (lower($2),lower($3)) OR (email<>'' AND lower(email) IN (lower($2),lower($3)))) LIMIT 1",&[&key,&username,&email]).map_err(fail)?.is_some(){
        return Err("That username or email is already in use.")
    }
    if id.is_none() {
        db.execute(
            "INSERT INTO accounts(id,username,email,role,active) VALUES ($1,$2,$3,$4,$5)",
            &[&key, &username, &email, &role, &active],
        )
        .map_err(fail)?;
    } else {
        db.execute("UPDATE accounts SET username=$2,email=$3,role=$4,active=$5,revision=revision+1 WHERE id=$1",&[&key,&username,&email,&role,&active]).map_err(fail)?;
    }
    if !password.is_empty() {
        let (salt, verifier) =
            crate::hash_password(password).map_err(|_| "Could not set password. Retry.")?;
        db.execute("UPDATE accounts SET password_salt=$2,password_verifier=$3,must_change_password=false,reset_requested=false WHERE id=$1",&[&key,&&salt[..],&&verifier[..]]).map_err(fail)?;
    }
    if id.is_some() && (!active || !password.is_empty()) {
        db.execute("DELETE FROM account_sessions WHERE account_id=$1", &[&key])
            .map_err(fail)?;
    }
    Ok(key)
}
