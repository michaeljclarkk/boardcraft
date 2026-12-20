//! Shared operation request construction and reply validation.
//!
//! Every product operation names its HTTP method, route and JSON body exactly
//! once. Native `EditClient` methods and the browser transport both build a
//! [`RequestSpec`] here, then hand it to their platform transport to encode
//! the GraphQL envelope. Reply guards that depend on the submitted draft live
//! beside the request so each transport applies the same validation.

use crate::*;
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

fn json_body<T: Serialize>(value: &T) -> Result<Value, EditError> {
    serde_json::to_value(value).map_err(|_| EditError::InvalidDraft)
}

/// One transport-independent operation request.
#[derive(Clone, Debug, PartialEq)]
pub struct RequestSpec {
    pub method: &'static str,
    pub path: String,
    pub body: Option<Value>,
}

impl RequestSpec {
    pub fn new(method: &'static str, path: impl Into<String>, body: Option<Value>) -> Self {
        Self {
            method,
            path: path.into(),
            body,
        }
    }

    pub fn get(path: impl Into<String>) -> Self {
        Self::new("GET", path, None)
    }

    /// Serialize the body for a text-based browser request adapter.
    pub fn body_text(&self) -> Result<Option<String>, EditError> {
        self.body
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| EditError::Transport)
    }
}

pub mod account {
    use super::*;

    pub fn home(appearance: &str) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/home?appearance={appearance}"
        )))
    }

    pub fn theme(surface: &str, appearance: &str) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/theme?surface={surface}&appearance={appearance}"
        )))
    }

    pub fn set_theme_preference(
        surface: &str,
        preference: &str,
        appearance: &str,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            "/navigation/theme",
            Some(json!({
                "surface": surface,
                "preference": preference,
                "appearance": appearance,
            })),
        ))
    }

    pub fn pal_settings(edit: &PalEdit) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/pal-settings",
            Some(json_body(edit)?),
        ))
    }

    pub fn personal_settings(edit: Option<&PersonalEdit>) -> Result<RequestSpec, EditError> {
        let body = edit.map(json_body).transpose()?;
        let method = if body.is_some() { "PUT" } else { "GET" };
        Ok(RequestSpec::new(
            method,
            "/navigation/personal-settings",
            body,
        ))
    }

    pub fn personal_profile() -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get("/navigation/profile"))
    }

    pub fn save_profile_title(edit: &SaveProfileTitle) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            "/navigation/profile/title",
            Some(json_body(edit)?),
        ))
    }

    pub fn notification_settings() -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get("/navigation/notification-settings"))
    }

    pub fn save_notification_settings(
        edit: &SaveNotificationSettings,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            "/navigation/notification-settings",
            Some(json_body(edit)?),
        ))
    }
}

pub mod workspace {
    use super::*;

    pub fn list_boards() -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get("/navigation/boards"))
    }

    pub fn workspace_details(workspace: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/workspaces/{workspace}/details"
        )))
    }

    pub fn create_board(input: &CreateBoard) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/workspaces/{}/boards", input.workspace_id),
            Some(json_body(input)?),
        ))
    }

    pub fn board_record(board: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/record"
        )))
    }

    fn board_action<T: Serialize>(
        method: &'static str,
        board: Uuid,
        action: &str,
        input: &T,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            method,
            format!("/navigation/boards/{board}/{action}"),
            Some(json_body(input)?),
        ))
    }

    pub fn rename_board(board: Uuid, input: &RenameBoard) -> Result<RequestSpec, EditError> {
        board_action("PUT", board, "name", input)
    }

    pub fn change_board_state(
        board: Uuid,
        input: &ChangeBoardState,
    ) -> Result<RequestSpec, EditError> {
        board_action("PUT", board, "state", input)
    }

    pub fn set_board_folder(board: Uuid, input: &SetBoardFolder) -> Result<RequestSpec, EditError> {
        board_action("PUT", board, "folder", input)
    }

    pub fn move_board(board: Uuid, input: &MoveBoard) -> Result<RequestSpec, EditError> {
        board_action("PUT", board, "workspace", input)
    }

    pub fn set_board_template(
        board: Uuid,
        input: &SetBoardTemplate,
    ) -> Result<RequestSpec, EditError> {
        board_action("PUT", board, "template", input)
    }

    pub fn set_board_access(board: Uuid, input: &SetBoardAccess) -> Result<RequestSpec, EditError> {
        board_action("PUT", board, "type", input)
    }

    pub fn copy_board_structure(
        board: Uuid,
        input: &CopyBoardStructure,
    ) -> Result<RequestSpec, EditError> {
        board_action("POST", board, "duplicate", input)
    }

    pub fn archived_boards(workspace: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/workspaces/{workspace}/archived-boards"
        )))
    }

    pub fn set_board_favorite(board: Uuid, favorite: bool) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/boards/{board}/favorite"),
            Some(json!({ "favorite": favorite })),
        ))
    }

    pub fn record_board_visit(board: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/boards/{board}/visit"),
            Some(json!({})),
        ))
    }

    pub fn list_integrations(board: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/integrations"
        )))
    }

    pub fn save_integration(
        board: Uuid,
        input: &SaveBoardIntegration,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/boards/{board}/integrations"),
            Some(json_body(input)?),
        ))
    }

    /// Native and browser share the accepted acknowledgement rule.
    pub fn checked_accepted(accepted: bool) -> Result<(), EditError> {
        if accepted {
            Ok(())
        } else {
            Err(EditError::HostFault)
        }
    }

    pub fn checked_integrations(
        entries: Vec<BoardIntegration>,
        board: Uuid,
    ) -> Result<Vec<BoardIntegration>, EditError> {
        if entries
            .iter()
            .any(|entry| entry.id.is_nil() || entry.board_id != board)
        {
            return Err(EditError::HostFault);
        }
        Ok(entries)
    }

    pub fn checked_integration(
        entry: BoardIntegration,
        board: Uuid,
    ) -> Result<BoardIntegration, EditError> {
        if entry.id.is_nil() || entry.board_id != board {
            return Err(EditError::HostFault);
        }
        Ok(entry)
    }
}

pub mod directory {
    use super::*;

    pub fn list_users(query: &str) -> Result<RequestSpec, EditError> {
        let path = if query.is_empty() {
            "/navigation/users".to_owned()
        } else {
            format!("/navigation/users?q={}", encode_query(query))
        };
        Ok(RequestSpec::get(path))
    }

    pub fn list_tags(board: Uuid, query: &str) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/tags/{board}?q={}",
            encode_query(query)
        )))
    }

    pub fn directory(request: &teams::DirectoryRequest) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/directory",
            Some(json_body(request)?),
        ))
    }
}

pub mod global_search {
    use super::*;

    pub fn search(input: &GlobalSearchInput) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/search",
            Some(json!(input)),
        ))
    }

    pub fn export(input: &GlobalSearchInput) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/search/export",
            Some(json!(input)),
        ))
    }

    pub fn home() -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get("/navigation/search/home"))
    }

    pub fn save(id: Uuid, name: &str, input: &GlobalSearchInput) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            "/navigation/search/saved",
            Some(json!({ "id": id, "name": name, "input": input })),
        ))
    }

    pub fn delete_saved(id: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "DELETE",
            format!("/navigation/search/saved/{id}"),
            None,
        ))
    }

    pub fn remember_recent(input: &GlobalSearchInput) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            "/navigation/search/recent",
            Some(json!(input)),
        ))
    }

    pub fn clear_recent() -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "DELETE",
            "/navigation/search/recent",
            None,
        ))
    }

    pub fn set_toolbar_preference(value: bool) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            "/navigation/search/preference",
            Some(json!(value)),
        ))
    }

    pub fn suggestions(query: &str) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(search_choices_path(
            "suggestions",
            query,
            0,
        )))
    }

    pub fn workspace_choices(query: &str, offset: usize) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(search_choices_path(
            "workspaces",
            query,
            offset,
        )))
    }

    /// A saved-search change is acknowledged with `true`.
    pub fn checked_change(accepted: bool) -> Result<(), EditError> {
        if accepted {
            Ok(())
        } else {
            Err(EditError::HostFault)
        }
    }
}

pub mod quick_search {
    use super::*;

    pub fn search(query: &str, offset: usize) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(quick_search_path(query, offset)))
    }

    pub fn record_visit(
        kind: QuickSearchKind,
        id: Uuid,
        query: &str,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            "/navigation/quick-search/visit",
            Some(json!({ "kind": kind, "id": id, "query": query })),
        ))
    }

    pub fn checked_visit(accepted: bool) -> Result<(), EditError> {
        if accepted {
            Ok(())
        } else {
            Err(EditError::HostFault)
        }
    }
}

pub mod my_work {
    use super::*;

    pub fn read(input: &MyWorkInput) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "GET",
            "/navigation/my-work",
            Some(json_body(input)?),
        ))
    }

    pub fn save_preferences(input: &SaveMyWorkPreferences) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            "/navigation/my-work/preferences",
            Some(json_body(input)?),
        ))
    }

    pub fn create_groups(board: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/my-work/boards/{board}/groups"
        )))
    }

    pub fn create_item(input: &CreateMyWorkItem) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/my-work/items",
            Some(json_body(input)?),
        ))
    }
}

pub mod notifications {
    use super::*;

    pub fn list(unread_only: bool, before: Option<Uuid>) -> Result<RequestSpec, EditError> {
        let mut params = Vec::new();
        if unread_only {
            params.push("unread=1".to_string());
        }
        if let Some(id) = before {
            params.push(format!("before={id}"));
        }
        let suffix = if params.is_empty() {
            String::new()
        } else {
            format!("?{}", params.join("&"))
        };
        Ok(RequestSpec::get(format!(
            "/navigation/notifications{suffix}"
        )))
    }

    pub fn set_read(id: Uuid, read: bool) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/notifications/{id}/read"),
            Some(json!({ "read": read })),
        ))
    }

    pub fn read_batch(ids: Vec<Uuid>, undo: Option<String>) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/notifications/read-batch",
            Some(json!({ "ids": ids, "undo": undo })),
        ))
    }

    pub fn seen(ids: &[Uuid]) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/notifications/seen",
            Some(json!({ "ids": ids })),
        ))
    }

    pub fn mark_all_read() -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/notifications/read-all",
            Some(Value::Null),
        ))
    }

    pub fn delete(id: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "DELETE",
            format!("/navigation/notifications/{id}"),
            None,
        ))
    }
}

pub mod activity {
    use super::*;

    pub fn undo_board_log(board: Uuid, id: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/board-log/{board}/{id}/undo"),
            None,
        ))
    }

    pub fn board_log(board: Uuid, query: &BoardLogQuery) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(query.path(board, false)))
    }

    pub fn export_board_log(board: Uuid, query: &BoardLogQuery) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(query.path(board, true)))
    }

    pub fn captured_item_activity(
        board: Uuid,
        item: Uuid,
        offset: u32,
        search: &str,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(captured_activity_path(
            board, item, offset, search,
        )))
    }

    pub fn item_activity(board: Uuid, item: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/activity/{board}/{item}"
        )))
    }

    pub fn board_activity(board: Uuid, offset: i64, limit: i64) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/activity/{board}?offset={offset}&limit={limit}"
        )))
    }

    pub fn checked_item_activity(
        entries: Vec<ActivityEntry>,
        board: Uuid,
        item: Uuid,
    ) -> Result<Vec<ActivityEntry>, EditError> {
        if entries
            .iter()
            .any(|entry| entry.id.is_nil() || entry.board_id != board || entry.item_id != item)
        {
            return Err(EditError::HostFault);
        }
        Ok(entries)
    }

    pub fn checked_board_activity(
        entries: Vec<ActivityEntry>,
        board: Uuid,
    ) -> Result<Vec<ActivityEntry>, EditError> {
        if entries
            .iter()
            .any(|entry| entry.id.is_nil() || entry.board_id != board || entry.item_id.is_nil())
        {
            return Err(EditError::HostFault);
        }
        Ok(entries)
    }
}

pub mod archive {
    use super::*;

    pub fn recovery(board: Uuid, request: &RecoveryRequest) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(request.path(board)))
    }
}

pub mod automation {
    use super::*;

    pub fn catalog(board: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/automation/catalog"
        )))
    }

    pub fn rules(board: Uuid, archived: bool, offset: i64) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/automation/rules?archived={archived}&offset={offset}"
        )))
    }

    pub fn save(board: Uuid, input: &SaveAutomationRule) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/automation/rules"),
            Some(json_body(input)?),
        ))
    }

    pub fn resolve(board: Uuid, input: &ResolveAutomationRule) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!(
                "/navigation/boards/{board}/automation/rules/{}/resolve",
                input.id
            ),
            Some(json_body(input)?),
        ))
    }

    pub fn set_enabled(
        board: Uuid,
        id: &str,
        expected_revision: i64,
        enabled: bool,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/automation/rules/{id}/enabled"),
            Some(json!({ "expected_revision": expected_revision, "enabled": enabled })),
        ))
    }

    pub fn set_archived(
        board: Uuid,
        id: &str,
        expected_revision: i64,
        archived: bool,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/automation/rules/{id}/archived"),
            Some(json!({ "expected_revision": expected_revision, "archived": archived })),
        ))
    }

    pub fn history(
        board: Uuid,
        rule_id: Option<&str>,
        offset: i64,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/automation/history"),
            Some(json!({ "rule_id": rule_id, "offset": offset })),
        ))
    }
}

pub mod item_import {
    use super::*;

    pub fn monday_account_details(
        run_id: String,
        team: bool,
        search: String,
        offset: i32,
    ) -> Result<RequestSpec, ItemImportError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/monday-account/details",
            Some(json!({"runId":run_id,"team":team,"search":search,"offset":offset})),
        ))
    }

    pub fn monday_account_file(
        run_id: String,
        path: String,
    ) -> Result<RequestSpec, ItemImportError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/monday-account/file",
            Some(json!({"runId":run_id,"path":path})),
        ))
    }

    pub fn monday_account_catalog() -> Result<RequestSpec, ItemImportError> {
        Ok(RequestSpec::get("/navigation/monday-account/catalog"))
    }

    pub fn upload_monday_account_chunk(
        upload_id: Uuid,
        file_name: String,
        offset: u64,
        total: u64,
        bytes: Vec<u8>,
        cancel: bool,
    ) -> Result<RequestSpec, ItemImportError> {
        let body = account_chunk_body(upload_id, file_name, offset, total, bytes, cancel)?;
        Ok(RequestSpec::new(
            "POST",
            "/navigation/monday-account/chunk",
            Some(body),
        ))
    }

    pub fn monday_account_progress(
        cancel: bool,
        paused: Option<bool>,
    ) -> Result<RequestSpec, ItemImportError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/monday-account/progress",
            Some(json!({"cancel": cancel, "paused": paused})),
        ))
    }

    pub fn import_monday_account(
        file_name: &str,
        subdomain: &str,
        skip_existing: bool,
    ) -> Result<RequestSpec, ItemImportError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/monday-account",
            Some(json!({
                "fileName": file_name, "subdomain": subdomain, "skipExisting": skip_existing
            })),
        ))
    }

    pub fn read_item_import(
        board: Uuid,
        id: Uuid,
        header_row: u32,
        sheet: Option<&str>,
    ) -> Result<RequestSpec, ItemImportError> {
        Ok(RequestSpec::get(crate::gql::item_import_path(
            board, id, header_row, sheet,
        )))
    }

    pub fn recent_item_imports(board: Uuid) -> Result<RequestSpec, ItemImportError> {
        Ok(RequestSpec::get(format!(
            "/navigation/item-imports/{board}"
        )))
    }

    pub fn validate_item_import(
        board: Uuid,
        id: Uuid,
        expected_revision: i64,
        config: &ItemImportConfig,
        new_board_name: Option<&str>,
    ) -> Result<RequestSpec, EditError> {
        let value = serde_json::to_value(config).map_err(|_| EditError::InvalidDraft)?;
        Ok(RequestSpec::new(
            "POST",
            crate::gql::item_import_validation_path(board, id, expected_revision, new_board_name),
            Some(value),
        ))
    }

    pub fn apply_item_import(
        board: Uuid,
        id: Uuid,
        expected_revision: i64,
    ) -> Result<RequestSpec, ItemImportError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/item-imports/{board}/{id}/apply?revision={expected_revision}"),
            None,
        ))
    }

    pub fn checked(
        record: ItemImportRecord,
        expected_id: Uuid,
    ) -> Result<ItemImportRecord, ItemImportError> {
        record.checked(expected_id)
    }
}

pub mod columns {
    use super::*;

    pub fn extraction_availability() -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(
            "/navigation/columns/extraction-availability",
        ))
    }

    pub fn run_column_extraction(
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &ExtractionRequest,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/columns/{board}/{column}/{item}/run-extraction"),
            Some(json_body(input)?),
        ))
    }

    pub fn save_extracted_value(
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &SaveExtractedValue,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/columns/{board}/{column}/{item}/extracted-value"),
            Some(json_body(input)?),
        ))
    }

    pub fn time_tracking_history(
        board: Uuid,
        item: Uuid,
        column: Uuid,
        offset: u32,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/columns/{board}/{column}/{item}/time-sessions?offset={offset}"
        )))
    }

    pub fn change_time_session(
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &ChangeTimeSession,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/columns/{board}/{column}/{item}/time-sessions"),
            Some(json_body(input)?),
        ))
    }

    pub fn mirror_choices(board: Uuid, connection_column: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/columns/{board}/{connection_column}/mirror-choices"
        )))
    }

    pub fn read_columns(board: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!("/navigation/columns/{board}")))
    }

    pub fn column_structure(board: Uuid, include_retained: bool) -> Result<RequestSpec, EditError> {
        let suffix = if include_retained { "/selection" } else { "" };
        Ok(RequestSpec::get(format!(
            "/navigation/columns/{board}/structure{suffix}"
        )))
    }

    pub fn create_column(board: Uuid, input: &CreateColumn) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/columns/{board}"),
            Some(json_body(input)?),
        ))
    }

    pub fn reorder_columns(board: Uuid, input: &ReorderColumns) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/columns/{board}/order"),
            Some(json_body(input)?),
        ))
    }

    pub fn set_column_state(
        board: Uuid,
        column: Uuid,
        input: &SetColumnState,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/columns/{board}/{column}/state"),
            Some(json_body(input)?),
        ))
    }

    pub fn save_dropdown_options(
        board: Uuid,
        column: Uuid,
        input: &SaveDropdownOptions,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/columns/{board}/{column}/options"),
            Some(json_body(input)?),
        ))
    }

    pub fn run_button(
        board: Uuid,
        column: Uuid,
        item: Uuid,
        click_id: Uuid,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/columns/{board}/{column}/{item}/run"),
            Some(json!({"click_id": click_id})),
        ))
    }

    pub fn save_cell(
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: &CellEdit,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/columns/{board}/{column}/{item}"),
            Some(json_body(edit)?),
        ))
    }

    pub fn checked_created_column(
        table: ColumnTable,
        input: &CreateColumn,
    ) -> Result<ColumnTable, EditError> {
        let table = table.checked()?;
        if !table.columns.iter().any(|column| column.id == input.id) {
            return Err(EditError::Transport);
        }
        Ok(table)
    }

    pub fn checked_reordered_columns(
        table: ColumnTable,
        input: &ReorderColumns,
    ) -> Result<ColumnTable, EditError> {
        let table = table.checked()?;
        let expected = table
            .columns
            .iter()
            .map(|column| column.id)
            .collect::<Vec<_>>();
        if expected.as_slice() != input.column_ids.as_slice() {
            return Err(EditError::Transport);
        }
        Ok(table)
    }

    pub fn checked_column_state(
        table: ColumnTable,
        column: Uuid,
        input: &SetColumnState,
    ) -> Result<ColumnTable, EditError> {
        let table = table.checked()?;
        let present = table.columns.iter().any(|entry| entry.id == column);
        let hidden = table.hidden_columns.iter().any(|entry| entry.id == column);
        let valid = match input.state {
            ColumnState::Active => present && !hidden,
            ColumnState::Hidden => !present && hidden,
            ColumnState::Deleted => !present && !hidden,
        };
        if !valid {
            return Err(EditError::Transport);
        }
        Ok(table)
    }

    pub fn checked_dropdown_options(
        table: ColumnTable,
        column: Uuid,
    ) -> Result<ColumnTable, EditError> {
        let table = table.checked()?;
        if !table.columns.iter().any(|entry| entry.id == column) {
            return Err(EditError::Transport);
        }
        Ok(table)
    }

    pub fn checked_saved_cell(
        cell: TypedCell,
        column: Uuid,
        item: Uuid,
        edit: &CellEdit,
    ) -> Result<TypedCell, EditError> {
        let cell = cell.checked()?;
        if cell.column_id != column
            || cell.item_id != item
            || cell.revision < 1
            || cell.revision < edit.revision
            || cell.value.kind() != edit.value.kind()
        {
            return Err(EditError::Transport);
        }
        Ok(cell)
    }

    pub fn checked_extraction(
        result: ExtractionResult,
        input: &ExtractionRequest,
    ) -> Result<ExtractionResult, ExtractionError> {
        result.checked(input)
    }

    pub fn checked_extracted_cell(
        input: &SaveExtractedValue,
        item: Uuid,
        column: Uuid,
        cell: TypedCell,
    ) -> Result<TypedCell, ExtractionError> {
        input.checked_cell(item, column, cell)
    }

    pub fn checked_time_tracking_history(
        history: TrackedHistory,
    ) -> Result<TrackedHistory, EditError> {
        history.checked()
    }

    pub fn checked_time_session(
        outcome: TimeSessionOutcome,
        item: Uuid,
        column: Uuid,
    ) -> Result<TimeSessionOutcome, EditError> {
        outcome.checked(item, column)
    }
}

pub mod connections {
    use super::*;

    pub fn preview(board: Uuid, item: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/connections/{board}/preview/{item}"
        )))
    }

    pub fn boards(board: Uuid, search: &str, offset: u32) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/connections/{board}/boards?search={}&offset={offset}",
            encode_query(search)
        )))
    }

    pub fn items(
        board: Uuid,
        column: Uuid,
        target_board: Uuid,
        search: &str,
        offset: u32,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/connections/{board}/{column}/items?target_board={target_board}&search={}&offset={offset}",
            encode_query(search)
        )))
    }

    pub fn cell(board: Uuid, column: Uuid, item: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/connections/{board}/{column}/{item}"
        )))
    }

    pub fn save(
        board: Uuid,
        column: Uuid,
        item: Uuid,
        input: &SaveBoardConnections,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/connections/{board}/{column}/{item}"),
            Some(json_body(input)?),
        ))
    }

    pub fn checked_saved_cell(
        cell: ConnectionCell,
        input: &SaveBoardConnections,
    ) -> Result<ConnectionCell, EditError> {
        let cell = cell.checked()?;
        if cell.item_revision < input.item_revision || cell.column_revision != input.column_revision
        {
            return Err(EditError::Transport);
        }
        Ok(cell)
    }
}

pub mod conversations {
    use super::*;

    pub fn post_seen(request: &PostSeenRequest) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/conversations/seen",
            Some(json_body(request)?),
        ))
    }

    pub fn workspace_chats(skip: i32, take: i32, search: String) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/chats/list",
            Some(json!({"skip": skip, "take": take, "search": search})),
        ))
    }

    pub fn workspace_chat(
        workspace: Uuid,
        before: Option<i32>,
        take: i32,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/chats/read",
            Some(json!({"workspaceId": workspace, "beforeSequence": before, "take": take})),
        ))
    }

    pub fn send_workspace_chat_message(
        workspace: Uuid,
        client_id: Uuid,
        text: String,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/chats/send",
            Some(json!({"workspaceId": workspace, "clientMessageId": client_id, "text": text})),
        ))
    }

    pub fn delete_workspace_chat_message(
        workspace: Uuid,
        message: Uuid,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            "/navigation/chats/delete",
            Some(json!({"workspaceId": workspace, "messageId": message})),
        ))
    }

    pub fn read_linked_update(
        board: Uuid,
        item: Uuid,
        post: Uuid,
    ) -> Result<RequestSpec, EditError> {
        if board.is_nil() || item.is_nil() || post.is_nil() {
            return Err(EditError::InvalidDraft);
        }
        Ok(RequestSpec::get(format!(
            "/navigation/conversations/{board}/{item}/linked?post_id={post}"
        )))
    }

    pub fn item_update_email(board: Uuid, item: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/conversations/{board}/{item}/email"),
            None,
        ))
    }

    pub fn read_conversation(
        board: Uuid,
        item: Uuid,
        offset: u32,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/conversations/{board}/{item}?offset={offset}"
        )))
    }

    pub fn read_conversation_replies(
        board: Uuid,
        item: Uuid,
        root: Uuid,
        offset: u32,
    ) -> Result<RequestSpec, EditError> {
        if board.is_nil() || item.is_nil() || root.is_nil() {
            return Err(EditError::InvalidDraft);
        }
        Ok(RequestSpec::get(format!(
            "/navigation/conversations/{board}/{item}/replies?root_id={root}&offset={offset}"
        )))
    }

    pub fn save_post_path(board: Uuid, item: Uuid) -> String {
        format!("/navigation/conversations/{board}/{item}")
    }

    pub fn save_post_upload_path(
        board: Uuid,
        item: Uuid,
        input: &SavePost,
    ) -> Result<String, EditError> {
        input.validate()?;
        Ok(save_post_path(board, item))
    }

    pub fn save_post(board: Uuid, item: Uuid, input: &SavePost) -> Result<RequestSpec, EditError> {
        input.validate()?;
        Ok(RequestSpec::new(
            "POST",
            save_post_path(board, item),
            Some(json_body(input)?),
        ))
    }

    pub fn change_post(
        board: Uuid,
        item: Uuid,
        input: &ChangePost,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/conversations/{board}/{item}/change"),
            Some(json_body(input)?),
        ))
    }
}

pub mod scheduled {
    use super::*;

    pub fn read_scheduled_updates(
        board: Uuid,
        item: Uuid,
        offset: u32,
    ) -> Result<RequestSpec, EditError> {
        if board.is_nil() || item.is_nil() {
            return Err(EditError::InvalidDraft);
        }
        Ok(RequestSpec::get(format!(
            "/navigation/conversations/{board}/{item}/scheduled?offset={offset}"
        )))
    }

    pub fn cancel(
        board: Uuid,
        item: Uuid,
        id: Uuid,
        revision: u32,
    ) -> Result<RequestSpec, EditError> {
        if board.is_nil() || item.is_nil() || id.is_nil() {
            return Err(EditError::InvalidDraft);
        }
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/conversations/{board}/{item}/scheduled/cancel"),
            Some(json!({"id": id, "revision": revision})),
        ))
    }

    pub fn retry(
        board: Uuid,
        item: Uuid,
        id: Uuid,
        revision: u32,
        scheduled_at: String,
    ) -> Result<RequestSpec, EditError> {
        if board.is_nil() || item.is_nil() || id.is_nil() {
            return Err(EditError::InvalidDraft);
        }
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/conversations/{board}/{item}/scheduled/retry"),
            Some(json!({
                "id": id, "revision": revision, "scheduled_at": scheduled_at
            })),
        ))
    }

    pub fn publish(
        board: Uuid,
        item: Uuid,
        id: Uuid,
        revision: u32,
    ) -> Result<RequestSpec, EditError> {
        if board.is_nil() || item.is_nil() || id.is_nil() {
            return Err(EditError::InvalidDraft);
        }
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/conversations/{board}/{item}/scheduled/publish"),
            Some(json!({"id": id, "revision": revision})),
        ))
    }

    pub fn edit(
        board: Uuid,
        item: Uuid,
        id: Uuid,
        expected_revision: u32,
        html: String,
        format: String,
    ) -> Result<RequestSpec, EditError> {
        if board.is_nil() || item.is_nil() || id.is_nil() {
            return Err(EditError::InvalidDraft);
        }
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/conversations/{board}/{item}/scheduled/edit"),
            Some(json!({
                "id": id, "expected_revision": expected_revision, "html": html, "format": format
            })),
        ))
    }

    pub fn schedule_post_path(
        board: Uuid,
        item: Uuid,
        input: &SchedulePostInput,
    ) -> Result<String, EditError> {
        if board.is_nil() || item.is_nil() {
            return Err(EditError::InvalidDraft);
        }
        input.validate()?;
        Ok(format!(
            "/navigation/conversations/{board}/{item}/scheduled"
        ))
    }

    pub fn schedule_post(
        board: Uuid,
        item: Uuid,
        input: &SchedulePostInput,
    ) -> Result<RequestSpec, EditError> {
        let path = schedule_post_path(board, item, input)?;
        Ok(RequestSpec::new("POST", path, Some(json_body(input)?)))
    }
}

pub mod files {
    use super::*;

    pub fn read_item_files(board: Uuid, item: Uuid, offset: u32) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/item-files/{board}/{item}?offset={offset}"
        )))
    }

    pub fn remove_item_file(
        board: Uuid,
        item: Uuid,
        file: Uuid,
        item_revision: i64,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "DELETE",
            format!("/navigation/item-files/{board}/{item}/{file}"),
            Some(json!({"item_revision":item_revision})),
        ))
    }

    pub fn read_files(
        board: Uuid,
        column: Uuid,
        item: Uuid,
        offset: u32,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/files/{board}/{column}/{item}?offset={offset}"
        )))
    }

    pub fn remove_file(
        board: Uuid,
        column: Uuid,
        item: Uuid,
        file: Uuid,
        input: &RemoveColumnFile,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "DELETE",
            format!("/navigation/files/{board}/{column}/{item}/{file}"),
            Some(json_body(input)?),
        ))
    }

    pub fn item_file_path(board: Uuid, item: Uuid, file: Uuid) -> String {
        format!("/navigation/item-files/{board}/{item}/{file}")
    }

    pub fn file_path(board: Uuid, column: Uuid, item: Uuid, file: Uuid) -> String {
        format!("/navigation/files/{board}/{column}/{item}/{file}")
    }

    pub fn checked_uploaded_item_file(
        entry: FileEntry,
        input: &UploadItemFile,
    ) -> Result<FileEntry, EditError> {
        let entry = entry.checked()?;
        if entry.id != input.id
            || entry.size != input.content.len() as u64
            || entry.post_id.is_some()
        {
            return Err(EditError::Transport);
        }
        Ok(entry)
    }

    pub fn checked_uploaded_file(
        entry: FileEntry,
        input: &UploadColumnFile,
    ) -> Result<FileEntry, EditError> {
        let entry = entry.checked()?;
        if entry.id != input.id || entry.size != input.content.len() as u64 {
            return Err(EditError::Transport);
        }
        Ok(entry)
    }

    pub fn checked_removed(accepted: bool) -> Result<(), EditError> {
        if accepted {
            Ok(())
        } else {
            Err(EditError::Transport)
        }
    }
}

pub mod status {
    use super::*;

    pub fn read_status_labels(board: Uuid, column: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/status/{board}/{column}/labels"
        )))
    }

    pub fn save_status_label(
        board: Uuid,
        column: Uuid,
        key: &str,
        edit: &StatusLabelEdit,
    ) -> Result<RequestSpec, EditError> {
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(EditError::InvalidDraft);
        }
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/status/{board}/{column}/labels/{key}"),
            Some(json_body(edit)?),
        ))
    }

    pub fn read_status(board: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!("/navigation/status/{board}")))
    }

    pub fn read_status_defaults() -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get("/navigation/status-defaults"))
    }

    pub fn save_status_defaults(input: &SaveStatusDefaults) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            "/navigation/status-defaults",
            Some(json_body(input)?),
        ))
    }

    pub fn set_status(
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: &StatusEdit,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/status/{board}/{column}/{item}"),
            Some(json_body(edit)?),
        ))
    }

    pub fn checked_status(table: StatusTable) -> Result<StatusTable, EditError> {
        if table.cells.iter().any(|cell| cell.revision < 1) {
            return Err(EditError::Transport);
        }
        Ok(table)
    }

    pub fn checked_status_labels(
        labels: StatusLabels,
        column: Uuid,
    ) -> Result<StatusLabels, EditError> {
        if labels.column_id != column {
            return Err(EditError::Transport);
        }
        Ok(labels)
    }

    pub fn checked_status_cell(
        saved: StatusCell,
        item: Uuid,
        edit: &StatusEdit,
    ) -> Result<StatusCell, EditError> {
        if saved.item_id != item || saved.revision < 1 || saved.revision < edit.revision {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }

    pub fn checked_status_defaults(defaults: StatusDefaults) -> Result<StatusDefaults, EditError> {
        crate::checked_status_defaults(defaults)
    }

    pub fn checked_saved_status_defaults(
        input: &SaveStatusDefaults,
        saved: StatusDefaults,
    ) -> Result<StatusDefaults, EditError> {
        input
            .clone()
            .checked(&crate::checked_status_defaults(saved)?)
    }
}

pub mod views {
    use super::*;

    pub fn read_view_catalog(board: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/views/catalogue"
        )))
    }

    pub fn save_board_view(board: Uuid, input: &SaveBoardView) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/boards/{board}/views"),
            Some(json_body(input)?),
        ))
    }

    pub fn duplicate_board_view(
        board: Uuid,
        view: Uuid,
        input: &DuplicateView,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/views/{view}/duplicate"),
            Some(json_body(input)?),
        ))
    }

    pub fn delete_board_view(
        board: Uuid,
        view: Uuid,
        input: &DeleteView,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "DELETE",
            format!("/navigation/boards/{board}/views/{view}"),
            Some(json_body(input)?),
        ))
    }

    pub fn select_board_view(board: Uuid, view: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/views/{view}/select"),
            None,
        ))
    }

    pub fn reorder_board_views(
        board: Uuid,
        input: &ReorderViews,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/views/reorder"),
            Some(json_body(input)?),
        ))
    }

    pub fn save_board_form(board: Uuid, input: &SaveVisualView) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/boards/{board}/visual-views"),
            Some(json_body(input)?),
        ))
    }

    pub fn submit_board_form_path(board: Uuid, view: Uuid) -> String {
        format!("/navigation/boards/{board}/views/{view}/form-submissions")
    }

    pub fn validate_submit_board_form(input: &SubmitBoardForm) -> Result<(), EditError> {
        if input.submission_id.is_nil() || input.expected_revision < 1 {
            return Err(EditError::InvalidDraft);
        }
        Ok(())
    }

    pub fn submit_board_form(
        board: Uuid,
        view: Uuid,
        input: &SubmitBoardForm,
    ) -> Result<RequestSpec, EditError> {
        validate_submit_board_form(input)?;
        Ok(RequestSpec::new(
            "POST",
            submit_board_form_path(board, view),
            Some(json_body(input)?),
        ))
    }

    pub fn read_view_facets(
        board: Uuid,
        query: &ViewFacetsQuery,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/view-facets"),
            Some(json_body(query)?),
        ))
    }

    pub fn read_view_principals(
        board: Uuid,
        retained: &[String],
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/view-principals"),
            Some(json!({"retained_ids": retained})),
        ))
    }

    pub fn read_map_report(
        board: Uuid,
        view: Uuid,
        query: &MapQuery,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/views/{view}/map"),
            Some(json_body(query)?),
        ))
    }

    pub fn save_map_view(board: Uuid, input: &SaveMapView) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/boards/{board}/map-views"),
            Some(json_body(input)?),
        ))
    }

    pub fn read_chart_report(
        board: Uuid,
        view: Uuid,
        query: &VisualQuery,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/views/{view}/charts"),
            Some(json_body(query)?),
        ))
    }

    pub fn read_visual_report(
        board: Uuid,
        view: Uuid,
        query: &VisualQuery,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/views/{view}/visual"),
            Some(json_body(query)?),
        ))
    }

    pub fn save_visual_view(board: Uuid, input: &SaveVisualView) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/boards/{board}/visual-views"),
            Some(json_body(input)?),
        ))
    }

    pub fn create_kanban_item(
        board: Uuid,
        view: Uuid,
        input: &CreateKanbanItem,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/views/{view}/kanban/items"),
            Some(json_body(input)?),
        ))
    }

    pub fn checked_saved_board_view(
        saved: SavedView,
        board: Uuid,
        input: &SaveBoardView,
    ) -> Result<SavedView, EditError> {
        if saved.board_id != board
            || saved.id != input.id
            || (input.expected_revision != 0 && saved.kind != input.kind)
            || saved.revision < 1
        {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }

    pub fn checked_duplicate_board_view(
        saved: SavedView,
        board: Uuid,
        view: Uuid,
        input: &DuplicateView,
    ) -> Result<SavedView, EditError> {
        if saved.board_id != board
            || saved.id != input.new_id
            || saved.id == view
            || saved.revision < 1
        {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }

    pub fn checked_selected_board_view(
        catalog: ViewCatalog,
        board: Uuid,
        view: Uuid,
    ) -> Result<ViewCatalog, EditError> {
        let catalog = catalog.checked(board)?;
        if catalog.selected_view_id != view {
            return Err(EditError::Transport);
        }
        Ok(catalog)
    }

    pub fn checked_reordered_board_views(
        catalog: ViewCatalog,
        board: Uuid,
        input: &ReorderViews,
    ) -> Result<ViewCatalog, EditError> {
        let catalog = catalog.checked(board)?;
        if catalog
            .views
            .iter()
            .map(|view| view.id)
            .ne(input.ids.iter().copied())
        {
            return Err(EditError::Transport);
        }
        Ok(catalog)
    }

    pub fn checked_saved_board_form(
        saved: SavedView,
        input: &SaveVisualView,
    ) -> Result<SavedView, EditError> {
        if saved.id != input.id
            || saved.revision < 1
            || saved.kind != ViewKind::Form
            || saved
                .settings
                .as_ref()
                .and_then(|settings| settings.form.as_ref())
                .is_none()
        {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }

    pub fn checked_submitted_board_form(
        result: BoardFormResult,
        board: Uuid,
        view: Uuid,
        input: &SubmitBoardForm,
    ) -> Result<BoardFormResult, BoardFormError> {
        result
            .checked(board, view, input)
            .map_err(BoardFormError::from)
    }

    pub fn checked_map_report(
        report: MapReport,
        board: Uuid,
        view: Uuid,
    ) -> Result<MapReport, EditError> {
        if report.board_id != board || report.view_id != view || report.view_revision < 1 {
            return Err(EditError::Transport);
        }
        Ok(report)
    }

    pub fn checked_chart_report(
        report: ChartReport,
        board: Uuid,
        view: Uuid,
    ) -> Result<ChartReport, EditError> {
        if report.board_id != board
            || report.view_id != view
            || report.view_revision < 1
            || report.board_revision < 1
            || report.saved_view.id != view
            || report.saved_view.revision != report.view_revision
            || report.saved_view.kind != ViewKind::Charts
            || report.saved_view.settings.is_none()
        {
            return Err(EditError::Transport);
        }
        Ok(report)
    }

    pub fn checked_visual_report(
        report: VisualReport,
        board: Uuid,
        view: Uuid,
    ) -> Result<VisualReport, EditError> {
        if report.board_id != board
            || report.view_id != view
            || report.view_revision < 1
            || report.board_revision < 1
            || report.saved_view.id != view
            || report.saved_view.revision != report.view_revision
            || !matches!(
                report.saved_view.kind,
                ViewKind::Kanban | ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt
            )
            || report.saved_view.settings.is_none()
        {
            return Err(EditError::Transport);
        }
        Ok(report)
    }

    pub fn checked_saved_map_view(
        saved: SavedView,
        input: &SaveMapView,
    ) -> Result<SavedView, EditError> {
        if saved.id != input.id
            || saved.kind != ViewKind::Map
            || !saved.shared
            || saved.revision < 1
        {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }

    pub fn checked_saved_visual_view(
        saved: SavedView,
        input: &SaveVisualView,
    ) -> Result<SavedView, EditError> {
        if saved.id != input.id || saved.kind != input.kind || !saved.shared || saved.revision < 1 {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }

    pub fn checked_created_kanban_item(
        saved: SavedItem,
        input: &CreateKanbanItem,
    ) -> Result<SavedItem, EditError> {
        if saved.id != input.id || saved.revision < 1 {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }
}

pub mod table {
    use super::*;

    /// The board snapshot shared by selected-board and main-table reads.
    pub fn snapshot(board: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!("/navigation/boards/{board}")))
    }

    pub fn main_table(board: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/main-table"
        )))
    }

    pub fn table_structure(
        board: Uuid,
        search: &str,
        filters: &ViewFilters,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/main-table/structure?{}",
            filters.main_table_query(search)
        )))
    }

    pub fn table_window(
        board: Uuid,
        offset: usize,
        limit: usize,
        search: &str,
        filters: &ViewFilters,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/main-table/window/{offset}/{limit}?{}",
            filters.main_table_query(search)
        )))
    }

    pub fn projected_table_item(
        board: Uuid,
        item: Uuid,
        search: &str,
        filters: &ViewFilters,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/main-table/window/0/1?{}&item={item}",
            filters.main_table_query(search)
        )))
    }

    pub fn group_selection(
        board: Uuid,
        group: &str,
        search: &str,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/main-table/group-selection?group={}&search={}",
            encode_query(group),
            encode_query(search)
        )))
    }

    pub fn range_selection(
        board: Uuid,
        anchor: Uuid,
        target: Uuid,
        search: &str,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/main-table/range-selection?anchor={anchor}&target={target}&search={}",
            encode_query(search)
        )))
    }

    pub fn read_table_structure(
        board: Uuid,
        query: &TableViewQuery,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/main-table/structure"),
            Some(json_body(query)?),
        ))
    }

    pub fn read_table_window(
        board: Uuid,
        query: &TableViewQuery,
        offset: usize,
        limit: usize,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/main-table/window/{offset}/{limit}"),
            Some(json_body(query)?),
        ))
    }

    pub fn read_projected_table_view_item(
        board: Uuid,
        query: &TableViewQuery,
        item: Uuid,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!("/navigation/boards/{board}/main-table/window/0/1?item={item}"),
            Some(json_body(query)?),
        ))
    }

    pub fn read_table_group_selection(
        board: Uuid,
        query: &TableViewQuery,
        group: &str,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!(
                "/navigation/boards/{board}/main-table/group-selection?group={}",
                encode_query(group)
            ),
            Some(json_body(query)?),
        ))
    }

    pub fn read_table_range_selection(
        board: Uuid,
        query: &TableViewQuery,
        anchor: Uuid,
        target: Uuid,
    ) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "POST",
            format!(
                "/navigation/boards/{board}/main-table/range-selection?anchor={anchor}&target={target}"
            ),
            Some(json_body(query)?),
        ))
    }

    pub fn command(board: Uuid, command: &TableCommand) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            command.method(),
            format!("/navigation/boards/{board}{}", command.path()),
            Some(command.body()),
        ))
    }

    pub fn rename_item(board: Uuid, item: Uuid, edit: &NameEdit) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::new(
            "PUT",
            format!("/navigation/boards/{board}/items/{item}/name"),
            Some(json_body(edit)?),
        ))
    }

    pub fn name_for_retry(board: Uuid, item: Uuid) -> Result<RequestSpec, EditError> {
        Ok(RequestSpec::get(format!(
            "/navigation/boards/{board}/items/{item}/name"
        )))
    }

    pub fn checked_name_for_retry(
        row: SavedItem,
        editable: bool,
        item: Uuid,
    ) -> Result<SavedItem, EditError> {
        if !editable {
            return Err(EditError::PermissionDenied);
        }
        if row.id != item || row.revision < 1 {
            return Err(EditError::Transport);
        }
        Ok(row)
    }

    pub fn checked_snapshot(
        groups: Vec<MainTableGroup>,
        meta: Meta,
    ) -> Result<MainTableRead, EditError> {
        MainTableRead::from_response(
            groups,
            meta.board_revision()?,
            meta.view_revision()?,
            meta.editable,
            meta.manageable,
        )
    }

    pub fn checked_structure_snapshot(
        groups: Vec<MainTableGroup>,
        meta: Meta,
    ) -> Result<MainTableRead, EditError> {
        Ok(MainTableRead::from_structure_response(
            groups,
            meta.board_revision()?,
            meta.view_revision()?,
            meta.editable,
            meta.manageable,
        )?
        .with_search_revision(meta.search_revision))
    }
}

pub mod exports {
    use super::*;

    /// Route and response content type for a board or selection export.
    pub fn sheet(board: Uuid, excel: Option<bool>) -> (String, &'static str) {
        let (endpoint, content_type) = match excel {
            None => ("export", crate::SELECTION_EXPORT_CONTENT_TYPE),
            Some(false) => ("export.csv", crate::SELECTION_EXPORT_CONTENT_TYPE),
            Some(true) => (
                "export.xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            ),
        };
        (format!("/api/boards/{board}/{endpoint}"), content_type)
    }

    pub fn sheet_body(ids: &[Uuid]) -> Value {
        json!({"itemIds": ids})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_body_text_preserves_null_objects_and_absent_bodies() {
        assert_eq!(RequestSpec::get("/x").body_text().unwrap(), None);
        assert_eq!(
            RequestSpec::new("POST", "/x", Some(Value::Null))
                .body_text()
                .unwrap()
                .as_deref(),
            Some("null")
        );
        assert_eq!(
            RequestSpec::new("PUT", "/x", Some(json!({})))
                .body_text()
                .unwrap()
                .as_deref(),
            Some("{}")
        );
    }

    #[test]
    fn notification_list_keeps_unread_then_before_query_order() {
        let before = Uuid::from_u128(7);
        assert_eq!(
            notifications::list(false, None).unwrap().path,
            "/navigation/notifications"
        );
        assert_eq!(
            notifications::list(true, Some(before)).unwrap().path,
            format!("/navigation/notifications?unread=1&before={before}")
        );
        assert_eq!(
            notifications::list(false, Some(before)).unwrap().path,
            format!("/navigation/notifications?before={before}")
        );
    }

    #[test]
    fn status_label_keys_and_scheduled_nil_checks_are_transport_rules() {
        let edit = StatusLabelEdit::default();
        assert_eq!(
            status::save_status_label(Uuid::nil(), Uuid::nil(), "bad/key", &edit),
            Err(EditError::InvalidDraft)
        );
        assert!(status::save_status_label(Uuid::nil(), Uuid::nil(), "ok-key", &edit).is_ok());
        let input = SchedulePostInput {
            id: Uuid::from_u128(2),
            parent_id: None,
            expected_revision: 1,
            html: String::new(),
            format: String::new(),
            scheduled_at: String::new(),
            attachments: Vec::new(),
        };
        assert_eq!(
            scheduled::schedule_post(Uuid::nil(), Uuid::from_u128(1), &input),
            Err(EditError::InvalidDraft)
        );
    }

    #[test]
    fn export_routes_match_board_selection_and_excel_variants() {
        let board = Uuid::from_u128(9);
        assert_eq!(
            exports::sheet(board, None),
            (
                format!("/api/boards/{board}/export"),
                crate::SELECTION_EXPORT_CONTENT_TYPE
            )
        );
        assert_eq!(
            exports::sheet(board, Some(false)),
            (
                format!("/api/boards/{board}/export.csv"),
                crate::SELECTION_EXPORT_CONTENT_TYPE
            )
        );
        assert_eq!(
            exports::sheet(board, Some(true)),
            (
                format!("/api/boards/{board}/export.xlsx"),
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            )
        );
        assert_eq!(exports::sheet_body(&[]), json!({"itemIds": []}));
    }
}
