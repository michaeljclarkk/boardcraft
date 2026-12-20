//! Per-account appearance preferences and their resolved Boardcraft palettes.
use boardcraft_account::theme as account_theme;
use boardcraft_api::{ThemePalette, ThemeState};
use postgres::Transaction;
use uuid::Uuid;

/// The stored preference plus the palette it resolves to.
pub(crate) fn state(preference: &str, appearance: &str) -> ThemeState {
    ThemeState {
        preference: preference.into(),
        palette: ThemePalette::for_preference(preference, appearance),
    }
}

fn status(error: account_theme::Error) -> u16 {
    match error {
        account_theme::Error::Invalid => 422,
        account_theme::Error::Unavailable => 503,
    }
}

/// App and web preferences are independent. Both follow the platform's
/// current appearance by default.
pub(crate) fn preference(
    tx: &mut Transaction<'_>,
    account: Uuid,
    surface: &str,
) -> Result<String, u16> {
    account_theme::preference(tx, account, surface).map_err(status)
}

/// Store one of the stable appearance identifiers.
pub(crate) fn set_preference(
    tx: &mut Transaction<'_>,
    account: Uuid,
    surface: &str,
    preference: &str,
) -> Result<(), u16> {
    account_theme::set_preference(tx, account, surface, preference).map_err(status)
}
