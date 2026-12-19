//! Transport-neutral commands for the existing selected-board HTTP surface.
use super::{EditError, ItemReorder, Uuid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

/// One explicit command. The caller owns baselines and never retries an uncertain result.
#[derive(Clone)]
pub enum TableCommand {
    GroupFields {
        id: String,
        revision: Option<i64>,
        board_revision: i64,
        name: String,
        colour: String,
    },
    GroupOrder {
        board_revision: i64,
        ids: Vec<String>,
    },
    Fold {
        view_revision: i64,
        ids: Vec<String>,
        collapsed: bool,
    },
    Create {
        id: Uuid,
        group: String,
        title: String,
        parent: Option<Uuid>,
    },
    Move {
        id: Uuid,
        group: String,
        revision: i64,
    },
    Reorder {
        id: Uuid,
        command: ItemReorder,
    },
    Selection {
        operation: Uuid,
        board_revision: i64,
        items: Vec<(Uuid, i64)>,
        action: SelectionAction,
    },
    Root {
        id: Uuid,
        operation: Uuid,
        board_revision: i64,
        revision: i64,
        action: RootAction,
    },
    Group {
        id: String,
        board_revision: i64,
        restore: bool,
        /// Delete the group instead of archiving it. The host's group delete
        /// route also accepts a destination for its contained items.
        delete: bool,
        /// Delete only: `None` keeps the items with the deleted group for
        /// recovery; `Some` moves them to that group.
        move_items_to_group_id: Option<String>,
    },
}
#[derive(Clone)]
pub enum SelectionAction {
    Move(String),
    MoveToBoard {
        board: Uuid,
        group: String,
        mappings: Vec<ColumnMapping>,
    },
    Duplicate,
    ConvertToItem(String),
    ConvertToSubitem(Uuid),
    Archive,
    Delete,
}

/// An unset target creates an equivalent data column on the destination board.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnMapping {
    pub source_column_id: Uuid,
    pub target_column_id: Option<Uuid>,
}

/// A restore identifies the inventory it came from.
#[derive(Clone)]
pub enum RootAction {
    Archive,
    Restore,
    RestoreDeleted,
}
impl RootAction {
    fn path(&self) -> &'static str {
        match self {
            Self::Archive => "archive",
            Self::Restore => "restore",
            Self::RestoreDeleted => "restore-deleted",
        }
    }
}
impl TableCommand {
    pub fn method(&self) -> &'static str {
        if matches!(
            self,
            Self::GroupFields {
                revision: Some(_),
                ..
            } | Self::Move { .. }
        ) {
            "PUT"
        } else {
            "POST"
        }
    }
    pub fn path(&self) -> String {
        let suffix = match self {
            Self::GroupFields {
                id,
                revision: Some(_),
                ..
            } => format!("groups/{}", segment(id)),
            Self::GroupFields { .. } => "groups".into(),
            Self::GroupOrder { .. } => "group-order".into(),
            Self::Fold { .. } => return "/main-table-fold".into(),
            Self::Create { .. } => "items".into(),
            Self::Move { id, .. } => format!("items/{id}/group"),
            Self::Reorder { id, .. } => format!("items/{id}/reorder"),
            Self::Selection { action, .. } => format!(
                "items/{}",
                match action {
                    SelectionAction::Move(_) | SelectionAction::MoveToBoard { .. } => {
                        "move-selection"
                    }
                    SelectionAction::Duplicate => "duplicate-selection",
                    SelectionAction::ConvertToItem(_) => "convert-to-items",
                    SelectionAction::ConvertToSubitem(_) => "convert-to-subitems",
                    SelectionAction::Archive => "archive-selection",
                    SelectionAction::Delete => "delete-selection",
                }
            ),
            Self::Root { id, action, .. } => format!("items/{id}/{}", action.path()),
            Self::Group {
                id,
                restore,
                delete,
                ..
            } => format!(
                "groups/{}/{}",
                segment(id),
                if *delete {
                    "delete"
                } else if *restore {
                    "restore"
                } else {
                    "archive"
                }
            ),
        };
        format!("/main-table/{suffix}")
    }
    pub fn body(&self) -> Value {
        match self {
            Self::GroupFields {
                id,
                revision,
                board_revision,
                name,
                colour,
            } => {
                let mut body = json!({"board_revision":board_revision,"name":name,"colour":colour});
                if let Some(revision) = revision {
                    body["group_revision"] = json!(revision);
                } else {
                    body["id"] = json!(id);
                }
                body
            }
            Self::GroupOrder {
                board_revision,
                ids,
            } => json!({"board_revision":board_revision,"group_ids":ids}),
            Self::Fold {
                view_revision,
                ids,
                collapsed,
            } => json!({"view_revision":view_revision,"group_ids":ids,"collapsed":collapsed}),
            Self::Create {
                id,
                group,
                title,
                parent,
            } => {
                let mut body = json!({"id":id,"group_id":group,"title":title});
                if let Some(parent) = parent {
                    body["parent_item_id"] = json!(parent);
                }
                body
            }
            Self::Move {
                id: _,
                group,
                revision,
            } => json!({"group_id":group,"expected_revision":revision}),
            Self::Reorder { command, .. } => {
                serde_json::to_value(command).expect("serializable wire command")
            }
            Self::Selection {
                operation,
                board_revision,
                items,
                action,
            } => {
                let mut body = json!({"operation_id":operation,"board_revision":board_revision,"items":items.iter().map(|(id,revision)|json!({"id":id,"revision":revision})).collect::<Vec<_>>()});
                match action {
                    SelectionAction::Move(group) | SelectionAction::ConvertToItem(group) => {
                        body["group_id"] = json!(group);
                    }
                    SelectionAction::MoveToBoard {
                        board,
                        group,
                        mappings,
                    } => {
                        body["group_id"] = json!(group);
                        body["destination_board_id"] = json!(board);
                        body["column_mappings"] = json!(mappings);
                    }
                    SelectionAction::ConvertToSubitem(parent) => {
                        body["parent_item_id"] = json!(parent);
                    }
                    SelectionAction::Archive
                    | SelectionAction::Delete
                    | SelectionAction::Duplicate => {}
                }
                body
            }
            Self::Root {
                operation,
                board_revision,
                revision,
                ..
            } => {
                json!({"operation_id":operation,"board_revision":board_revision,"item_revision":revision})
            }
            Self::Group {
                board_revision,
                delete,
                move_items_to_group_id,
                ..
            } => {
                let mut body = json!({"board_revision":board_revision});
                // The delete route distinguishes keep (null) from a
                // destination group; archive and restore take no field.
                if *delete {
                    body["move_items_to_group_id"] = json!(move_items_to_group_id);
                }
                body
            }
        }
    }
    /// Validate command-bound identity before the caller reads accepted display state.
    pub fn acknowledge(&self, board: Uuid, saved: &Value) -> Result<(), EditError> {
        let valid = match self {
            Self::Create { id, .. } => {
                saved["id"] == json!(id)
                    && saved["group_id"]
                        .as_str()
                        .is_some_and(|group| !group.is_empty())
                    && saved["revision"].as_i64().is_some_and(|r| r > 0)
            }
            Self::Move { id, revision, .. } => {
                saved["id"] == json!(id)
                    && saved["group_id"]
                        .as_str()
                        .is_some_and(|group| !group.is_empty())
                    && saved["revision"]
                        .as_i64()
                        .is_some_and(|r| r > 0 && r >= *revision)
            }
            _ if saved["board_id"] != json!(board) => false,
            Self::GroupFields { id, .. } => saved["group_id"] == *id,
            Self::Group {
                id, board_revision, ..
            } => {
                saved["group_id"] == *id
                    && saved["board_revision"].as_i64() == board_revision.checked_add(1)
            }
            Self::GroupOrder { board_revision, .. } => {
                saved["board_revision"].as_i64() == board_revision.checked_add(1)
            }
            Self::Fold { view_revision, .. } => {
                saved["view_revision"].as_i64() == view_revision.checked_add(1)
            }
            Self::Reorder { id, command } => {
                saved["item_id"] == json!(id)
                    && saved["operation_id"] == self.body()["operation_id"]
                    && saved["operation_id"]
                        == serde_json::to_value(command).expect("wire command")["operation_id"]
            }
            Self::Root { id, operation, .. } => {
                saved["item_id"] == json!(id) && saved["operation_id"] == json!(operation)
            }
            Self::Selection {
                operation,
                items,
                action,
                ..
            } => {
                if saved["operation_id"] != json!(operation)
                    || matches!(action, SelectionAction::MoveToBoard { board, .. }
                        if saved["destination_board_id"] != json!(board))
                {
                    return Err(EditError::Transport);
                }
                let affected: Vec<Uuid> = serde_json::from_value(saved["affected_ids"].clone())
                    .map_err(|_| EditError::Transport)?;
                let returned_count = affected.len();
                let affected: HashSet<_> = affected.into_iter().collect();
                !affected.contains(&Uuid::nil())
                    && affected.len() == returned_count
                    && affected.len() == items.len()
                    && match action {
                        SelectionAction::Duplicate => {
                            items.iter().all(|(id, _)| !affected.contains(id))
                        }
                        _ => items.iter().all(|(id, _)| affected.contains(id)),
                    }
            }
        };
        if valid {
            Ok(())
        } else {
            Err(EditError::Transport)
        }
    }
}
fn segment(id: &str) -> String {
    id.bytes().map(|b| format!("%{b:02X}")).collect()
}

pub const SELECTION_EXPORT_CONTENT_TYPE: &str = "text/csv; charset=utf-8";
pub const MAXIMUM_SELECTION_EXPORT_BYTES: usize = 160 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct SelectionExportError(String);

impl SelectionExportError {
    pub fn from_body(body: &[u8]) -> Self {
        #[derive(Deserialize)]
        struct Frame {
            message: String,
        }
        serde_json::from_slice::<Frame>(body)
            .ok()
            .filter(|frame| !frame.message.trim().is_empty())
            .map(|frame| Self(frame.message))
            .unwrap_or_else(|| EditError::Transport.into())
    }

    pub fn into_message(self) -> String {
        self.0
    }
}

impl From<EditError> for SelectionExportError {
    fn from(_: EditError) -> Self {
        Self("The selected items could not be exported. Reload and retry.".into())
    }
}

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn export_selection(
        &self,
        board: Uuid,
        ids: &[Uuid],
    ) -> Result<Vec<u8>, SelectionExportError> {
        self.export_sheet(board, ids, "export", SELECTION_EXPORT_CONTENT_TYPE)
    }

    pub fn export_board_file(
        &self,
        board: Uuid,
        excel: bool,
    ) -> Result<Vec<u8>, SelectionExportError> {
        if excel {
            self.export_sheet(
                board,
                &[],
                "export.xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            )
        } else {
            self.export_sheet(board, &[], "export.csv", SELECTION_EXPORT_CONTENT_TYPE)
        }
    }

    fn export_sheet(
        &self,
        board: Uuid,
        ids: &[Uuid],
        endpoint: &str,
        content_type: &str,
    ) -> Result<Vec<u8>, SelectionExportError> {
        let request = self
            .http
            .post(format!("{}/api/boards/{board}/{endpoint}", self.origin()))
            .config()
            .http_status_as_error(false)
            .build();
        let mut response = self
            .authorize(request)
            .send_json(json!({"itemIds": ids}))
            .map_err(crate::request_error)?;
        if response.status().as_u16() != 200 {
            let body = response
                .body_mut()
                .with_config()
                .limit(4096)
                .read_to_vec()
                .unwrap_or_default();
            return Err(SelectionExportError::from_body(&body));
        }
        if response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            != Some(content_type)
        {
            return Err(EditError::Transport.into());
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAXIMUM_SELECTION_EXPORT_BYTES as u64)
            .read_to_vec()
            .map_err(|_| EditError::Transport)?;
        if bytes.is_empty() {
            return Err(EditError::Transport.into());
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_mapping_survives_graphql_and_checks_the_destination_receipt() {
        let source = Uuid::from_u128(1);
        let target = Uuid::from_u128(2);
        let operation = Uuid::from_u128(3);
        let item = Uuid::from_u128(4);
        let column = Uuid::from_u128(5);
        let command = TableCommand::Selection {
            operation,
            board_revision: 7,
            items: vec![(item, 13)],
            action: SelectionAction::MoveToBoard {
                board: target,
                group: "destination".into(),
                mappings: vec![ColumnMapping {
                    source_column_id: column,
                    target_column_id: None,
                }],
            },
        };
        let call = crate::gql::translate(
            command.method(),
            &format!("/navigation/boards/{source}{}", command.path()),
            Some(&command.body()),
        )
        .unwrap();
        assert_eq!(call.variables["action"], "MOVE");
        assert_eq!(
            serde_json::from_str::<Value>(call.variables["input"].as_str().unwrap()).unwrap(),
            json!({
                "operation_id": operation, "board_revision": 7,
                "items": [{"id": item, "revision": 13}], "group_id": "destination",
                "destination_board_id": target,
                "column_mappings": [{"source_column_id": column, "target_column_id": null}]
            })
        );
        let reply = json!({"data": {"changeItems": {
            "boardId": source, "operationId": operation, "affectedIds": [item],
            "destinationBoardId": target
        }}});
        let (mut receipt, _) = crate::gql::decode::<Value>(&call, &reply).unwrap();
        assert_eq!(command.acknowledge(source, &receipt), Ok(()));
        receipt["destination_board_id"] = json!(source);
        assert_eq!(
            command.acknowledge(source, &receipt),
            Err(EditError::Transport)
        );
    }

    #[test]
    fn duplicate_acknowledges_distinct_new_item_ids() {
        let board = Uuid::from_u128(1);
        let operation = Uuid::from_u128(2);
        let source = Uuid::from_u128(3);
        let copy = Uuid::from_u128(4);
        let command = TableCommand::Selection {
            operation,
            board_revision: 7,
            items: vec![(source, 13)],
            action: SelectionAction::Duplicate,
        };
        let mut reply =
            json!({"board_id": board, "operation_id": operation, "affected_ids": [copy]});
        assert_eq!(command.acknowledge(board, &reply), Ok(()));
        for rejected in [json!([source]), json!([copy, copy]), json!([Uuid::nil()])] {
            reply["affected_ids"] = rejected;
            assert_eq!(
                command.acknowledge(board, &reply),
                Err(EditError::Transport)
            );
        }
    }

    #[test]
    fn group_delete_route_carries_the_contained_item_destination() {
        let command = |move_to: Option<&str>| TableCommand::Group {
            id: "g".into(),
            board_revision: 7,
            restore: false,
            delete: true,
            move_items_to_group_id: move_to.map(str::to_owned),
        };
        let moved = command(Some("g-b"));
        assert!(moved.path().starts_with("/main-table/groups/"));
        assert!(moved.path().ends_with("/delete"));
        assert_eq!(
            moved.body(),
            json!({"board_revision":7,"move_items_to_group_id":"g-b"})
        );
        assert_eq!(
            command(None).body(),
            json!({"board_revision":7,"move_items_to_group_id":null})
        );

        let archive = TableCommand::Group {
            id: "g".into(),
            board_revision: 7,
            restore: false,
            delete: false,
            move_items_to_group_id: None,
        };
        assert!(archive.path().ends_with("/archive"));
        assert_eq!(archive.body(), json!({"board_revision":7}));
    }

    #[test]
    fn export_error_uses_the_server_message_or_the_default_fallback() {
        assert_eq!(
            SelectionExportError::from_body(
                br#"{"message":"Select distinct items to export.","code":"VALIDATION"}"#
            )
            .into_message(),
            "Select distinct items to export."
        );
        assert_eq!(
            SelectionExportError::from_body(b"unavailable").into_message(),
            "The selected items could not be exported. Reload and retry."
        );
    }
}
