//! The mobile application's Home read. One shape serves every client.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One workspace destination on Home. `state` is the catalogue's resource
/// state (`active` or `archived`); organization destinations only offer active
/// workspaces, exactly like the product's `ResourceState.Active` filter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeWorkspace {
    pub id: Uuid,
    pub name: String,
    #[serde(default = "active_workspace_state")]
    pub state: String,
}

fn active_workspace_state() -> String {
    "active".into()
}

impl HomeWorkspace {
    pub fn is_active(&self) -> bool {
        self.state.eq_ignore_ascii_case("active")
    }
}

/// One board destination on Home: a favorite or a recently visited board.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeDestination {
    pub board_id: Uuid,
    pub name: String,
    pub workspace_name: String,
    pub favorite: bool,
}

/// The account's appearance preference resolved to the shared application palette.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemePalette {
    pub mode: String,
    pub background: String,
    pub home_background: String,
    pub surface: String,
    pub raised: String,
    pub foreground: String,
    pub secondary: String,
    pub accent: String,
    pub selected: String,
    pub outline: String,
    pub link: String,
    pub favorites: String,
    pub favorite_star: String,
    pub art: String,
    pub art_panel: String,
    pub art_row: String,
    pub art_green: String,
    pub art_amber: String,
    pub art_red: String,
}

impl ThemePalette {
    /// Keep the stored preference IDs stable so existing account settings carry
    /// over to Paper (light), Ink (dark), and Dusk (night).
    pub fn for_preference(preference: &str, appearance: &str) -> Self {
        let details = Self {
            favorite_star: "#FFD600".into(),
            art_green: "#00C875".into(),
            art_amber: "#FDCA00".into(),
            art_red: "#F55B7D".into(),
            ..Self::default()
        };
        let mode = if preference == "system" {
            appearance
        } else {
            preference
        };
        match mode {
            "light" => Self {
                mode: "light".into(),
                background: "#FFFFFF".into(),
                home_background: "#F7F5EE".into(),
                surface: "#F7F5EE".into(),
                raised: "#EDF0DF".into(),
                foreground: "#23251F".into(),
                secondary: "#5E6256".into(),
                accent: "#456310".into(),
                selected: "#E1F1BD".into(),
                outline: "#C8CEBA".into(),
                link: "#456310".into(),
                favorites: "#56741C".into(),
                art: "#56741C".into(),
                art_panel: "#F2F5E7".into(),
                art_row: "#CFDEAA".into(),
                ..details
            },
            "night" if preference != "system" => Self {
                mode: "night".into(),
                background: "#262133".into(),
                home_background: "#262133".into(),
                surface: "#342C42".into(),
                raised: "#443654".into(),
                foreground: "#F1EBF8".into(),
                secondary: "#BFB0CF".into(),
                accent: "#D8B6FF".into(),
                selected: "#514067".into(),
                outline: "#685775".into(),
                link: "#DDC2FF".into(),
                favorites: "#D8B6FF".into(),
                art: "#D8B6FF".into(),
                art_panel: "#443654".into(),
                art_row: "#685775".into(),
                ..details
            },
            _ => Self {
                mode: "dark".into(),
                background: "#1B1D19".into(),
                home_background: "#1B1D19".into(),
                surface: "#252822".into(),
                raised: "#30382A".into(),
                foreground: "#F0F1E8".into(),
                secondary: "#B8BFAE".into(),
                accent: "#C5EF62".into(),
                selected: "#3E5029".into(),
                outline: "#52604A".into(),
                link: "#D4F790".into(),
                favorites: "#C5EF62".into(),
                art: "#C5EF62".into(),
                art_panel: "#30382A".into(),
                art_row: "#52604A".into(),
                ..details
            },
        }
    }
}

/// Everything the mobile application's Home reads in one pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeData {
    pub person_name: String,
    #[serde(default)]
    pub can_create_board: bool,
    pub unread: i64,
    pub favorites: Vec<HomeDestination>,
    pub recent: Vec<HomeDestination>,
    pub workspaces: Vec<HomeWorkspace>,
    pub theme: ThemePalette,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_choices_keep_stored_ids_and_follow_system_only_when_selected() {
        let paper = ThemePalette::for_preference("light", "dark");
        let ink = ThemePalette::for_preference("dark", "light");
        let dusk = ThemePalette::for_preference("night", "light");
        assert_eq!(paper, ThemePalette::for_preference("system", "light"));
        assert_eq!(ink, ThemePalette::for_preference("system", "dark"));
        assert_eq!(ink, ThemePalette::for_preference("system", "night"));
        assert_eq!(dusk, ThemePalette::for_preference("night", "dark"));
        assert_eq!(paper.home_background, "#F7F5EE");
        assert_eq!(ink.accent, "#C5EF62");
        assert_eq!(dusk.background, "#262133");
    }

    #[test]
    fn home_payload_round_trips_without_unknown_fields() {
        let value = serde_json::json!({
            "person_name": "The Owner",
            "unread": 3,
            "favorites": [{
                "board_id": "9556925d-ab54-4ad5-b093-a1356a437836",
                "name": "Review",
                "workspace_name": "boardcraft",
                "favorite": true
            }],
            "recent": [],
            "workspaces": [{"id": "9556925d-ab54-4ad5-b093-a1356a437836", "name": "boardcraft"}],
            "theme": {
                "mode": "dark",
                "background": "#181B22",
                "home_background": "#1C1F25",
                "surface": "#25262A",
                "raised": "#34363B",
                "foreground": "#F1F3F6",
                "secondary": "#B7BBC5",
                "accent": "#0073EA",
                "selected": "#133774",
                "outline": "#5F626A",
                "link": "#86B7FF",
                "favorites": "#6866FF",
                "favorite_star": "#FFD600",
                "art": "#5554C6",
                "art_panel": "#F1F2F6",
                "art_row": "#CED1D8",
                "art_green": "#00C875",
                "art_amber": "#FDCA00",
                "art_red": "#F55B7D"
            }
        });
        let home: HomeData = serde_json::from_value(value).unwrap();
        assert_eq!(home.unread, 3);
        assert_eq!(home.favorites[0].name, "Review");
        assert!(home.favorites[0].favorite);
        assert_eq!(home.workspaces[0].name, "boardcraft");
    }
}
