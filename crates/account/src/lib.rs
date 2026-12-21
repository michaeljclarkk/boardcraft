//! Blocking operations for a trusted local caller.
pub mod api_keys;
pub mod directory;
pub mod profile;
pub mod search_history;
pub mod search_profile;
pub mod settings;
pub mod teams;
pub mod theme;
pub mod users;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use postgres::{Config, NoTls};
use ring::{
    digest, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::{fmt, num::NonZeroU32};
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Rejected,
    Unavailable,
}

pub(crate) fn unavailable<E>(operation: &'static str) -> impl FnOnce(E) -> Error {
    move |_| {
        // Database diagnostics can include parameter/row values.
        log::error!("account {operation} unavailable");
        Error::Unavailable
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Owner,
    Viewer,
    Guest,
    Member,
}

impl Role {
    pub(crate) fn from_database(raw: &str) -> Option<Self> {
        match raw {
            "owner" => Some(Self::Owner),
            "member" => Some(Self::Member),
            "viewer" => Some(Self::Viewer),
            "guest" => Some(Self::Guest),
            _ => None,
        }
    }

    /// A role restriction, not an authorization check for any particular board.
    pub fn is_read_only(self) -> bool {
        matches!(self, Self::Viewer | Self::Guest)
    }

    /// The value the catalogue stores and the directory returns.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Member => "member",
            Self::Viewer => "viewer",
            Self::Guest => "guest",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Account {
    pub id: Uuid,
    pub role: Role,
}

#[derive(Clone)]
pub struct Token(String);

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token([redacted])")
    }
}

impl Token {
    /// Decode the caller's in-memory representation on reconnect. Only `resolve` authenticates it.
    pub fn from_encoded(raw: &str) -> Result<Self, Error> {
        if raw.len() != 43 || URL_SAFE_NO_PAD.decode_slice(raw, &mut [0; 32]).is_err() {
            return Err(Error::Rejected);
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn encoded(&self) -> &str {
        &self.0
    }

    fn issue() -> Result<Self, Error> {
        let mut bytes = [0; 32];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(unavailable("issue"))?;
        Ok(Self(URL_SAFE_NO_PAD.encode(bytes)))
    }

    fn digest(&self) -> digest::Digest {
        digest::digest(&digest::SHA256, self.0.as_bytes())
    }

    /// The same opaque session key `account_sessions` stores. A host that
    /// keeps a long-lived reader can revalidate it without keeping the token.
    pub fn digest_bytes(&self) -> Vec<u8> {
        self.digest().as_ref().to_vec()
    }
}

pub fn migrate(config: &Config) -> Result<(), Error> {
    let mut db = config.connect(NoTls).map_err(unavailable("migrate"))?;
    let mut tx = db.transaction().map_err(unavailable("migrate"))?;
    tx.batch_execute(
        "SELECT pg_advisory_xact_lock(hashtext('boardcraft.account.migrations'));
        CREATE TABLE IF NOT EXISTS boardcraft_account_migrations(version integer PRIMARY KEY)",
    )
    .map_err(unavailable("migrate"))?;
    if tx
        .query_opt(
            "SELECT 1 FROM boardcraft_account_migrations WHERE version=5",
            &[],
        )
        .map_err(unavailable("migrate"))?
        .is_none()
    {
        tx.batch_execute(concat!(
            include_str!("../migrations/0001_account_session.sql"),
            "\n",
            include_str!("../migrations/0002_owner.sql"),
            "\n",
            include_str!("../migrations/0003_teams.sql"),
            "\n",
            include_str!("../migrations/0004_directory.sql"),
            "\n",
            include_str!("../migrations/0005_initial_password.sql")
        ))
        .map_err(unavailable("migrate"))?;
        tx.execute("INSERT INTO boardcraft_account_migrations VALUES (5)", &[])
            .map_err(unavailable("migrate"))?;
    }
    tx.commit().map_err(unavailable("migrate"))
}

fn identifier(raw: &str) -> Result<&str, Error> {
    if raw.encode_utf16().take(321).count() > 320 || raw.trim().is_empty() || raw.contains('\0') {
        Err(Error::Rejected)
    } else {
        Ok(raw.trim())
    }
}

pub(crate) fn hash_password(password: &str) -> Result<([u8; 16], [u8; 32]), Error> {
    let mut salt = [0u8; 16];
    SystemRandom::new()
        .fill(&mut salt)
        .map_err(unavailable("ensure owner"))?;
    let mut verifier = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        &salt,
        password.as_bytes(),
        &mut verifier,
    );
    Ok((salt, verifier))
}

/// Only called inside the server's locked, first-install transaction.
pub fn create_initial_owner(
    tx: &mut postgres::Transaction<'_>,
    name: &str,
    email: &str,
    password: &str,
    session: &Token,
) -> Result<Uuid, Error> {
    let (salt, verifier) = hash_password(password)?;
    let id = Uuid::new_v4();
    tx.execute(
        "INSERT INTO accounts(id,username,email,role,active,password_salt,password_verifier,must_change_password)
        VALUES ($1,$2,$3,'owner',true,$4,$5,false)",
        &[&id, &identifier(name)?, &identifier(email)?, &&salt[..], &&verifier[..]],
    )
    .map_err(unavailable("create initial owner"))?;
    tx.execute(
        "INSERT INTO account_sessions(account_id,token_digest) VALUES ($1,$2)",
        &[&id, &session.digest().as_ref()],
    )
    .map_err(unavailable("start owner session"))?;
    Ok(id)
}

/// Local operator recovery never creates or reactivates an account.
pub fn reset_owner(
    tx: &mut postgres::Transaction<'_>,
    login: &str,
    password: &str,
) -> Result<(), Error> {
    let (salt, verifier) = hash_password(password)?;
    let row = tx
        .query_opt(
            "UPDATE accounts SET password_salt=$2,password_verifier=$3,
        must_change_password=true,reset_requested=false,revision=revision+1 WHERE active AND role='owner'
        AND lower(username)=lower($1) RETURNING id",
            &[&identifier(login)?, &&salt[..], &&verifier[..]],
        )
        .map_err(unavailable("reset owner"))?
        .ok_or(Error::Rejected)?;
    tx.execute(
        "DELETE FROM account_sessions WHERE account_id=$1",
        &[&row.get::<_, Uuid>(0)],
    )
    .map_err(unavailable("end owner sessions"))?;
    Ok(())
}

pub fn sign_in(config: &Config, login: &str, password: &str) -> Result<Token, Error> {
    sign_in_with_replacement(config, login, password, None)?.ok_or(Error::Rejected)
}

/// None indicates a verified temporary password. No session exists until
/// the user chooses a replacement in the same transaction as token issuance.
pub fn sign_in_with_replacement(
    config: &Config,
    login: &str,
    password: &str,
    replacement: Option<&str>,
) -> Result<Option<Token>, Error> {
    let login = identifier(login)?;
    if password.is_empty() || password.encode_utf16().take(1025).count() > 1024 {
        return Err(Error::Rejected);
    }
    let mut db = config.connect(NoTls).map_err(unavailable("sign-in"))?;
    let mut tx = db.transaction().map_err(unavailable("sign-in"))?;
    // Hold the account stable through commit. Reject ambiguous cross-column matches.
    let rows = tx
        .query(
            "SELECT id, active, password_salt, password_verifier, must_change_password FROM accounts
        WHERE lower(username) = lower($1) OR lower(email) = lower($1) LIMIT 2 FOR UPDATE",
            &[&login],
        )
        .map_err(unavailable("sign-in"))?;
    let credentials = match rows.as_slice() {
        [row] if row.get::<_, bool>(1) => row
            .get::<_, Option<&[u8]>>(2)
            .zip(row.get::<_, Option<&[u8]>>(3))
            .map(|(salt, hash)| (row.get::<_, Uuid>(0), salt, hash)),
        _ => None,
    };
    // Perform the same password work for an unknown, disabled or passwordless login.
    let (salt, hash) = credentials
        .map(|(_, s, h)| (s, h))
        .unwrap_or((&[0; 16], &[0; 32]));
    pbkdf2::verify(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        salt,
        password.as_bytes(),
        hash,
    )
    .map_err(|_| Error::Rejected)?;
    let (id, _, _) = credentials.ok_or(Error::Rejected)?;
    if rows[0].get::<_, bool>(4) {
        let Some(new) = replacement else {
            return Ok(None);
        };
        if new == password || new.chars().count() < 8 || new.encode_utf16().count() > 1024 {
            return Err(Error::Rejected);
        }
        let (salt, verifier) = hash_password(new)?;
        tx.execute("UPDATE accounts SET password_salt=$2,password_verifier=$3,must_change_password=false,revision=revision+1 WHERE id=$1",&[&id,&&salt[..],&&verifier[..]]).map_err(unavailable("replace temporary password"))?;
    } else if replacement.is_some() {
        return Err(Error::Rejected);
    }
    let token = Token::issue()?;
    tx.execute(
        "INSERT INTO account_sessions (account_id, token_digest) VALUES ($1, $2)",
        &[&id, &token.digest().as_ref()],
    )
    .map_err(unavailable("sign-in"))?;
    tx.commit().map_err(unavailable("sign-in"))?;
    Ok(Some(token))
}

pub fn resolve(config: &Config, token: &Token) -> Result<Account, Error> {
    let mut db = config.connect(NoTls).map_err(unavailable("resolve"))?;
    resolve_on(&mut db, token)
}

/// Within a protected operation's transaction, keep the session and current role
/// stable until the caller finishes using this decision.
pub fn resolve_on(db: &mut impl postgres::GenericClient, token: &Token) -> Result<Account, Error> {
    let row = db
        .query_opt(
            "SELECT a.id, a.role FROM account_sessions s JOIN accounts a ON a.id = s.account_id
        WHERE s.token_digest = $1 AND a.active FOR SHARE OF a, s",
            &[&token.digest().as_ref()],
        )
        .map_err(unavailable("resolve"))?
        .ok_or(Error::Rejected)?;
    let role = match row.get::<_, &str>(1) {
        "viewer" => Role::Viewer,
        "guest" => Role::Guest,
        "owner" => Role::Owner,
        "member" => Role::Member,
        _ => return Err(unavailable("resolve")(())),
    };
    Ok(Account {
        id: row.get(0),
        role,
    })
}

/// Idempotent single-token revocation (including already disabled accounts).
pub fn revoke(config: &Config, token: &Token) -> Result<(), Error> {
    let mut db = config.connect(NoTls).map_err(unavailable("revoke"))?;
    db.execute(
        "DELETE FROM account_sessions WHERE token_digest = $1",
        &[&token.digest().as_ref()],
    )
    .map_err(unavailable("revoke"))?;
    Ok(())
}

/// Move a freshly issued native session digest to its browser transport digest.
/// Returns false when the source session no longer exists (already rotated or
/// revoked).
pub fn rotate_token(
    db: &mut impl postgres::GenericClient,
    from: &Token,
    to: &Token,
) -> Result<bool, Error> {
    let updated = db
        .execute(
            "UPDATE account_sessions SET token_digest=$1 WHERE token_digest=$2",
            &[&to.digest().as_ref(), &from.digest().as_ref()],
        )
        .map_err(unavailable("rotate session"))?;
    Ok(updated == 1)
}

/// Insert the passwordless active Owner used only by the disposable Review
/// viewer seed. The server keeps the review identity and when to seed it.
pub fn seed_passwordless_owner(
    db: &mut impl postgres::GenericClient,
    id: Uuid,
    username: &str,
    email: &str,
) -> Result<(), Error> {
    db.execute(
        "INSERT INTO accounts(id,username,email,role,active) VALUES ($1,$2,$3,'owner',true)",
        &[&id, &username, &email],
    )
    .map_err(unavailable("seed review owner"))?;
    Ok(())
}
