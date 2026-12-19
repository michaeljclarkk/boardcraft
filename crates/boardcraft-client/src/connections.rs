//! Connect boards wire contract shared by every shell.
use crate::{CellValue, ColumnKind, ColumnTable, DirectoryUser, EditError, StatusLabels};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ConnectionConfig {
    pub board_ids: Vec<Uuid>,
    pub allow_multiple: bool,
}
impl ConnectionConfig {
    pub fn new(board_ids: Vec<Uuid>, allow_multiple: bool) -> Self {
        Self {
            board_ids,
            allow_multiple,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ConnectionBoardChoice {
    pub id: Uuid,
    pub name: String,
    pub workspace_name: String,
}
impl ConnectionBoardChoice {
    pub fn new(id: Uuid, name: String, workspace_name: String) -> Self {
        Self {
            id,
            name,
            workspace_name,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ConnectionBoardPage {
    pub items: Vec<ConnectionBoardChoice>,
    pub has_more: bool,
}
impl ConnectionBoardPage {
    pub fn new(items: Vec<ConnectionBoardChoice>, has_more: bool) -> Self {
        Self { items, has_more }
    }
    pub fn checked(self) -> Result<Self, EditError> {
        let mut ids = HashSet::new();
        if self.items.len() > 50
            || (self.has_more && self.items.len() != 50)
            || self
                .items
                .iter()
                .any(|item| item.id.is_nil() || !ids.insert(item.id))
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ConnectionItemChoice {
    pub id: Uuid,
    pub board_id: Uuid,
    pub name: String,
    pub board_name: String,
    pub group_id: String,
    pub group_name: String,
    pub group_color: String,
}
impl ConnectionItemChoice {
    pub fn new(
        id: Uuid,
        board_id: Uuid,
        name: String,
        board_name: String,
        group_id: String,
        group_name: String,
        group_color: String,
    ) -> Self {
        Self {
            id,
            board_id,
            name,
            board_name,
            group_id,
            group_name,
            group_color,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ConnectionItemPage {
    pub items: Vec<ConnectionItemChoice>,
    pub has_more: bool,
    pub offset: u32,
}
impl ConnectionItemPage {
    pub fn new(items: Vec<ConnectionItemChoice>, has_more: bool, offset: u32) -> Self {
        Self {
            items,
            has_more,
            offset,
        }
    }
    pub fn checked(self, board: Uuid, offset: u32) -> Result<Self, EditError> {
        let mut ids = HashSet::new();
        if self.offset != offset
            || self.items.len() > 50
            || (self.has_more && self.items.len() != 50)
            || self.items.iter().any(|item| {
                item.id.is_nil()
                    || item.board_id != board
                    || item.group_id.is_empty()
                    || !ids.insert(item.id)
            })
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamName {
    pub id: Uuid,
    pub name: String,
}

/// Authorized, read-only snapshot of one active linked item. Values remain typed
/// so every shell uses the shared UI's formatting and presentation rules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ConnectionPreview {
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub board_name: String,
    pub item_name: String,
    pub group_id: String,
    pub group_name: String,
    pub group_color: String,
    #[serde(default)]
    pub can_edit: bool,
    #[serde(default)]
    pub can_approve: bool,
    pub columns: ColumnTable,
    pub status_labels: Vec<StatusLabels>,
    pub people: Vec<DirectoryUser>,
    #[serde(default)]
    pub team_names: Vec<TeamName>,
}
impl ConnectionPreview {
    #[expect(
        clippy::too_many_arguments,
        reason = "Constructs the explicit, authorized linked-item wire snapshot"
    )]
    pub fn new(
        board_id: Uuid,
        item_id: Uuid,
        board_name: String,
        item_name: String,
        group_id: String,
        group_name: String,
        group_color: String,
        columns: ColumnTable,
        status_labels: Vec<StatusLabels>,
        people: Vec<DirectoryUser>,
    ) -> Self {
        Self {
            board_id,
            item_id,
            board_name,
            item_name,
            group_id,
            group_name,
            group_color,
            can_edit: false,
            can_approve: false,
            columns,
            status_labels,
            people,
            team_names: Vec::new(),
        }
    }

    pub fn checked(mut self, board: Uuid, item: Uuid) -> Result<Self, EditError> {
        self.columns = self.columns.checked()?;
        let mut labels = HashSet::new();
        let mut people = HashSet::new();
        let valid_color = |value: &str| {
            value.len() == 7
                && value.starts_with('#')
                && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        };
        if board.is_nil()
            || item.is_nil()
            || self.board_id != board
            || self.item_id != item
            || self.group_id.is_empty()
            || !valid_color(&self.group_color)
            || (self.can_approve && !self.can_edit)
            || self.columns.can_manage
            || !self.columns.hidden_columns.is_empty()
            || self
                .columns
                .columns
                .windows(2)
                .any(|pair| (pair[0].position, pair[0].id) > (pair[1].position, pair[1].id))
            || self.columns.cells.len() != self.columns.columns.len()
            || self.columns.cells.iter().any(|cell| {
                cell.item_id != item
                    || self
                        .columns
                        .cells
                        .first()
                        .is_some_and(|first| first.revision != cell.revision)
                    || match &cell.value {
                        CellValue::ConnectBoards(value) | CellValue::Dependency(value) => self
                            .columns
                            .columns
                            .iter()
                            .find(|column| column.id == cell.column_id)
                            .is_none_or(|column| column.revision != value.column_revision),
                        _ => false,
                    }
            })
            || self.status_labels.iter().any(|palette| {
                let mut keys = HashSet::new();
                palette.actor_id != self.columns.actor_id
                    || palette.can_edit
                    || !labels.insert(palette.column_id)
                    || !self.columns.columns.iter().any(|column| {
                        column.id == palette.column_id && column.kind == ColumnKind::Status
                    })
                    || palette.choices.iter().any(|choice| {
                        choice.key.is_empty()
                            || !valid_color(&choice.color)
                            || !keys.insert(choice.key.as_str())
                    })
            })
            || self
                .columns
                .columns
                .iter()
                .any(|column| column.kind == ColumnKind::Status && !labels.contains(&column.id))
            || self.columns.cells.iter().any(|cell| match &cell.value {
                CellValue::Status(Some(value)) => !self.status_labels.iter().any(|palette| {
                    palette.column_id == cell.column_id
                        && palette.choices.iter().any(|choice| &choice.key == value)
                }),
                _ => false,
            })
            || self.people.len() > 200
            || self.people.iter().any(|person| {
                person.id.is_nil()
                    || !person.active
                    || !people.insert(person.id)
                    || !matches!(
                        person.role.as_str(),
                        "owner" | "member" | "viewer" | "guest"
                    )
            })
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ConnectionLink {
    pub item_id: Uuid,
    pub board_id: Uuid,
    pub item_name: String,
    pub available: bool,
}
impl ConnectionLink {
    pub fn new(item_id: Uuid, board_id: Uuid, item_name: String, available: bool) -> Self {
        Self {
            item_id,
            board_id,
            item_name,
            available,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ConnectionCell {
    pub item_revision: i64,
    pub column_revision: i64,
    pub links: Vec<ConnectionLink>,
    pub total_count: u64,
    pub has_more: bool,
    #[serde(default)]
    pub original_text: Option<String>,
}
impl ConnectionCell {
    pub fn new(
        item_revision: i64,
        column_revision: i64,
        links: Vec<ConnectionLink>,
        total_count: u64,
        has_more: bool,
    ) -> Self {
        Self {
            item_revision,
            column_revision,
            links,
            total_count,
            has_more,
            original_text: None,
        }
    }
    pub fn with_original_text(mut self, original_text: Option<String>) -> Self {
        self.original_text = original_text;
        self
    }
    pub fn checked(self) -> Result<Self, EditError> {
        let mut ids = HashSet::new();
        if self.item_revision < 1
            || self.column_revision < 1
            || self.links.len() > 100
            || self.total_count < self.links.len() as u64
            || self.has_more != (self.total_count > self.links.len() as u64)
            || self.links.iter().any(|link| {
                link.item_id.is_nil()
                    || link.board_id.is_nil()
                    || !ids.insert(link.item_id)
                    || (!link.available && link.item_name != "Unavailable item")
            })
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SaveBoardConnections {
    pub item_revision: i64,
    pub column_revision: i64,
    pub target_item_ids: Vec<Uuid>,
}
impl SaveBoardConnections {
    pub fn new(item_revision: i64, column_revision: i64, target_item_ids: Vec<Uuid>) -> Self {
        Self {
            item_revision,
            column_revision,
            target_item_ids,
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn connection_preview(
        &self,
        board: Uuid,
        item: Uuid,
    ) -> Result<ConnectionPreview, EditError> {
        let (preview, _): (ConnectionPreview, _) = self.gql_as(
            "GET",
            &format!("/navigation/connections/{board}/preview/{item}"),
            None,
        )?;
        preview.checked(board, item)
    }
    pub fn connection_boards(
        &self,
        board: Uuid,
        search: &str,
        offset: u32,
    ) -> Result<ConnectionBoardPage, EditError> {
        let (page, _): (ConnectionBoardPage, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/connections/{board}/boards?search={}&offset={offset}",
                crate::encode_query(search)
            ),
            None,
        )?;
        page.checked()
    }
    pub fn connection_items(
        &self,
        board: Uuid,
        column: Uuid,
        target_board: Uuid,
        search: &str,
        offset: u32,
    ) -> Result<ConnectionItemPage, EditError> {
        let (page, _): (ConnectionItemPage, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/connections/{board}/{column}/items?target_board={target_board}&search={}&offset={offset}",
                crate::encode_query(search)
            ),
            None,
        )?;
        page.checked(target_board, offset)
    }
    pub fn connection_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
    ) -> Result<ConnectionCell, EditError> {
        let (cell, _): (ConnectionCell, _) = self.gql_as(
            "GET",
            &format!("/navigation/connections/{board}/{column}/{item}"),
            None,
        )?;
        cell.checked()
    }
    pub fn save_connections(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        input: &SaveBoardConnections,
    ) -> Result<ConnectionCell, EditError> {
        let (cell, _): (ConnectionCell, _) = self.gql_as(
            "PUT",
            &format!("/navigation/connections/{board}/{column}/{item}"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let cell = cell.checked()?;
        if cell.item_revision < input.item_revision || cell.column_revision != input.column_revision
        {
            return Err(EditError::Transport);
        }
        Ok(cell)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_round_trip_rejects_wrong_scope_revisions_and_foreign_fields() {
        use crate::{BoardColumn, StatusChoice, TypedCell, UserPresentation};
        let board = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let actor = Uuid::from_u128(3);
        let column = Uuid::from_u128(4);
        let preview = ConnectionPreview::new(
            board,
            item,
            "Review".into(),
            "Outline".into(),
            "main".into(),
            "Work".into(),
            "#579bfc".into(),
            ColumnTable {
                actor_id: actor,
                user_presentation: UserPresentation::default(),
                board_revision: 1,
                can_manage: false,
                columns: vec![BoardColumn {
                    id: column,
                    title: "Status".into(),
                    kind: ColumnKind::Status,
                    position: 0,
                    width: 180,
                    revision: 1,
                    legacy_field: None,
                    is_imported_connection: false,
                    labels: vec![],
                    connection_config: None,
                    connected_boards: vec![],
                    button: None,
                    auto_number: None,
                    progress_tracking: None,
                    status_completion: Vec::new(),
                    formula: None,
                    mirror: None,
                    extraction: None,
                }],
                hidden_columns: vec![],
                cells: vec![TypedCell {
                    column_id: column,
                    item_id: item,
                    revision: 2,
                    value: CellValue::Status(Some("done".into())),
                }],
            },
            vec![StatusLabels {
                actor_id: actor,
                column_id: column,
                can_edit: false,
                choices: vec![StatusChoice {
                    key: "done".into(),
                    label: "Finished".into(),
                    color: "#00c875".into(),
                    state: 0,
                }],
            }],
            vec![],
        );
        let wire = serde_json::to_value(&preview).unwrap();
        let decoded: ConnectionPreview = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(decoded.checked(board, item).unwrap(), preview);
        assert_eq!(
            preview.clone().checked(board, Uuid::from_u128(5)),
            Err(EditError::Transport)
        );
        for change in [
            "item", "revision", "palette", "actor", "missing", "editable", "hidden", "color",
        ] {
            let mut invalid = preview.clone();
            match change {
                "item" => invalid.columns.cells[0].item_id = Uuid::from_u128(9),
                "revision" => invalid.columns.cells[0].revision = 0,
                "palette" => invalid.status_labels[0].column_id = Uuid::from_u128(9),
                "actor" => invalid.status_labels[0].actor_id = Uuid::from_u128(9),
                "missing" => invalid.status_labels.clear(),
                "editable" => invalid.columns.can_manage = true,
                "hidden" => invalid
                    .columns
                    .hidden_columns
                    .push(invalid.columns.columns[0].clone()),
                "color" => invalid.group_color = "red".into(),
                _ => unreachable!(),
            }
            assert_eq!(
                invalid.checked(board, item),
                Err(EditError::Transport),
                "{change}"
            );
        }
        let mut extra = wire.clone();
        extra["other_item"] = serde_json::json!(item);
        assert!(serde_json::from_value::<ConnectionPreview>(extra).is_err());
        let mut missing = wire;
        missing.as_object_mut().unwrap().remove("people");
        assert!(serde_json::from_value::<ConnectionPreview>(missing).is_err());
    }
    #[test]
    fn original_connection_text_keeps_exact_values_and_accepts_legacy_snapshots() {
        let cell = ConnectionCell::new(3, 2, vec![], 0, false);
        assert!(cell.original_text.is_none());
        let mut legacy = serde_json::to_value(&cell).unwrap();
        legacy.as_object_mut().unwrap().remove("original_text");
        assert_eq!(
            serde_json::from_value::<ConnectionCell>(legacy).unwrap(),
            cell
        );
        for text in [
            None,
            Some(""),
            Some(" \t\r\n"),
            Some("  Sketch, Ink 😀\r\n"),
        ] {
            let retained = cell.clone().with_original_text(text.map(str::to_owned));
            let restored: ConnectionCell =
                serde_json::from_str(&serde_json::to_string(&retained).unwrap()).unwrap();
            assert_eq!(restored.clone().checked().unwrap(), retained);
            let value = crate::CellValue::ConnectBoards(restored);
            assert_eq!(
                serde_json::from_str::<crate::CellValue>(&serde_json::to_string(&value).unwrap())
                    .unwrap(),
                value
            );
        }
    }

    #[test]
    fn connections_round_trip_and_reject_cross_kind_null_or_unmasked_unavailable() {
        let cell = ConnectionCell::new(
            3,
            2,
            vec![ConnectionLink::new(
                Uuid::from_u128(1),
                Uuid::from_u128(2),
                "Unavailable item".into(),
                false,
            )],
            1,
            false,
        );
        let value = crate::CellValue::ConnectBoards(cell.clone());
        assert_eq!(
            serde_json::from_str::<crate::CellValue>(&serde_json::to_string(&value).unwrap())
                .unwrap(),
            value
        );
        assert!(cell.clone().checked().is_ok());
        let mut invalid = cell;
        invalid.links[0].item_name = "secret".into();
        assert_eq!(invalid.checked(), Err(EditError::Transport));
        assert!(
            serde_json::from_str::<crate::CellValue>(r#"{"kind":"connect_boards","value":null}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<crate::CellValue>(r#"{"kind":"text","value":{"item_revision":1,"column_revision":1,"links":[],"total_count":0,"has_more":false}}"#).is_err());
    }
}
