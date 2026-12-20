//! The account's stored global-search profile document.
//!
//! The document's JSON shape belongs to the server's wire mapping; the account
//! owns the row, its lock and its persistence.
use postgres::{GenericClient, Transaction};
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Unavailable,
}

fn unavailable<E>(operation: &'static str) -> impl FnOnce(E) -> Error {
    move |_| {
        log::error!("account {operation} unavailable");
        Error::Unavailable
    }
}

/// Read the stored profile document, if the account has ever saved one.
pub fn read(db: &mut impl GenericClient, account: Uuid) -> Result<Option<String>, Error> {
    Ok(db
        .query_opt(
            "SELECT data::text FROM global_search_profiles WHERE account_id=$1",
            &[&account],
        )
        .map_err(unavailable("global search profile"))?
        .map(|row| row.get(0)))
}

/// Materialise the default row if needed, lock it for the rest of the caller's
/// transaction, and return the stored document text.
pub fn lock(tx: &mut Transaction<'_>, account: Uuid) -> Result<Option<String>, Error> {
    tx.execute(
        "INSERT INTO global_search_profiles(account_id) VALUES ($1) ON CONFLICT DO NOTHING",
        &[&account],
    )
    .map_err(unavailable("global search profile"))?;
    Ok(tx
        .query_opt(
            "SELECT data::text FROM global_search_profiles WHERE account_id=$1 FOR UPDATE",
            &[&account],
        )
        .map_err(unavailable("global search profile"))?
        .map(|row| row.get(0)))
}

/// Replace the locked row's profile document with the server-serialised JSON.
pub fn save(tx: &mut Transaction<'_>, account: Uuid, data: &str) -> Result<(), Error> {
    tx.execute(
        "UPDATE global_search_profiles SET data=$2::text::jsonb WHERE account_id=$1",
        &[&account, &data],
    )
    .map_err(unavailable("global search profile"))?;
    Ok(())
}
