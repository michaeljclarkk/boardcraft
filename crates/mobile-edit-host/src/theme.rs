//! The account's appearance preference, per surface, and the mobile palettes it
//! resolves to. Screens receive these colors; they never carry their own palette.
use postgres::Transaction;
use serde::Serialize;
use uuid::Uuid;

#[derive(Clone, Copy, Serialize)]
pub(crate) struct ThemePalette {
    pub mode: &'static str,
    pub background: &'static str,
    pub home_background: &'static str,
    pub surface: &'static str,
    pub raised: &'static str,
    pub foreground: &'static str,
    pub secondary: &'static str,
    pub accent: &'static str,
    pub selected: &'static str,
    pub outline: &'static str,
    pub link: &'static str,
    pub favorites: &'static str,
    pub favorite_star: &'static str,
    pub art: &'static str,
    pub art_panel: &'static str,
    pub art_row: &'static str,
    pub art_green: &'static str,
    pub art_amber: &'static str,
    pub art_red: &'static str,
}

const LIGHT: ThemePalette = ThemePalette {
    mode: "light",
    background: "#FFFFFF",
    home_background: "#E6E9EF",
    surface: "#F1F3F6",
    raised: "#E6E9EF",
    foreground: "#323338",
    secondary: "#676879",
    accent: "#0073EA",
    selected: "#CCE5FF",
    outline: "#C3C6D4",
    link: "#0060B9",
    favorites: "#6866FF",
    favorite_star: "#FFD600",
    art: "#5554C6",
    art_panel: "#F1F2F6",
    art_row: "#CED1D8",
    art_green: "#00C875",
    art_amber: "#FDCA00",
    art_red: "#F55B7D",
};

const DARK: ThemePalette = ThemePalette {
    mode: "dark",
    background: "#181B22",
    home_background: "#1C1F25",
    surface: "#25262A",
    raised: "#34363B",
    foreground: "#F1F3F6",
    secondary: "#B7BBC5",
    accent: "#0073EA",
    selected: "#133774",
    outline: "#5F626A",
    link: "#86B7FF",
    favorites: "#6866FF",
    favorite_star: "#FFD600",
    art: "#5554C6",
    art_panel: "#F1F2F6",
    art_row: "#CED1D8",
    art_green: "#00C875",
    art_amber: "#FDCA00",
    art_red: "#F55B7D",
};

const NIGHT: ThemePalette = ThemePalette {
    mode: "night",
    background: "#111111",
    home_background: "#111111",
    surface: "#2C2C2C",
    raised: "#3B3B3B",
    foreground: "#EEEEEE",
    secondary: "#AAAAAA",
    accent: "#0073EA",
    selected: "#133774",
    outline: "#636363",
    link: "#86B7FF",
    favorites: "#6866FF",
    favorite_star: "#FFD600",
    art: "#5554C6",
    art_panel: "#F1F2F6",
    art_row: "#CED1D8",
    art_green: "#00C875",
    art_amber: "#FDCA00",
    art_red: "#F55B7D",
};

/// Resolve one stored preference against the platform's current appearance.
///
/// `system` is the phone's default and follows the device light/dark setting;
/// `night` is an explicit choice and never follows the platform.
pub(crate) fn resolve(preference: &str, appearance: &str) -> ThemePalette {
    match preference {
        "light" => LIGHT,
        "night" => NIGHT,
        "system" => {
            if appearance == "light" {
                LIGHT
            } else {
                DARK
            }
        }
        _ => DARK,
    }
}

/// The stored preference plus the palette it resolves to.
pub(crate) fn state(
    preference: &str,
    appearance: &str,
) -> boardcraft_mobile_edit_client::ThemeState {
    boardcraft_mobile_edit_client::ThemeState {
        preference: preference.into(),
        palette: resolve(preference, appearance).into(),
    }
}

impl From<ThemePalette> for boardcraft_mobile_edit_client::ThemePalette {
    fn from(palette: ThemePalette) -> Self {
        Self {
            mode: palette.mode.into(),
            background: palette.background.into(),
            home_background: palette.home_background.into(),
            surface: palette.surface.into(),
            raised: palette.raised.into(),
            foreground: palette.foreground.into(),
            secondary: palette.secondary.into(),
            accent: palette.accent.into(),
            selected: palette.selected.into(),
            outline: palette.outline.into(),
            link: palette.link.into(),
            favorites: palette.favorites.into(),
            favorite_star: palette.favorite_star.into(),
            art: palette.art.into(),
            art_panel: palette.art_panel.into(),
            art_row: palette.art_row.into(),
            art_green: palette.art_green.into(),
            art_amber: palette.art_amber.into(),
            art_red: palette.art_red.into(),
        }
    }
}

/// The app surface's preference. The app and web surfaces are separate;
/// `system` is the phone's default and is resolved by the caller against the
/// platform's current appearance.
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
    Ok(preference.unwrap_or_else(|| {
        if surface == "web" {
            "night".into()
        } else {
            "system".into()
        }
    }))
}

/// One typed preference, validated against the same set the reference app offers.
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
