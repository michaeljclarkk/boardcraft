//! Per-account appearance preferences and their resolved Boardcraft palettes.
use boardcraft_mobile_edit_client::{ThemePalette, ThemeState};
use postgres::Transaction;
use uuid::Uuid;

/// The stored preference plus the palette it resolves to.
pub(crate) fn state(preference: &str, appearance: &str) -> ThemeState {
    ThemeState {
        preference: preference.into(),
        palette: ThemePalette::for_preference(preference, appearance),
    }
}

/// App and web preferences are independent. Both follow the platform's
/// current appearance by default.
pub(crate) fn preference(
    tx: &mut Transaction<'_>,
    account: Uuid,
    surface: &str,
) -> Result<String, u16> {
    let preference: Option<String> = tx
        .query_opt(
            "SELECT preference FROM account_theme_preferences
             WHERE account_id=$1 AND surface=$2",
            &[&account, &surface],
        )
        .map_err(unavailable)?
        .map(|row| row.get(0));
    Ok(preference.unwrap_or_else(|| "system".into()))
}

/// Store one of the stable appearance identifiers.
pub(crate) fn set_preference(
    tx: &mut Transaction<'_>,
    account: Uuid,
    surface: &str,
    preference: &str,
) -> Result<(), u16> {
    if !matches!(surface, "app" | "web")
        || !matches!(preference, "system" | "light" | "dark" | "night")
    {
        return Err(422);
    }
    tx.execute(
        "INSERT INTO account_theme_preferences (account_id,surface,preference)
         VALUES ($1,$2,$3)
         ON CONFLICT (account_id,surface) DO UPDATE
         SET preference=excluded.preference, updated_at=now()",
        &[&account, &surface, &preference],
    )
    .map_err(unavailable)?;
    Ok(())
}

fn unavailable(error: postgres::Error) -> u16 {
    log::error!("theme preference unavailable sqlstate={:?}", error.code());
    503
}
