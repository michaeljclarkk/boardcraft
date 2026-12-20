//! The appearance preference each account keeps per surface.
use postgres::GenericClient;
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

/// An absent preference follows the platform appearance by default.
pub fn preference(
    db: &mut impl GenericClient,
    account: Uuid,
    surface: &str,
) -> Result<String, Error> {
    let preference: Option<String> = db
        .query_opt(
            "SELECT preference FROM account_theme_preferences
             WHERE account_id=$1 AND surface=$2",
            &[&account, &surface],
        )
        .map_err(unavailable("theme preference"))?
        .map(|row| row.get(0));
    Ok(preference.unwrap_or_else(|| "system".into()))
}

/// Store one of the stable appearance identifiers.
pub fn set_preference(
    db: &mut impl GenericClient,
    account: Uuid,
    surface: &str,
    preference: &str,
) -> Result<(), Error> {
    if !matches!(surface, "app" | "web")
        || !matches!(preference, "system" | "light" | "dark" | "night")
    {
        return Err(Error::Invalid);
    }
    db.execute(
        "INSERT INTO account_theme_preferences (account_id,surface,preference)
         VALUES ($1,$2,$3)
         ON CONFLICT (account_id,surface) DO UPDATE
         SET preference=excluded.preference, updated_at=now()",
        &[&account, &surface, &preference],
    )
    .map_err(unavailable("theme preference"))?;
    Ok(())
}
