//! My Work reads and edits shared by the connected clients.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MY_WORK_WEB_PATH: &str = "/web/my-work";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MyWorkBucketKind {
    PastDates,
    Today,
    ThisWeek,
    NextWeek,
    Later,
    NoDate,
}

impl MyWorkBucketKind {
    pub const ALL: [Self; 6] = [
        Self::PastDates,
        Self::Today,
        Self::ThisWeek,
        Self::NextWeek,
        Self::Later,
        Self::NoDate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PastDates => "Past Dates",
            Self::Today => "Today",
            Self::ThisWeek => "This Week",
            Self::NextWeek => "Next Week",
            Self::Later => "Later",
            Self::NoDate => "Without a Date",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MyWorkInput {
    pub bucket: Option<MyWorkBucketKind>,
    pub offset: usize,
    pub page_size: usize,
}

impl Default for MyWorkInput {
    fn default() -> Self {
        Self {
            bucket: None,
            offset: 0,
            page_size: 30,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkData {
    pub preferences: MyWorkPreferences,
    pub boards: Vec<MyWorkBoard>,
    pub people: Vec<MyWorkPerson>,
    pub can_create: bool,
    pub buckets: Vec<MyWorkBucket>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkPreferences {
    pub revision: i64,
    pub board_ids: Vec<Uuid>,
    pub person_ids: Vec<String>,
    pub hide_done: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveMyWorkPreferences {
    pub expected_revision: i64,
    pub board_ids: Vec<Uuid>,
    pub person_ids: Vec<String>,
    pub hide_done: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkBoard {
    pub id: Uuid,
    pub name: String,
    pub workspace_name: String,
    pub can_create: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkGroup {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkPerson {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkBucket {
    pub kind: MyWorkBucketKind,
    pub total_count: usize,
    pub next_offset: Option<usize>,
    pub items: Vec<MyWorkItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkItem {
    pub id: Uuid,
    pub name: String,
    pub board_id: Uuid,
    pub board_name: String,
    pub group_id: String,
    pub group_name: String,
    pub parent_item_id: Option<Uuid>,
    pub due: Option<String>,
    pub status: Option<MyWorkStatus>,
    pub date_column: Option<MyWorkColumn>,
    pub status_column: Option<MyWorkColumn>,
    pub people: Vec<MyWorkPerson>,
    pub is_done: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkStatus {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MyWorkColumn {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateMyWorkItem {
    pub id: Uuid,
    pub board_id: Uuid,
    pub group_id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatedMyWorkItem {
    pub id: Uuid,
    pub board_id: Uuid,
    pub group_id: String,
    pub name: String,
    pub revision: i64,
}

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn my_work(&self, input: &MyWorkInput) -> Result<MyWorkData, super::EditError> {
        let (work, _) = self.gql_as(
            "GET",
            "/navigation/my-work",
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        Ok(work)
    }

    pub fn save_my_work_preferences(
        &self,
        input: &SaveMyWorkPreferences,
    ) -> Result<MyWorkPreferences, super::EditError> {
        let (preferences, _) = self.gql_as(
            "PUT",
            "/navigation/my-work/preferences",
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        Ok(preferences)
    }

    pub fn my_work_create_groups(&self, board: Uuid) -> Result<Vec<MyWorkGroup>, super::EditError> {
        let (groups, _) = self.gql_as(
            "GET",
            &format!("/navigation/my-work/boards/{board}/groups"),
            None,
        )?;
        Ok(groups)
    }

    pub fn create_my_work_item(
        &self,
        input: &CreateMyWorkItem,
    ) -> Result<CreatedMyWorkItem, super::EditError> {
        let (item, _) = self.gql_as(
            "POST",
            "/navigation/my-work/items",
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        Ok(item)
    }
}
