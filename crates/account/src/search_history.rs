//! Per-account quick-search history: recent queries, visited destinations and
//! the bounded retention for both collections.
use postgres::{GenericClient, Transaction};
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Unavailable,
}

fn unavailable<E>(operation: &'static str) -> impl FnOnce(E) -> Error {
    move |_| {
        log::error!("account {operation} unavailable");
        Error::Unavailable
    }
}

/// The account's eight most recent non-trivial search queries.
pub fn recent_queries(db: &mut impl GenericClient, account: Uuid) -> Result<Vec<String>, Error> {
    Ok(db
        .query(
            "SELECT query FROM quick_search_queries WHERE account_id=$1
             ORDER BY searched_at DESC,query LIMIT 8",
            &[&account],
        )
        .map_err(unavailable("quick search history"))?
        .into_iter()
        .map(|row| row.get(0))
        .collect())
}

fn lock_history(tx: &mut Transaction<'_>, account: Uuid) -> Result<(), Error> {
    // The account lock serializes the upsert and retention across simultaneous
    // visits. Both history collections use the same lock namespace.
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        &[&format!("boardcraft.quick-search:{account}")],
    )
    .map_err(unavailable("quick search history"))?;
    Ok(())
}

/// Remember a visited board destination. Boards use `board_visits` instead.
pub fn record_visit(
    tx: &mut Transaction<'_>,
    account: Uuid,
    kind: &str,
    target_id: Uuid,
) -> Result<(), Error> {
    if !matches!(kind, "item" | "workspace") {
        return Err(Error::Invalid);
    }
    lock_history(tx, account)?;
    tx.execute(
        "INSERT INTO quick_search_visits (account_id,kind,target_id)
         VALUES ($1,$2,$3) ON CONFLICT (account_id,kind,target_id)
         DO UPDATE SET visited_at=clock_timestamp()",
        &[&account, &kind, &target_id],
    )
    .map_err(unavailable("quick search history"))?;
    tx.execute(
        "DELETE FROM quick_search_visits WHERE account_id=$1 AND (kind,target_id) IN (
           SELECT kind,target_id FROM quick_search_visits WHERE account_id=$1
           ORDER BY visited_at DESC,kind,target_id OFFSET 100)",
        &[&account],
    )
    .map_err(unavailable("quick search history"))?;
    Ok(())
}

/// Remember a meaningful query and keep only the account's latest twenty.
pub fn record_query(tx: &mut Transaction<'_>, account: Uuid, query: &str) -> Result<(), Error> {
    let query = query.trim();
    if query.encode_utf16().count() > 240 || query.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    if query.encode_utf16().count() <= 2 {
        return Ok(());
    }
    lock_history(tx, account)?;
    tx.execute(
        "INSERT INTO quick_search_queries (account_id,query) VALUES ($1,$2)
         ON CONFLICT (account_id,query) DO UPDATE SET searched_at=clock_timestamp()",
        &[&account, &query],
    )
    .map_err(unavailable("quick search history"))?;
    tx.execute(
        "DELETE FROM quick_search_queries WHERE account_id=$1 AND query IN (
           SELECT query FROM quick_search_queries WHERE account_id=$1
           ORDER BY searched_at DESC,query OFFSET 20)",
        &[&account],
    )
    .map_err(unavailable("quick search history"))?;
    Ok(())
}
