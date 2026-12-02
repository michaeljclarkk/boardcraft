//! The reference mobile app's Home and My Work reads. One shape serves every client.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One workspace destination on Home.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeWorkspace {
    pub id: Uuid,
    pub name: String,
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

/// The account's appearance preference resolved to the mobile palette every
/// screen draws with. Screens receive colors; they do not own a palette.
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

/// Everything the reference mobile app's Home reads in one pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeData {
    pub person_name: String,
    pub unread: i64,
    pub favorites: Vec<HomeDestination>,
    pub recent: Vec<HomeDestination>,
    pub workspaces: Vec<HomeWorkspace>,
    pub theme: ThemePalette,
}

/// My Work's assigned rows, in the reference's board/group order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkData {
    pub items: Vec<MyWorkItem>,
}

/// One assigned item in My Work. The identity is the item, never its name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkItem {
    pub board_id: Uuid,
    pub board_name: String,
    pub group_name: String,
    pub item_id: Uuid,
    pub item_name: String,
    pub status: Option<String>,
    pub done: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_payload_round_trips_without_unknown_fields() {
        let value = serde_json::json!({
            "person_name": "The Owner",
            "unread": 3,
            "favorites": [{
                "board_id": "9556925d-ab54-4ad5-b093-a1356a437836",
                "name": "Review",
                "workspace_name": "rustday",
                "favorite": true
            }],
            "recent": [],
            "workspaces": [{"id": "9556925d-ab54-4ad5-b093-a1356a437836", "name": "rustday"}],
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
        assert_eq!(home.workspaces[0].name, "rustday");
    }
}
