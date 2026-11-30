//! Connect boards wire contract shared by every shell.
use crate::EditError;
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
        }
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
    pub fn connection_boards(
        &self,
        board: Uuid,
        search: &str,
        offset: u32,
    ) -> Result<ConnectionBoardPage, EditError> {
        let page: ConnectionBoardPage = crate::decode(
            self.authorize(self.http.get(format!(
                "{}/navigation/connections/{board}/boards?search={}&offset={offset}",
                self.origin(),
                crate::encode_query(search)
            )))
            .call(),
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
        let page: ConnectionItemPage = crate::decode(self.authorize(self.http.get(format!("{}/navigation/connections/{board}/{column}/items?target_board={target_board}&search={}&offset={offset}", self.origin(), crate::encode_query(search)))).call())?;
        page.checked(target_board, offset)
    }
    pub fn connection_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
    ) -> Result<ConnectionCell, EditError> {
        let cell: ConnectionCell = crate::decode(
            self.authorize(self.http.get(format!(
                "{}/navigation/connections/{board}/{column}/{item}",
                self.origin()
            )))
            .call(),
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
        let cell: ConnectionCell = crate::decode(
            self.authorize(self.http.put(format!(
                "{}/navigation/connections/{board}/{column}/{item}",
                self.origin()
            )))
            .send_json(input),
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
