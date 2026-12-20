//! The owning account's personal API key record.
//!
//! Token generation, encryption/protection and hashing configuration stay with
//! the server; this module owns the key state, its revisions and the lookup
//! that turns a stored verifier digest into the authenticated account.
use crate::{Account, Role};
use postgres::{GenericClient, Transaction};
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The submitted revision is not the stored revision (or is exhausted).
    Conflict,
    /// A create was requested while a usable key already exists.
    AlreadyExists,
    /// Reveal or regenerate was requested without a usable key.
    Missing,
    /// No usable key/account matches the verifier digest.
    Rejected,
    /// The stored role is not one this build can authenticate.
    UnsupportedRole,
    Unavailable,
}

fn unavailable<E>(operation: &'static str) -> impl FnOnce(E) -> Error {
    move |_| {
        log::error!("account {operation} unavailable");
        Error::Unavailable
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Status,
    Create,
    Reveal,
    Regenerate,
    Revoke,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRecord {
    pub id: Uuid,
    pub revision: i32,
    pub prefix: Option<String>,
    pub ciphertext: Option<Vec<u8>>,
    pub verifier: Option<Vec<u8>>,
}

/// The locked row plus the key id the pending write must use. `id` is a fresh
/// id before the account's first key, the existing id otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyPlan {
    pub id: Uuid,
    pub revision: i32,
    pub current: Option<KeyRecord>,
}

/// Hold the owner's key row stable, enforce revision and existence rules, and
/// give the server the id it needs before it protects a newly generated token.
pub fn lock(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    operation: Operation,
    revision: i32,
) -> Result<KeyPlan, Error> {
    let current = tx
        .query_opt(
            "SELECT id,revision,prefix,ciphertext,verifier
             FROM personal_api_keys WHERE account_id=$1 FOR UPDATE",
            &[&owner],
        )
        .map_err(unavailable("personal api key"))?
        .map(|row| KeyRecord {
            id: row.get(0),
            revision: row.get(1),
            prefix: row.get(2),
            ciphertext: row.get(3),
            verifier: row.get(4),
        });
    let stored = current.as_ref().map_or(0, |record| record.revision);
    if operation != Operation::Status && (revision != stored || stored == i32::MAX) {
        return Err(Error::Conflict);
    }
    let exists = current
        .as_ref()
        .is_some_and(|record| record.prefix.is_some());
    let id = current
        .as_ref()
        .map_or_else(Uuid::new_v4, |record| record.id);
    match operation {
        Operation::Status | Operation::Revoke => {}
        Operation::Create if exists => return Err(Error::AlreadyExists),
        Operation::Reveal | Operation::Regenerate if !exists => return Err(Error::Missing),
        Operation::Create | Operation::Reveal | Operation::Regenerate => {}
    }
    Ok(KeyPlan {
        id,
        revision: stored,
        current,
    })
}

/// Store a newly generated and protected key. The row lock from `lock` keeps
/// this replacement on the revision the plan accepted.
pub fn store(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    id: Uuid,
    verifier: &[u8],
    ciphertext: &[u8],
    prefix: &str,
) -> Result<(), Error> {
    tx.execute(
        "INSERT INTO personal_api_keys(account_id,id,revision,verifier,ciphertext,prefix,created_at)
         VALUES($1,$2,1,$3,$4,$5,now())
         ON CONFLICT(account_id) DO UPDATE SET
         revision=personal_api_keys.revision+1,verifier=excluded.verifier,
         ciphertext=excluded.ciphertext,prefix=excluded.prefix,
         created_at=now(),last_used_at=NULL",
        &[&owner, &id, &verifier, &ciphertext, &prefix],
    )
    .map_err(unavailable("personal api key"))?;
    Ok(())
}

/// Revoke in place: keep the row and bump its revision so a new key has a
/// fresh concurrency baseline.
pub fn revoke(tx: &mut Transaction<'_>, owner: Uuid) -> Result<(), Error> {
    tx.execute(
        "UPDATE personal_api_keys SET revision=revision+1,verifier=NULL,ciphertext=NULL,
             prefix=NULL,created_at=NULL,last_used_at=NULL
         WHERE account_id=$1 AND verifier IS NOT NULL",
        &[&owner],
    )
    .map_err(unavailable("personal api key"))?;
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyStatusRecord {
    pub revision: i32,
    pub prefix: Option<String>,
    pub created: Option<String>,
    pub used: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyMetadataRecord {
    pub id: Uuid,
    pub created_at: Option<String>,
    pub last_used_at: Option<String>,
}

pub fn status(db: &mut impl GenericClient, owner: Uuid) -> Result<KeyStatusRecord, Error> {
    Ok(db
        .query_opt(
            "SELECT revision,prefix,
                    to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI UTC'),
                    to_char(last_used_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI UTC')
             FROM personal_api_keys WHERE account_id=$1",
            &[&owner],
        )
        .map_err(unavailable("personal api key"))?
        .map(|row| KeyStatusRecord {
            revision: row.get(0),
            prefix: row.get(1),
            created: row.get(2),
            used: row.get(3),
        })
        .unwrap_or_default())
}

/// The key-row metadata projection used by the GraphQL status view: its id and
/// ISO UTC creation/last-use stamps. Absent before the account's first key.
pub fn metadata(
    db: &mut impl GenericClient,
    owner: Uuid,
) -> Result<Option<KeyMetadataRecord>, Error> {
    Ok(db
        .query_opt(
            r#"SELECT id,
               to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
               to_char(last_used_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
               FROM personal_api_keys WHERE account_id=$1"#,
            &[&owner],
        )
        .map_err(unavailable("personal api key"))?
        .map(|row| KeyMetadataRecord {
            id: row.get(0),
            created_at: row.get(1),
            last_used_at: row.get(2),
        }))
}

/// Keep the account row supplying access stable until the protected operation
/// finishes, and resolve a key's verifier digest to its active account.
pub fn resolve(db: &mut impl GenericClient, digest: &[u8]) -> Result<Account, Error> {
    let row = db
        .query_opt(
            "SELECT a.id,a.role FROM personal_api_keys k JOIN accounts a ON a.id=k.account_id
             WHERE k.verifier=$1 AND a.active FOR SHARE OF a,k",
            &[&digest],
        )
        .map_err(unavailable("personal api key"))?
        .ok_or(Error::Rejected)?;
    let role = Role::from_database(row.get::<_, &str>(1)).ok_or(Error::UnsupportedRole)?;
    Ok(Account {
        id: row.get(0),
        role,
    })
}

/// Record that the authenticated key was just used.
pub fn mark_used(db: &mut impl GenericClient, digest: &[u8]) -> Result<(), Error> {
    db.execute(
        "UPDATE personal_api_keys SET last_used_at=now() WHERE verifier=$1",
        &[&digest],
    )
    .map_err(unavailable("personal api key"))?;
    Ok(())
}
