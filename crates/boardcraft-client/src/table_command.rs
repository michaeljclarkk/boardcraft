use crate::*;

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
            serde_json::from_str::<serde_json::Value>(call.variables["input"].as_str().unwrap())
                .unwrap(),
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
        let (mut receipt, _) = crate::gql::decode::<serde_json::Value>(&call, &reply).unwrap();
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
