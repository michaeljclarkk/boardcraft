//! The GraphQL operation contract shared by the native and browser transports.
//!
//! Every product read or write the shared UI performs is one GraphQL operation.
//! The transports name that operation, its variables and the JSON payload field;
//! the host owns the operation's authorization and store rules.
//!
//! The operation table below is a temporary transport adapter: call sites still
//! identify their work by the path they used before the migration. Retiring the
//! path keys and building documents at each call site is a later cleanup; until
//! then there is one table, not two implementations.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::{
    ColumnSaveError, EditError, ExtractionError, ItemImportConfig, ItemImportDuplicates,
    ItemImportError, SavedStatusLabel, StatusLabelRevisions, TimeSessionOutcome, ViewFilters,
};

#[derive(Clone)]
pub struct Call {
    /// GraphQL field the transport must read from `data`.
    pub field: &'static str,
    pub document: String,
    pub variables: Value,
}

impl Call {
    /// A cross-board scan includes the visible cells and conversation bodies.
    /// Keep ordinary reads on the transport's short deadline.
    pub fn search_timeout(&self) -> Option<std::time::Duration> {
        // Account publication runs synchronously. Progress and cancellation
        // use independent requests with the ordinary short deadline.
        if self.field == "importMondayAccount" {
            return Some(std::time::Duration::from_secs(3600));
        }
        let search = match self.field {
            "globalSearchJson" | "exportGlobalSearchJson" => true,
            "board" | "mainTableWindow" => {
                self.variables["search"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
                    || self.variables["viewSettings"]
                        .as_str()
                        .is_some_and(|settings| {
                            serde_json::from_str::<Value>(settings)
                                .ok()
                                .is_some_and(|v| {
                                    v["search"].as_str().is_some_and(|s| !s.is_empty())
                                })
                        })
            }
            _ => false,
        };
        search.then(|| std::time::Duration::from_secs(90))
    }
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Call")
            .field("field", &self.field)
            .field("document", &self.document)
            .finish_non_exhaustive()
    }
}

/// Both transports measure the encoded GraphQL body including the attachment.
pub fn post_upload(path: &str, input: &impl serde::Serialize) -> Result<(Call, String), EditError> {
    let body = serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?;
    let call = translate("POST", path, Some(&body))?;
    drop(body);
    #[derive(serde::Serialize)]
    struct Payload<'a> {
        query: &'a str,
        variables: &'a Value,
    }
    let payload = serde_json::to_string(&Payload {
        query: &call.document,
        variables: &call.variables,
    })
    .map_err(|_| EditError::InvalidDraft)?;
    Ok((call, payload))
}

/// Response metadata the HTTP headers used to carry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub editable: bool,
    pub manageable: bool,
    pub board_revision: Option<i64>,
    pub view_revision: Option<i64>,
    pub search_revision: Option<Uuid>,
}

impl Meta {
    pub fn board_revision(&self) -> Result<i64, EditError> {
        self.board_revision.ok_or(EditError::Transport)
    }

    pub fn view_revision(&self) -> Result<i64, EditError> {
        self.view_revision.ok_or(EditError::Transport)
    }
}

/// Build the GraphQL document and variables for one operation.
pub fn translate(method: &str, path: &str, body: Option<&Value>) -> Result<Call, EditError> {
    build(method, path, body, None)
}

/// Build an operation from a raw request body. Validation of the body belongs
/// to the host, so a malformed draft reaches the resolver as the operation's
/// `input` instead of being rejected by the transport.
pub fn translate_text(method: &str, path: &str, body: Option<&str>) -> Result<Call, EditError> {
    let parsed = body.and_then(|body| serde_json::from_str::<Value>(body).ok());
    build(method, path, parsed.as_ref(), body)
}

fn build(
    method: &str,
    path: &str,
    body: Option<&Value>,
    raw: Option<&str>,
) -> Result<Call, EditError> {
    let input_text: Option<String> = match raw {
        Some(raw) => Some(raw.to_owned()),
        None => body.map(Value::to_string),
    };
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let parts: Vec<&str> = path
        .trim_start_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let query = Query::parse(query)?;
    let segments = parts.as_slice();
    let method = method.to_ascii_uppercase();
    match (method.as_str(), segments) {
        ("POST", ["navigation", "monday-account", "file"]) => call("mondayAccountFile", "query", &[("runId", "String!"), ("path", "String!")], &[], body.cloned()),
        ("POST", ["navigation", "monday-account", "details"]) => call("mondayAccountDetails", "query", &[("runId", "String!"), ("team", "Boolean!"), ("search", "String!"), ("offset", "Int!")], &[], body.cloned()),
        ("GET", ["navigation", "monday-account", "catalog"]) => call("mondayAccountCatalog", "query", &[], &[], None),
        ("POST", ["navigation", "monday-account", "chunk"]) => call("uploadMondayAccountChunk", "mutation", &[("uploadId", "String!"), ("fileName", "String!"), ("offset", "String!"), ("total", "String!"), ("contentBase64", "String!"), ("cancel", "Boolean!")], &[], body.cloned()),
        ("GET", ["navigation", "boards"]) => call("navigation", "query", &[], &[], None),
        ("POST", ["navigation", "monday-account", "progress"]) => call(
            "mondayAccountProgress",
            "mutation",
            &[("cancel", "Boolean!"), ("paused", "Boolean")],
            &[],
            body.cloned(),
        ),
        ("POST", ["navigation", "monday-account"]) => call(
            "importMondayAccount",
            "mutation",
            &[
                ("fileName", "String!"),
                ("subdomain", "String!"),
                ("skipExisting", "Boolean!"),
            ],
            &[],
            body.cloned(),
        ),
        ("GET", ["navigation", "item-imports", board]) => {
            board_call(board, "csvImports", "query", "boardId")
        }
        ("GET", ["navigation", "item-imports", board, id]) => call(
            "csvImport",
            "query",
            &[("boardId", "UUID!"), ("id", "UUID!"), ("headerRow", "Int!"), ("sheet", "String")],
            &[],
            Some(json!({
                "boardId": board, "id": id, "headerRow": query.int("header_row", 1)?,
                "sheet": query.get("sheet"),
            })),
        ),
        ("POST", ["navigation", "item-imports", board, id, "validate"]) => call(
            "validateItemImport",
            "mutation",
            &[("input", "ValidateItemImportInput!"), ("newBoardName", "String")],
            &[],
            Some(json!({
                "newBoardName": query.get("new_board_name"),
                "input": {
                    "boardId": board,
                    "id": id,
                    "revision": query.int("revision", 0)?,
                    "configuration": item_import_configuration(body)?,
                }
            })),
        ),
        ("POST", ["navigation", "item-imports", board, id, "apply"]) => call(
            "importSpreadsheetItems",
            "mutation",
            &[("boardId", "UUID!"), ("id", "UUID!"), ("revision", "Int!")],
            &[],
            Some(json!({ "boardId": board, "id": id, "revision": query.int("revision", 0)? })),
        ),
        ("POST", ["navigation", "conversations", "seen"]) => call(
            "postSeen", "mutation",
            &[("boardId","UUID!"),("itemId","UUID!"),("postId","UUID!"),("offset","Int!"),("mark","Boolean!")],
            &[],body.cloned(),
        ),
        ("POST", ["navigation", "chats", "list"]) => call(
            "workspaceChats",
            "query",
            &[("skip", "Int!"), ("take", "Int!"), ("search", "String")],
            &[],
            body.cloned(),
        ),
        ("POST", ["navigation", "chats", "read"]) => call(
            "workspaceChat",
            "query",
            &[("workspaceId", "UUID!"), ("beforeSequence", "Int"), ("take", "Int!")],
            &[],
            body.cloned(),
        ),
        ("POST", ["navigation", "chats", "send"]) => call(
            "sendWorkspaceChatMessage",
            "mutation",
            &[("input", "SendWorkspaceChatMessageInput!")],
            &[],
            Some(json!({"input": body})),
        ),
        ("POST", ["navigation", "chats", "delete"]) => call(
            "deleteWorkspaceChatMessage",
            "mutation",
            &[("workspaceId", "UUID!"), ("messageId", "UUID!")],
            &[],
            body.cloned(),
        ),
        ("GET", ["navigation", "workspaces", workspace, "details"]) => call(
            "workspaceDetails",
            "query",
            &[("workspaceId", "UUID!")],
            &[],
            Some(json!({"workspaceId": workspace})),
        ),
        ("POST", ["navigation", "workspaces", workspace, "boards"]) => {
            let input = typed_input(body, &[("workspace_id", "workspaceId")])?;
            if input["input"]["workspaceId"].as_str() != Some(*workspace) {
                return Err(EditError::InvalidDraft);
            }
            call(
                "createBoard",
                "mutation",
                &[("input", "CreateBoardInput!")],
                &[],
                Some(input),
            )
        }
        ("GET", ["navigation", "boards", board, "record"]) => call(
            "boardRecord",
            "query",
            &[("boardId", "UUID!")],
            &[],
            Some(json!({ "boardId": board })),
        ),
        ("GET", ["navigation", "boards", board, "integrations"]) => board_call(
            board,
            "boardIntegrations",
            "query",
            "boardId",
        ),
        ("PUT", ["navigation", "boards", board, "integrations"]) => board_input(
            "saveBoardIntegration",
            board,
            input_text.clone().ok_or(EditError::InvalidDraft)?,
        ),
        ("GET", ["navigation", "workspaces", workspace, "archived-boards"]) => call(
            "archivedBoards",
            "query",
            &[("workspaceId", "UUID!")],
            &[],
            Some(json!({ "workspaceId": workspace })),
        ),
        ("GET", ["navigation", "home"]) => call("home", "query", &[], &[], None),
        ("GET", ["navigation", "my-work"]) => call(
            "myWork",
            "query",
            &[("input", "MyWorkInput")],
            &[],
            if input_text.is_some() {
                Some(typed_input(body, &[("page_size", "pageSize")])?)
            } else {
                None
            },
        ),
        ("PUT", ["navigation", "my-work", "preferences"]) => call(
            "saveMyWorkPreferences",
            "mutation",
            &[("input", "SaveMyWorkPreferencesInput!")],
            &[],
            Some(typed_input(
                body,
                &[
                    ("expected_revision", "expectedRevision"),
                    ("board_ids", "boardIds"),
                    ("person_ids", "personIds"),
                    ("hide_done", "hideDone"),
                ],
            )?),
        ),
        ("GET", ["navigation", "my-work", "boards", board, "groups"]) => call(
            "myWorkCreateGroups",
            "query",
            &[("boardId", "UUID!")],
            &[],
            Some(json!({"boardId": board})),
        ),
        ("POST", ["navigation", "my-work", "items"]) => call(
            "createMyWorkItem",
            "mutation",
            &[("input", "CreateMyWorkItemInput!")],
            &[],
            Some(typed_input(
                body,
                &[("board_id", "boardId"), ("group_id", "groupId")],
            )?),
        ),
        ("POST", ["navigation", "search", "export"]) => call(
            "exportGlobalSearchJson", "query", &[("input","String!")], &[],
            Some(json!({"input": input_text})),
        ),
        ("POST", ["navigation", "search"]) => call(
            "globalSearchJson",
            "query",
            &[("input", "String!"), ("auditStamps", "Boolean!")],
            &[],
            Some(json!({"input": input_text.clone().unwrap_or_else(|| "null".to_string()), "auditStamps": true})),
        ),
        ("GET", ["navigation", "search", "home"]) => call("searchHomeJson", "query", &[], &[], None),
        ("PUT", ["navigation", "search", "saved"]) => call(
            "saveGlobalSearchJson",
            "mutation",
            &[("input", "String!")],
            &[],
            Some(json!({"input": input_text.clone().unwrap_or_else(|| "null".to_string())})),
        ),
        ("DELETE", ["navigation", "search", "saved", id]) => call(
            "deleteGlobalSearch",
            "mutation",
            &[("id", "UUID!")],
            &[],
            Some(json!({"id": id})),
        ),
        ("PUT", ["navigation", "search", "recent"]) => call(
            "rememberGlobalSearchJson",
            "mutation",
            &[("input", "String!")],
            &[],
            Some(json!({"input": input_text.clone().unwrap_or_else(|| "null".to_string())})),
        ),
        ("DELETE", ["navigation", "search", "recent"]) => {
            call("clearRecentSearches", "mutation", &[], &[], None)
        }
        ("PUT", ["navigation", "search", "preference"]) => call(
            "setQuickSearchForToolbarJson",
            "mutation",
            &[("input", "String!")],
            &[],
            Some(json!({"input": input_text.clone().unwrap_or_else(|| "null".to_string())})),
        ),
        ("GET", ["navigation", "search", "suggestions"]) => call(
            "searchSuggestionsJson",
            "query",
            &[("query", "String!")],
            &[],
            Some(json!({"query": query.get("query").unwrap_or_default()})),
        ),
        ("GET", ["navigation", "search", "workspaces"]) => call(
            "searchWorkspaceChoicesJson",
            "query",
            &[("query", "String!"), ("offset", "Int!")],
            &[],
            Some(
                json!({"query": query.get("query").unwrap_or_default(), "offset": query.int("offset", 0)?}),
            ),
        ),
        ("GET", ["navigation", "quick-search"]) => call(
            "quickSearch",
            "query",
            &[("query", "String!"), ("offset", "Int!")],
            &[],
            Some(json!({
                "query": query.get("query").unwrap_or_default(),
                "offset": query.int("offset", 0)?,
            })),
        ),
        ("PUT", ["navigation", "quick-search", "visit"]) => call(
            "recordQuickSearchVisit",
            "mutation",
            &[("input", "String!")],
            &[],
            Some(json!({
                "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
            })),
        ),
        ("GET", ["navigation", "theme"]) => call(
            "theme",
            "query",
            &[("surface", "String"), ("appearance", "String")],
            &[],
            Some(json!({
                "surface": query.get("surface"),
                "appearance": query.get("appearance"),
            })),
        ),
        ("PUT", ["navigation", "theme"]) => call(
            "setThemePreference",
            "mutation",
            &[
                ("surface", "String!"),
                ("preference", "String!"),
                ("appearance", "String!"),
            ],
            &[],
            Some(json!({
                "surface": body
                    .and_then(|body| body.get("surface"))
                    .and_then(Value::as_str)
                    .ok_or(EditError::InvalidDraft)?,
                "preference": body
                    .and_then(|body| body.get("preference"))
                    .and_then(Value::as_str)
                    .ok_or(EditError::InvalidDraft)?,
                "appearance": body
                    .and_then(|body| body.get("appearance"))
                    .and_then(Value::as_str)
                    .ok_or(EditError::InvalidDraft)?,
            })),
        ),
        ("POST", ["navigation", "pal-settings"]) => {
            let edit = body.and_then(Value::as_object).filter(|edit| edit.len() == 1)
                .ok_or(EditError::InvalidDraft)?;
            let (kind, input) = edit.iter().next().ok_or(EditError::InvalidDraft)?;
            match kind.as_str() {
                "read" => call(
                    "sidekickSettings", "query", &[("refreshModels", "Boolean")], &[],
                    Some(input.clone()),
                ),
                "personal" => call(
                    "savePersonalSidekick", "mutation", &[("input", "SavePersonalSidekickInput!")],
                    &[], Some(json!({"input": {
                        "name": input["name"], "personality": input["personality"],
                        "provider": input["provider"], "model": input["model"],
                        "reasoning": input["reasoning"], "tools": input["tools"],
                        "expectedRevision": input["revision"],
                    }})),
                ),
                "provider" => call(
                    "saveSidekickProvider", "mutation",
                    &[("provider", "SidekickProvider!"), ("model", "String!"),
                      ("apiKey", "String"), ("expectedRevision", "Long!")],
                    &[], Some(input.clone()),
                ),
                "remove" => call(
                    "removeSidekickProvider", "mutation",
                    &[("provider", "SidekickProvider!"), ("expectedRevision", "Long!")],
                    &[], Some(input.clone()),
                ),
                _ => Err(EditError::InvalidDraft),
            }
        }
        ("GET", ["navigation", "personal-settings"]) => call("currentUser", "query", &[], &[], None),
        ("PUT", ["navigation", "personal-settings"]) => {
            let edit = body.and_then(Value::as_object).filter(|v|v.len()==1).ok_or(EditError::InvalidDraft)?;
            let (section,input)=edit.iter().next().ok_or(EditError::InvalidDraft)?;
            let (field,ty) = match section.as_str() {
                "profile" => ("saveUserProfile","SaveUserProfileInput!"),
                "regional" => ("saveUserRegionalPreferences","SaveUserRegionalPreferencesInput!"),
                "addTimeOff" => ("addUserTimeOff","AddUserTimeOffInput!"),
                "removeTimeOff" => ("removeUserTimeOff","RemoveUserTimeOffInput!"),
                "workingStatus" => ("saveUserWorkingStatus","SaveUserWorkingStatusInput!"),
                "channels" => ("saveUserNotificationChannels","SaveUserNotificationChannelsInput!"),
                _ => return Err(EditError::InvalidDraft),
            };
            call(field,"mutation",&[("input",ty)],&[],Some(json!({"input":input})))
        }
        ("GET", ["navigation", "profile"]) => call("personalProfile", "query", &[], &[], None),
        ("PUT", ["navigation", "profile", "title"]) => call(
            "saveProfileTitle",
            "mutation",
            &[("input", "String!")],
            &[],
            Some(json!({
                "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
            })),
        ),
        ("GET", ["navigation", "notification-settings"]) => {
            call("notificationSettings", "query", &[], &[], None)
        }
        ("PUT", ["navigation", "notification-settings"]) => call(
            "saveNotificationSettings",
            "mutation",
            &[("input", "String!")],
            &[],
            Some(json!({
                "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
            })),
        ),
        ("PUT", ["navigation", "boards", board, "favorite"]) => call(
            "setBoardFavorite",
            "mutation",
            &[("boardId", "UUID!"), ("favorite", "Boolean!")],
            &[],
            Some(json!({
                "boardId": board,
                "favorite": body
                    .and_then(|body| body.get("favorite"))
                    .and_then(Value::as_bool)
                    .ok_or(EditError::InvalidDraft)?,
            })),
        ),
        ("PUT", ["navigation", "boards", board, "visit"]) => call(
            "recordBoardVisit",
            "mutation",
            &[("boardId", "UUID!")],
            &[],
            Some(json!({ "boardId": board })),
        ),
        ("PUT", ["navigation", "boards", board, "name"]) => board_input(
            "renameBoard",
            board,
            input_text.clone().ok_or(EditError::InvalidDraft)?,
        ),
        ("PUT", ["navigation", "boards", board, "state"]) => board_input(
            "changeBoardState",
            board,
            input_text.clone().ok_or(EditError::InvalidDraft)?,
        ),
        ("PUT", ["navigation", "boards", board, "workspace"]) => board_input(
            "moveBoard",
            board,
            input_text.clone().ok_or(EditError::InvalidDraft)?,
        ),
        ("PUT", ["navigation", "boards", board, "folder"]) => board_input(
            "setBoardFolder",
            board,
            input_text.clone().ok_or(EditError::InvalidDraft)?,
        ),
        ("PUT", ["navigation", "boards", board, "template"]) => board_input(
            "setBoardTemplate",
            board,
            input_text.clone().ok_or(EditError::InvalidDraft)?,
        ),
        ("PUT", ["navigation", "boards", board, "type"]) => board_input(
            "setBoardAccess",
            board,
            input_text.clone().ok_or(EditError::InvalidDraft)?,
        ),
        ("POST", ["navigation", "boards", board, "duplicate"]) => board_input(
            "copyBoardStructure",
            board,
            input_text.clone().ok_or(EditError::InvalidDraft)?,
        ),
        ("GET", ["navigation", "boards", board]) => snapshot_call(board),
        ("GET", ["boards", board]) => snapshot_call(board),
        ("GET", ["navigation", "boards", board, "main-table"]) => snapshot_call(board),
        ("POST", ["navigation", "boards", board, "main-table", "structure"]) => canonical_table_call(board, "board", body, &query, None),
        ("POST", ["navigation", "boards", board, "main-table", "window", offset, limit]) => canonical_table_call(board, "mainTableWindow", body, &query, Some((offset,limit))),
        ("POST", ["navigation", "boards", board, "main-table", "group-selection"]) => canonical_table_call(board, "groupSelection", body, &query, None),
        ("POST", ["navigation", "boards", board, "main-table", "range-selection"]) => canonical_table_call(board, "rangeSelection", body, &query, None),
        ("GET", ["navigation", "boards", board, "main-table", "structure"]) => {
            let mut variables = json!({"boardId": board});
            let (declarations, arguments, stamp) = main_table_projection(&query, &mut variables)?;
            Ok(Call {
                field: "board",
                document: format!("query($boardId:UUID!{declarations}){{board(boardId:$boardId,includeItems:false,includeColumnSummaries:true{arguments}){{{stamp}groups{{id name color revision collapsed itemCount subitemCount subitemCounts{{itemId count}} summaries{{columnId labelId count start end value}}}}}}}}"),
                variables,
            })
        },
        ("GET", ["navigation", "boards", board, "main-table", "window", offset, limit]) => {
            main_table_window_call(board, offset, limit, &query)
        }
        ("GET", ["navigation", "boards", board, "main-table", "group-selection"]) => Ok(Call {
            field: "groupSelection",
            document: "query($boardId:UUID!,$groupId:String!,$search:String){groupSelection(boardId:$boardId,groupId:$groupId,search:$search){groupId boardRevision viewRevision searchRevision items{id title revision parentItemId updateCount}}}".into(),
            variables: json!({"boardId": board, "groupId": query.required("group")?, "search": query.get("search")}),
        }),
        ("GET", ["navigation", "boards", board, "main-table", "range-selection"]) => Ok(Call {
            field: "rangeSelection",
            document: "query($boardId:UUID!,$anchorId:UUID!,$targetId:UUID!,$search:String){rangeSelection(boardId:$boardId,anchorId:$anchorId,targetId:$targetId,search:$search){anchorId targetId boardRevision viewRevision searchRevision items{id title revision parentItemId updateCount} groups{groupId itemIds}}}".into(),
            variables: json!({"boardId": board, "anchorId": query.required("anchor")?, "targetId": query.required("target")?, "search": query.get("search")}),
        }),
        ("GET", ["navigation", "boards", board, "main-table", kind]) if matches!(*kind, "archive" | "trash") => {
            let state = if *kind == "trash" { "DELETED" } else { "ARCHIVED" };
            if query.get("item_offset").is_some() || query.get("search").is_some() {
                let group_revision = query.get("group_revision").as_deref().map(int).transpose()?;
                let group_offset = query.get("group_offset").as_deref().map(int).transpose()?;
                lifecycle(board, state,
                    &[("itemOffset", "Int!"), ("search", "String!"), ("groupRevision", "Int"), ("groupOffset", "Int")],
                    Some(json!({"itemOffset": query.int("item_offset", 0)?, "search": query.get("search").unwrap_or_default(),
                                "groupRevision": group_revision, "groupOffset": group_offset})))
            } else {
                lifecycle(board, state, &[], None)
            }
        }
        ("GET", ["navigation", "boards", board, kind]) if *kind == "archive" => {
            lifecycle(board, "ARCHIVED", &[], None)
        }
        ("GET", ["navigation", "boards", board, kind]) if *kind == "trash" => {
            lifecycle(board, "DELETED", &[], None)
        }
        (
            "GET",
            [
                "navigation",
                "boards",
                board,
                "archive",
                "groups",
                revision,
                offset,
            ],
        ) => lifecycle(
            board,
            "ARCHIVED",
            &[("groupRevision", "Int!"), ("groupOffset", "Int!")],
            Some(json!({"groupRevision": int(revision)?, "groupOffset": int(offset)?})),
        ),
        (
            "GET",
            [
                "navigation",
                "boards",
                board,
                "main-table",
                "archive",
                "groups",
                revision,
                offset,
            ],
        ) => lifecycle(
            board,
            "ARCHIVED",
            &[("groupRevision", "Int!"), ("groupOffset", "Int!")],
            Some(json!({"groupRevision": int(revision)?, "groupOffset": int(offset)?})),
        ),
        ("GET", ["navigation", "boards", board, "views", "catalogue"]) => board_call(board,"viewCatalog","query","boardId"),
        ("PUT", ["navigation", "boards", board, "views"]) => board_input("saveBoardView",board,input_text.clone().ok_or(EditError::InvalidDraft)?),
        ("POST", ["navigation", "boards", board, "views", view, "duplicate"]) => call("duplicateBoardView","mutation",&[("boardId","UUID!"),("viewId","UUID!"),("input","String!")],&[],Some(json!({"boardId":board,"viewId":view,"input":input_text.clone().ok_or(EditError::InvalidDraft)?}))),
        ("DELETE", ["navigation", "boards", board, "views", view]) => call("deleteBoardView","mutation",&[("boardId","UUID!"),("viewId","UUID!"),("input","String!")],&[],Some(json!({"boardId":board,"viewId":view,"input":input_text.clone().ok_or(EditError::InvalidDraft)?}))),
        ("POST", ["navigation", "boards", board, "views", view, "select"]) => call("selectBoardView","mutation",&[("boardId","UUID!"),("viewId","UUID!")],&[],Some(json!({"boardId":board,"viewId":view}))),
        ("POST", ["navigation", "boards", board, "views", "reorder"]) => board_input("reorderBoardViews",board,input_text.clone().ok_or(EditError::InvalidDraft)?),
        ("POST", ["navigation", "boards", board, "views", view, "form-submissions"]) => call(
            "submitBoardForm", "mutation",
            &[("boardId", "UUID!"), ("viewId", "UUID!"), ("input", "String!")], &[],
            Some(json!({"boardId":board,"viewId":view,"input":input_text.clone().ok_or(EditError::InvalidDraft)?})),
        ),
        ("GET", ["navigation", "conversations", board, item, "linked"]) => call(
            "linkedUpdate", "query", &[("boardId", "UUID!"), ("itemId", "UUID!"), ("postId", "UUID!")], &[],
            Some(json!({"boardId":board,"itemId":item,"postId":query.required("post_id")?})),
        ),
        ("GET", ["navigation", "conversations", board, item, "replies"]) => call(
            "conversationReplies", "query",
            &[("boardId", "UUID!"), ("itemId", "UUID!"), ("rootId", "UUID!"), ("offset", "Int!")],
            &[],
            Some(json!({"boardId":board,"itemId":item,"rootId":query.required("root_id")?,"offset":query.int("offset", 0)?})),
        ),
        ("GET", ["navigation", "conversations", _board, item, "scheduled"]) => call(
            "scheduledPosts", "query",
            &[("itemId", "UUID!"), ("offset", "Int!")],
            &[],
            Some(json!({"itemId":item,"offset":query.int("offset", 0)?})),
        ),
        ("POST", ["navigation", "conversations", _board, item, "scheduled"]) => {
            let body = body.ok_or(EditError::InvalidDraft)?;
            call(
                "schedulePost", "mutation",
                &[("input", "SchedulePostInput!")],
                &[],
                Some(json!({"input": {
                    "id": body.get("id").cloned().ok_or(EditError::InvalidDraft)?,
                    "itemId": item,
                    "parentId": body.get("parent_id").cloned().unwrap_or(Value::Null),
                    "expectedRevision": body.get("expected_revision").cloned().ok_or(EditError::InvalidDraft)?,
                    "html": body.get("html").cloned().ok_or(EditError::InvalidDraft)?,
                    "format": body.get("format").cloned().unwrap_or(json!("html")),
                    "scheduledAt": body.get("scheduled_at").cloned().ok_or(EditError::InvalidDraft)?,
                    "attachments": body.get("attachments").cloned().unwrap_or_else(|| json!([])),
                }})),
            )
        }
        ("POST", ["navigation", "conversations", _board, _item, "scheduled", "cancel"]) => {
            let body = body.ok_or(EditError::InvalidDraft)?;
            call(
                "cancelScheduledPost", "mutation",
                &[("id", "UUID!"), ("revision", "Int!")],
                &[],
                Some(json!({
                    "id": body.get("id").cloned().ok_or(EditError::InvalidDraft)?,
                    "revision": body.get("revision").cloned().ok_or(EditError::InvalidDraft)?,
                })),
            )
        }
        ("POST", ["navigation", "conversations", _board, _item, "scheduled", "retry"]) => {
            let body = body.ok_or(EditError::InvalidDraft)?;
            call(
                "retryScheduledPost", "mutation",
                &[("id", "UUID!"), ("revision", "Int!"), ("scheduledAt", "String!")],
                &[],
                Some(json!({
                    "id": body.get("id").cloned().ok_or(EditError::InvalidDraft)?,
                    "revision": body.get("revision").cloned().ok_or(EditError::InvalidDraft)?,
                    "scheduledAt": body.get("scheduled_at").cloned().ok_or(EditError::InvalidDraft)?,
                })),
            )
        }
        ("POST", ["navigation", "conversations", _board, _item, "scheduled", "publish"]) => {
            let body = body.ok_or(EditError::InvalidDraft)?;
            call(
                "publishScheduledPost", "mutation",
                &[("id", "UUID!"), ("revision", "Int!")],
                &[],
                Some(json!({
                    "id": body.get("id").cloned().ok_or(EditError::InvalidDraft)?,
                    "revision": body.get("revision").cloned().ok_or(EditError::InvalidDraft)?,
                })),
            )
        }
        ("POST", ["navigation", "conversations", _board, _item, "scheduled", "edit"]) => {
            let body = body.ok_or(EditError::InvalidDraft)?;
            call(
                "editScheduledPost", "mutation",
                &[("input", "EditScheduledPostInput!")],
                &[],
                Some(json!({"input": {
                    "id": body.get("id").cloned().ok_or(EditError::InvalidDraft)?,
                    "expectedRevision": body.get("expected_revision").cloned().ok_or(EditError::InvalidDraft)?,
                    "html": body.get("html").cloned().ok_or(EditError::InvalidDraft)?,
                    "format": body.get("format").cloned().unwrap_or(json!("html")),
                }})),
            )
        }
        ("POST", ["navigation", "conversations", board, item, "email"]) => call(
            "issueItemUpdateEmailAddress", "mutation", &[("boardId", "UUID!"), ("itemId", "UUID!")], &[],
            Some(json!({"boardId":board,"itemId":item})),
        ),
        ("GET", ["navigation", "conversations", board, item]) => call(
            "itemConversation", "query", &[("boardId", "UUID!"), ("itemId", "UUID!"), ("offset", "Int!")], &[],
            Some(json!({"boardId":board,"itemId":item,"offset":query.int("offset", 0)?})),
        ),
        ("POST", ["navigation", "conversations", board, item]) => call(
            "saveItemPost", "mutation", &[("boardId", "UUID!"), ("itemId", "UUID!"), ("input", "String!")], &[],
            Some(json!({"boardId":board,"itemId":item,"input":input_text.clone().ok_or(EditError::InvalidDraft)?})),
        ),
        ("POST", ["navigation", "conversations", board, item, "change"]) => call(
            "changeItemPost", "mutation", &[("boardId", "UUID!"), ("itemId", "UUID!"), ("input", "String!")], &[],
            Some(json!({"boardId":board,"itemId":item,"input":input_text.clone().ok_or(EditError::InvalidDraft)?})),
        ),
        ("GET", ["navigation", "item-files", board, item]) => call(
            "itemFiles", "query", &[("boardId", "UUID!"), ("itemId", "UUID!"), ("offset", "Int!")], &[],
            Some(json!({"boardId":board,"itemId":item,"offset":query.int("offset", 0)?})),
        ),
        ("DELETE", ["navigation", "item-files", board, item, file]) => call(
            "removeItemFile", "mutation", &[("boardId", "UUID!"), ("itemId", "UUID!"), ("fileId", "UUID!"), ("input", "String!")], &[],
            Some(json!({"boardId":board,"itemId":item,"fileId":file,"input":input_text.clone().ok_or(EditError::InvalidDraft)?})),
        ),
        ("POST", ["navigation", "boards", board, "views", view, "map"]) => call(
            "mapReport", "query",
            &[("boardId","UUID!"),("viewId","UUID!"),("input","String!")], &[],
            Some(json!({"boardId":board,"viewId":view,"input":input_text.clone().unwrap_or_else(||"null".into())})),
        ),
        ("POST", ["navigation", "boards", board, "views", view, "visual"]) => call(
            "visualReport", "query",
            &[("boardId","UUID!"),("viewId","UUID!"),("input","String!")], &[],
            Some(json!({"boardId":board,"viewId":view,"input":input_text.clone().unwrap_or_else(||"null".into())})),
        ),
        ("POST", ["navigation", "boards", board, "views", view, "charts"]) => call(
            "chartReport", "query",
            &[("boardId","UUID!"),("viewId","UUID!"),("input","String!")], &[],
            Some(json!({"boardId":board,"viewId":view,"input":input_text.clone().unwrap_or_else(||"null".into())})),
        ),
        ("POST", ["navigation", "boards", board, "views", view, "kanban", "items"]) => call(
            "createKanbanItem", "mutation",
            &[("boardId","UUID!"),("viewId","UUID!"),("input","String!")], &[],
            Some(json!({"boardId":board,"viewId":view,"input":input_text.clone().ok_or(EditError::InvalidDraft)?})),
        ),
        ("PUT", ["navigation", "boards", board, "visual-views"]) => board_input("saveVisualView",board,input_text.clone().ok_or(EditError::InvalidDraft)?),
        ("POST", ["navigation", "boards", board, "view-facets"]) => call(
            "viewFacets", "query", &[("boardId","UUID!"),("input","String!")], &[],
            Some(json!({"boardId":board,"input":input_text.clone().unwrap_or_else(||"null".into())})),
        ),
        ("POST", ["navigation", "boards", board, "view-principals"]) => call(
            "viewPrincipals", "query", &[("boardId","UUID!"),("input","String!")], &[],
            Some(json!({"boardId":board,"input":input_text.clone().unwrap_or_else(||"null".into())})),
        ),
        ("PUT", ["navigation", "boards", board, "map-views"]) => board_input("saveMapView",board,input_text.clone().ok_or(EditError::InvalidDraft)?),
        ("GET", ["navigation", "boards", board, "items", item, "name"]) => {
            item_read(board, item, "mainTableItem")
        }
        ("GET", ["navigation", "boards", board, "automation", "catalog"]) => {
            board_call(board, "automationCatalog", "query", "boardId")
        }
        ("GET", ["navigation", "boards", board, "automation", "rules"]) => {
            let archived = query.bool("archived", false);
            let offset = query.int("offset", 0)?;
            call(
                "automationRules",
                "query",
                &[
                    ("boardId", "UUID!"),
                    ("archived", "Boolean!"),
                    ("offset", "Int!"),
                ],
                &[],
                Some(json!({
                    "boardId": board,
                    "archived": archived,
                    "offset": offset,
                })),
            )
        }
        ("GET", ["navigation", "columns", "extraction-availability"]) => {
            call("extractionAvailability", "query", &[], &[], None)
        }
        ("GET", ["navigation", "columns", board]) => {
            board_call(board, "columns", "query", "boardId")
        }
        ("GET", ["navigation", "columns", board, "structure"]) => call(
            "columns",
            "query",
            &[("boardId", "UUID!"), ("includeCells", "Boolean!")],
            &[],
            Some(json!({"boardId": board, "includeCells": false})),
        ),
        ("GET", ["navigation", "columns", board, "structure", "selection"]) => call(
            "columns",
            "query",
            &[
                ("boardId", "UUID!"),
                ("includeCells", "Boolean!"),
                ("includeRetained", "Boolean!"),
            ],
            &[],
            Some(json!({"boardId": board, "includeCells": false, "includeRetained": true})),
        ),
        ("GET", ["navigation", "columns", board, connection, "mirror-choices"]) => call(
            "mirrorChoices",
            "query",
            &[("boardId", "UUID!"), ("connectionColumnId", "UUID!")],
            &[],
            Some(json!({"boardId": board, "connectionColumnId": connection})),
        ),
        ("GET", ["navigation", "columns", board, column, item, "time-sessions"]) => call(
            "timeTrackingHistory", "query",
            &[("boardId", "UUID!"), ("itemId", "UUID!"), ("columnId", "UUID!"), ("offset", "Int!")],
            &[],
            Some(json!({"boardId": board, "itemId": item, "columnId": column, "offset": query.int("offset", 0)?})),
        ),
        ("GET", ["navigation", "status", board]) => {
            board_call(board, "statusTable", "query", "boardId")
        }
        ("GET", ["navigation", "status", board, column, "labels"]) => call(
            "statusLabels",
            "query",
            &[("boardId", "UUID!"), ("columnId", "UUID!")],
            &[],
            Some(json!({"boardId": board, "columnId": column})),
        ),
        ("GET", ["navigation", "status-defaults"]) => {
            call("accountStatusDefaults", "query", &[], &[], None)
        }
        ("GET", ["navigation", "tags", board]) => call(
            "boardTagSuggestions",
            "query",
            &[("boardId", "UUID!"), ("search", "String")],
            &[],
            Some(json!({"boardId": board, "search": query.get("q")})),
        ),
        ("POST", ["navigation", "directory"]) => call(
            "accountDirectory",
            "mutation",
            &[("input", "String!")],
            &[],
            Some(json!({"input": input_text.ok_or(EditError::InvalidDraft)?})),
        ),
        ("GET", ["navigation", "users"]) => call(
            "users",
            "query",
            &[("search", "String")],
            &[],
            Some(json!({"search": query.get("q")})),
        ),
        ("GET", ["navigation", "files", board, column, item]) => call(
            "boardFileColumn",
            "query",
            &[
                ("boardId", "UUID!"),
                ("columnId", "UUID!"),
                ("itemId", "UUID!"),
                ("offset", "Int!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "columnId": column,
                "itemId": item,
                "offset": query.int("offset", 0)?,
            })),
        ),
        ("GET", ["navigation", "events", "items", board, item]) => {
            item_read(board, item, "mainTableItem")
        }
        ("GET", ["navigation", "captured-activity", board, item]) => call(
            "capturedItemActivity", "query",
            &[("boardId","UUID!"),("itemId","UUID!"),("offset","Int!"),("search","String!")], &[],
            Some(json!({"boardId":board,"itemId":item,"offset":query.int("offset",0)?,"search":query.get("search").unwrap_or_default()})),
        ),
        ("POST", ["navigation", "board-log", board,id,"undo"]) => call(
            "undoBoardLog","mutation",&[("boardId","UUID!"),("id","UUID!")],&[],
            Some(json!({"boardId":board,"id":id})),
        ),
        ("GET", ["navigation", "board-log", board]) => call(
            "boardLog","query",&[("boardId","UUID!"),("filters","String!"),("export","Boolean!")],&[],
            Some(json!({"boardId":board,"filters":query.get("filters").unwrap_or_default(),"export":query.get("export").as_deref()==Some("true")})),
        ),
        ("GET", ["navigation", "activity", board]) => call(
            "boardRevisionEntries",
            "query",
            &[
                ("boardId", "UUID!"),
                ("offset", "Int!"),
                ("limit", "Int!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "offset": query.int("offset", 0)?,
                "limit": query.int("limit", 200)?,
            })),
        ),
        ("GET", ["navigation", "activity", board, item]) => item_read(board, item, "itemRevisionEntries"),
        ("GET", ["navigation", "notifications"]) => call(
            "notificationInbox",
            "query",
            &[("unreadOnly", "Boolean!"), ("before", "UUID")],
            &[],
            Some(json!({"unreadOnly": query.bool("unread", false), "before": query.get("before")})),
        ),
        ("GET", ["navigation", "connections", board, "preview", item]) => {
            item_read(board, item, "connectionPreview")
        }
        ("GET", ["navigation", "connections", board, "boards"]) => call(
            "connectionBoards",
            "query",
            &[
                ("boardId", "UUID!"),
                ("search", "String"),
                ("offset", "Int!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "search": query.get("search"),
                "offset": query.int("offset", 0)?,
            })),
        ),
        ("GET", ["navigation", "connections", board, column, "items"]) => call(
            "connectionItems",
            "query",
            &[
                ("boardId", "UUID!"),
                ("columnId", "UUID!"),
                ("targetBoardId", "UUID!"),
                ("search", "String"),
                ("offset", "Int!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "columnId": column,
                "targetBoardId": query.required("target_board")?,
                "search": query.get("search"),
                "offset": query.int("offset", 0)?,
            })),
        ),
        ("GET", ["navigation", "connections", board, column, item]) => call(
            "connectionCell",
            "query",
            &[
                ("boardId", "UUID!"),
                ("columnId", "UUID!"),
                ("itemId", "UUID!"),
            ],
            &[],
            Some(json!({"boardId": board, "columnId": column, "itemId": item})),
        ),

        ("POST", ["navigation", "boards", board, "main-table", "items"]) => {
            item_write(board, None, "saveItem", &input_text)
        }
        ("POST", ["navigation", "boards", board, "items"]) => {
            item_write(board, None, "saveItem", &input_text)
        }
        (
            "POST",
            [
                "navigation",
                "boards",
                board,
                "main-table",
                "items",
                item,
                action,
            ],
        )
        | ("POST", ["navigation", "boards", board, "items", item, action])
            if matches!(*action, "archive" | "restore" | "restore-deleted") =>
        {
            call(
                "changeItemState",
                "mutation",
                &[
                    ("boardId", "UUID!"),
                    ("itemId", "UUID!"),
                    ("state", "String!"),
                    ("input", "String!"),
                ],
                &[],
                Some(json!({
                    "boardId": board,
                    "itemId": item,
                    "state": action.to_ascii_uppercase().replace('-', "_"),
                    "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
                })),
            )
        }
        (
            "PUT",
            [
                "navigation",
                "boards",
                board,
                "main-table",
                "items",
                item,
                "name",
            ],
        )
        | ("PUT", ["navigation", "boards", board, "items", item, "name"])
        | ("PUT", ["boards", board, "items", item, "name"]) => {
            item_write(board, Some(item), "saveItem", &input_text)
        }
        (
            "PUT",
            [
                "navigation",
                "boards",
                board,
                "main-table",
                "items",
                item,
                "group",
            ],
        )
        | ("PUT", ["navigation", "boards", board, "items", item, "group"]) => {
            item_write(board, Some(item), "moveItem", &input_text)
        }
        (
            "POST",
            [
                "navigation",
                "boards",
                board,
                "main-table",
                "items",
                item,
                "reorder",
            ],
        )
        | ("POST", ["navigation", "boards", board, "items", item, "reorder"]) => {
            item_write(board, Some(item), "reorderItem", &input_text)
        }
        ("POST", ["navigation", "boards", board, "main-table", "items", action])
        | ("POST", ["navigation", "boards", board, "items", action])
            if matches!(
                *action,
                "move-selection"
                    | "archive-selection"
                    | "delete-selection"
                    | "duplicate-selection"
                    | "convert-to-items"
                    | "convert-to-subitems"
            ) =>
        {
            let action = match *action {
                "move-selection" => "MOVE",
                "delete-selection" => "DELETE",
                "duplicate-selection" => "DUPLICATE",
                "convert-to-items" => "CONVERT_TO_ITEMS",
                "convert-to-subitems" => "CONVERT_TO_SUBITEMS",
                _ => "ARCHIVE",
            };
            call(
                "changeItems",
                "mutation",
                &[
                    ("boardId", "UUID!"),
                    ("action", "String!"),
                    ("input", "String!"),
                ],
                &[],
                Some(json!({
                    "boardId": board,
                    "action": action,
                    "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
                })),
            )
        }
        ("POST", ["navigation", "boards", board, "main-table-fold"]) => call(
            "setMainTableFold",
            "mutation",
            &[("boardId", "UUID!"), ("input", "String!")],
            &[],
            Some(
                json!({"boardId": board, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
        ("POST", ["navigation", "boards", board, "main-table", "groups"])
        | ("POST", ["navigation", "boards", board, "groups"]) => {
            group_write(board, None, "saveGroup", &input_text)
        }
        ("PUT", ["navigation", "boards", board, "main-table", "groups", group])
        | ("PUT", ["navigation", "boards", board, "groups", group]) => {
            group_write(board, Some(group), "saveGroup", &input_text)
        }
        (
            "POST",
            [
                "navigation",
                "boards",
                board,
                "main-table",
                "groups",
                group,
                state,
            ],
        )
        | ("POST", ["navigation", "boards", board, "groups", group, state])
            if matches!(*state, "archive" | "restore" | "delete") =>
        {
            call(
                "changeGroupState",
                "mutation",
                &[
                    ("boardId", "UUID!"),
                    ("groupId", "String!"),
                    ("state", "String!"),
                    ("input", "String!"),
                ],
                &[],
                Some(json!({
                    "boardId": board,
                    "groupId": decode_segment(group)?,
                    "state": match *state {
                        "archive" => "ARCHIVED",
                        "delete" => "DELETED",
                        _ => "ACTIVE",
                    },
                    "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
                })),
            )
        }
        ("POST", ["navigation", "boards", board, "main-table", "group-order"])
        | ("POST", ["navigation", "boards", board, "group-order"]) => call(
            "reorderGroups",
            "mutation",
            &[("boardId", "UUID!"), ("input", "String!")],
            &[],
            Some(
                json!({"boardId": board, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
        ("POST", ["navigation", "columns", board]) => call(
            "saveColumn",
            "mutation",
            &[("boardId", "UUID!"), ("input", "String!")],
            &[],
            Some(
                json!({"boardId": board, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
        ("PUT", ["navigation", "columns", board, column, "options"]) => call(
            "saveColumnOptions",
            "mutation",
            &[
                ("boardId", "UUID!"),
                ("columnId", "UUID!"),
                ("input", "String!"),
            ],
            &[],
            Some(
                json!({"boardId": board, "columnId": column, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
        ("POST", ["navigation", "columns", board, column, item, "run"]) => {
            let click_id = body
                .and_then(|body| body.get("click_id").cloned())
                .ok_or(EditError::InvalidDraft)?;
            call(
                "pressColumnButton",
                "mutation",
                &[
                    ("boardId", "UUID!"),
                    ("columnId", "UUID!"),
                    ("itemId", "UUID!"),
                    ("clickId", "UUID!"),
                ],
                &[],
                Some(json!({
                    "boardId": board,
                    "columnId": column,
                    "itemId": item,
                    "clickId": click_id,
                })),
            )
        }
        ("POST", ["navigation", "columns", board, column, item, "time-sessions"]) => call(
            "changeTimeSession", "mutation",
            &[("boardId", "UUID!"), ("itemId", "UUID!"), ("columnId", "UUID!"), ("input", "String!")],
            &[],
            Some(json!({"boardId": board, "itemId": item, "columnId": column, "input": input_text.clone().unwrap_or_else(|| "null".to_string())})),
        ),
        ("POST", ["navigation", "columns", board, column, item, "run-extraction"])
        | ("PUT", ["navigation", "columns", board, column, item, "extracted-value"]) => call(
            if method == "POST" { "runColumnExtraction" } else { "saveExtractedValue" },
            "mutation",
            &[("boardId", "UUID!"), ("itemId", "UUID!"), ("columnId", "UUID!"), ("input", "String!")],
            &[],
            Some(json!({"boardId": board, "itemId": item, "columnId": column, "input": input_text.clone().unwrap_or_else(|| "null".to_string())})),
        ),
        ("POST", ["navigation", "columns", board, "order"]) => call(
            "reorderBoardResources",
            "mutation",
            &[("boardId", "UUID!"), ("input", "String!")],
            &[],
            Some(
                json!({"boardId": board, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
        ("POST", ["navigation", "columns", board, column, "state"]) => call(
            "changeColumnState",
            "mutation",
            &[
                ("boardId", "UUID!"),
                ("columnId", "UUID!"),
                ("input", "String!"),
            ],
            &[],
            Some(
                json!({"boardId": board, "columnId": column, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
        ("PUT", ["navigation", "columns", board, column, item]) => call(
            "saveCell",
            "mutation",
            &[
                ("boardId", "UUID!"),
                ("columnId", "UUID!"),
                ("itemId", "UUID!"),
                ("input", "String!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "columnId": column,
                "itemId": item,
                "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
            })),
        ),
        ("PUT", ["navigation", "status", board, column, item]) => call(
            "saveStatusCell",
            "mutation",
            &[
                ("boardId", "UUID!"),
                ("columnId", "UUID!"),
                ("itemId", "UUID!"),
                ("input", "String!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "columnId": column,
                "itemId": item,
                "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
            })),
        ),
        ("PUT", ["navigation", "status", board, column, "labels", key]) => call(
            "saveStatusLabel",
            "mutation",
            &[
                ("boardId", "UUID!"),
                ("columnId", "UUID!"),
                ("key", "String!"),
                ("input", "String!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "columnId": column,
                "key": *key,
                "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
            })),
        ),
        ("PUT", ["navigation", "status-defaults"]) => call(
            "saveAccountStatusDefaults",
            "mutation",
            &[("input", "String!")],
            &[],
            Some(json!({
                "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
            })),
        ),
        ("PUT", ["navigation", "connections", board, column, item]) => call(
            "saveBoardConnections",
            "mutation",
            &[
                ("boardId", "UUID!"),
                ("columnId", "UUID!"),
                ("itemId", "UUID!"),
                ("input", "String!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "columnId": column,
                "itemId": item,
                "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
            })),
        ),
        ("DELETE", ["navigation", "files", board, column, item, file]) => call(
            "removeBoardColumnFile",
            "mutation",
            &[
                ("boardId", "UUID!"),
                ("columnId", "UUID!"),
                ("itemId", "UUID!"),
                ("fileId", "UUID!"),
                ("input", "String!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "columnId": column,
                "itemId": item,
                "fileId": file,
                "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
            })),
        ),
        ("POST", ["navigation", "boards", board, "automation", "history"]) => call(
            "automationHistory",
            "query",
            &[
                ("boardId", "UUID!"),
                ("ruleId", "String"),
                ("offset", "Int!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "ruleId": body.and_then(|body| body.get("rule_id").cloned()).unwrap_or(Value::Null),
                "offset": body.and_then(|body| body.get("offset")).and_then(Value::as_i64).unwrap_or(0),
            })),
        ),
        ("POST", ["navigation", "boards", board, "automation", "rules"]) => call(
            "saveAutomationRule",
            "mutation",
            &[("boardId", "UUID!"), ("input", "String!")],
            &[],
            Some(
                json!({"boardId": board, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
        (
            "POST",
            [
                "navigation",
                "boards",
                board,
                "automation",
                "rules",
                id,
                action,
            ],
        ) if matches!(*action, "enabled" | "archived" | "resolve") => call(
            if *action == "enabled" {
                "setAutomationRuleEnabled"
            } else if *action == "archived" {
                "archiveAutomationRule"
            } else {
                "resolveAutomationRule"
            },
            "mutation",
            &[
                ("boardId", "UUID!"),
                ("id", "String!"),
                ("input", "String!"),
            ],
            &[],
            Some(
                json!({"boardId": board, "id": *id, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
        ("POST", ["navigation", "notifications", id, "read"]) => call(
            "markNotificationRead",
            "mutation",
            &[("id", "UUID!"), ("input", "String!")],
            &[],
            Some(
                json!({"id": id, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
        ("POST", ["navigation", "notifications", "read-batch"]) => call(
            "readNotificationBatch","mutation",&[("ids","[UUID!]!"),("undo","String")],&[],body.cloned(),
        ),
        ("POST", ["navigation", "notifications", "seen"]) => {
            let ids = body
                .and_then(|body| body.get("ids"))
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            call(
                "markNotificationsSeen",
                "mutation",
                &[("ids", "[UUID!]!")],
                &[],
                Some(json!({"ids": ids})),
            )
        }
        ("POST", ["navigation", "notifications", "read-all"]) => {
            call("markAllNotificationsRead", "mutation", &[], &[], None)
        }
        ("DELETE", ["navigation", "notifications", id]) => call(
            "deleteNotification",
            "mutation",
            &[("id", "UUID!")],
            &[],
            Some(json!({"id": id})),
        ),
        _ => Err(EditError::Transport),
    }
}

fn typed_input(body: Option<&Value>, field_names: &[(&str, &str)]) -> Result<Value, EditError> {
    let mut input = body
        .and_then(Value::as_object)
        .cloned()
        .ok_or(EditError::InvalidDraft)?;
    for &(client_name, graphql_name) in field_names {
        if let Some(value) = input.remove(client_name) {
            input.insert(graphql_name.to_owned(), value);
        }
    }
    Ok(json!({ "input": input }))
}

pub fn item_import_path(board: Uuid, id: Uuid, header_row: u32, sheet: Option<&str>) -> String {
    let mut path = format!("/navigation/item-imports/{board}/{id}?header_row={header_row}");
    if let Some(sheet) = sheet {
        path.push_str("&sheet=");
        path.push_str(&crate::encode_query(sheet));
    }
    path
}

pub fn item_import_validation_path(
    board: Uuid,
    id: Uuid,
    revision: i64,
    new_board_name: Option<&str>,
) -> String {
    let mut path = format!("/navigation/item-imports/{board}/{id}/validate?revision={revision}");
    if let Some(name) = new_board_name {
        path.push_str("&new_board_name=");
        path.push_str(&crate::encode_query(name));
    }
    path
}

fn item_import_configuration(body: Option<&Value>) -> Result<Value, EditError> {
    let configuration: ItemImportConfig =
        serde_json::from_value(body.cloned().ok_or(EditError::InvalidDraft)?)
            .map_err(|_| EditError::InvalidDraft)?;
    let columns: Vec<_> = configuration
        .columns
        .into_iter()
        .map(|column| {
            let people: Vec<_> = column
                .people
                .into_iter()
                .map(|person| json!({ "source": person.source, "personIds": person.person_ids }))
                .collect();
            json!({
                "sourceIndex": column.source_index, "columnId": column.column_id,
                "createColumn": column.create_column, "dateFormat": column.date_format,
                "numberFormat": column.number_format, "people": people,
            })
        })
        .collect();
    let duplicates = match configuration.duplicates {
        ItemImportDuplicates::Add => "ADD",
        ItemImportDuplicates::Skip => "SKIP",
        ItemImportDuplicates::Update => "UPDATE",
    };
    Ok(json!({
        "boardRevision": configuration.board_revision, "groupId": configuration.group_id,
        "sheet": configuration.sheet,
        "headerRow": configuration.header_row, "itemNameIndex": configuration.item_name_index,
        "duplicates": duplicates, "matchColumnId": configuration.match_column_id,
        "columns": columns,
    }))
}

fn call(
    field: &'static str,
    kind: &str,
    params: &[(&str, &str)],
    _unused: &[(&str, &str)],
    variables: Option<Value>,
) -> Result<Call, EditError> {
    let mut document = String::new();
    if !params.is_empty() {
        document.push_str(kind);
        document.push('(');
        for (index, (name, ty)) in params.iter().enumerate() {
            if index > 0 {
                document.push(',');
            }
            document.push('$');
            document.push_str(name);
            document.push_str(": ");
            document.push_str(ty);
        }
        document.push(')');
    } else {
        document.push_str(kind);
    }
    document.push_str("{");
    document.push_str(field);
    if !params.is_empty() {
        document.push('(');
        for (index, (name, _)) in params.iter().enumerate() {
            if index > 0 {
                document.push(',');
            }
            document.push_str(name);
            document.push_str(":$");
            document.push_str(name);
        }
        document.push(')');
    }
    if matches!(
        field,
        "viewCatalog" | "selectBoardView" | "reorderBoardViews"
    ) {
        document.push_str("{views");
        document.push_str(selection_for("saveBoardView").expect("saved view selection"));
        document.push_str(" selectedViewId boardRevision selectionRevision}");
    } else if let Some(selection) = selection_for(field) {
        if matches!(field, "visualReport" | "chartReport") {
            document.push_str(selection.strip_suffix('}').expect("object selection"));
            document.push_str(" savedView");
            document.push_str(selection_for("saveBoardView").expect("saved view selection"));
            document.push('}');
        } else {
            document.push_str(selection);
        }
    }
    document.push('}');
    Ok(Call {
        field,
        document,
        variables: variables.unwrap_or_else(|| Value::Object(Map::new())),
    })
}

fn pal_field(field: &str) -> bool {
    matches!(
        field,
        "sidekickSettings"
            | "savePersonalSidekick"
            | "saveSidekickProvider"
            | "removeSidekickProvider"
    )
}

fn personal_field(field: &str) -> bool {
    matches!(
        field,
        "currentUser"
            | "saveUserProfile"
            | "saveUserRegionalPreferences"
            | "addUserTimeOff"
            | "removeUserTimeOff"
            | "saveUserWorkingStatus"
            | "saveUserNotificationChannels"
    )
}

fn selection_for(field: &str) -> Option<&'static str> {
    if pal_field(field) {
        return Some(concat!(
            "{connectionNotice allowSidekickToSidekickMentions allowUsersToMentionOtherSidekicks ",
            "personal{id ownerId name personality defaultPersonality provider model reasoning tools revision} ",
            "availableTools{id name description} ",
            "models{provider id name capabilities reasoningLevels defaultReasoning supportsImages contextWindow} ",
            "recentModels{provider model reasoning} ",
            "providers{provider model hasKey revision updatedAt modelsError modelsCheckedAt usesOAuth accountLabel connectionError}}"
        ));
    }
    if personal_field(field) {
        return Some(concat!(
            "{id name email revision effectiveWorkingStatus timeZones timeZoneOffsets currentYear emailStatus ",
            "profile{title phone mobilePhone location birthday workAnniversary avatarDataUrl} ",
            "regionalPreferences{language timeZone dateFormat timeFormat weekStart} ",
            "schedule{timeOff{id startDate endDate days removed}} ",
            "workingStatus{kind startDate endDate disableNotificationsWhileAway disableOnlineIndication} ",
            "notificationPreferences{pushEnabled emailEnabled mentions assignments replies reactions automations} ",
            "notificationChannels{mentionInApp mentionEmail assignmentInApp assignmentEmail replyInApp replyEmail ",
            "reactionInApp reactionEmail automationInApp automationEmail ownedItemUpdateInApp ownedItemUpdateEmail}}"
        ));
    }
    const ITEM: &str = "{id title revision groupId parentItemId updateCount}";
    const SNAPSHOT: &str = "{board{id workspaceId name position revision state} groups{id boardId revision state collapsed name position color itemCount subitemCount subitemCounts{itemId count}} items{id boardId name groupId revision parentItemId updateCount}}";
    const NAVIGATION: &str = "{me{id name role canAssign canMention canEditBoard profileLabel avatarDataUrl} people{id name role canAssign canMention canEditBoard profileLabel avatarDataUrl} workspaces{id name position revision state isClosed folders memberIds createdBy} boards{id workspaceId name position revision state folder accessType isTemplate favorite subscriberIds} recentWorkspaceIds favoriteBoardIds}";
    const WORKSPACE_DETAILS: &str = concat!(
        "{assets{boardId creator createdAt modifiedAt folder isTemplate favorite} ",
        "collaborators{name title email owner}}"
    );
    const INTEGRATION: &str = concat!(
        "{id boardId revision name kind groupId phoneColumnId reportedByColumnId ",
        "messageColumnId enabled hasToken actorId createdBy}"
    );
    const VIEW: &str = "{id boardId position isMain name filter shared owner kind issues settings{form{title description accentColor backgroundColor headerAlignment destinationGroupId acceptResponses submitButtonText successTitle successMessage submitAgain importIssues questions{columnId kind title description visible required showWhen{columnId values}}} chartWidgets{id name kind groupIds filters{columnId operator values currentUser relativeDate} filterMode filterGroup{mode filters{columnId operator values currentUser relativeDate} groups{mode filters{columnId operator values currentUser relativeDate} groups{mode filters{columnId operator values currentUser relativeDate} groups{mode filters{columnId operator values currentUser relativeDate} groups{mode filters{columnId operator values currentUser relativeDate}}}}}} breakdownColumnId dateColumnId stackColumnId aggregation valueColumnId dateBucket includeEmpty includeSubitems configurationNote} search locationColumnId statusColumnId dateColumnId endDateColumnId configurationNote filters{columnId operator values currentUser relativeDate} filterMode filterGroup{mode filters{columnId operator values currentUser relativeDate} groups{mode filters{columnId operator values currentUser relativeDate} groups{mode filters{columnId operator values currentUser relativeDate} groups{mode filters{columnId operator values currentUser relativeDate}}}}} sorts{columnId direction statusSort} groupIds hiddenColumnIds columnOrder columnWidths{columnId width} collapsedGroupIds presentation groupByColumnId showEmptyGroups groupByStatusSort groupByDirection} revision filters{statusValues includeEmptyStatus groupIds}}";
    const COLUMNS: &str = "{actorId userPresentation{revision dateFormat timeFormat calendarToday calendarWeekStart} boardRevision canManage columns{id title kind position width revision legacyField isImportedConnection labels{id name color position archived} connectionConfig{boardIds allowMultiple} connectedBoards{id name workspaceName} button{text color} autoNumber{acrossBoard descending prefix} progressTracking{sources{columnId basisPoints}} statusCompletion{key label isDone state} formula{expression scope} mirror{connectionColumnId targets{boardId columnId} numbers doneOnly} extraction{sourceColumnId mode instructions}} hiddenColumns{id title kind position width revision legacyField isImportedConnection labels{id name color position archived} connectionConfig{boardIds allowMultiple} connectedBoards{id name workspaceName} button{text color} autoNumber{acrossBoard descending prefix} progressTracking{sources{columnId basisPoints}} statusCompletion{key label isDone state} formula{expression scope} mirror{connectionColumnId targets{boardId columnId} numbers doneOnly} extraction{sourceColumnId mode instructions}} cells{columnId itemId revision value{kind value{__typename ... on TextCellValue{text audit{actorId actorName at localDate localTime}} ... on FilesCellValue{count} ... on ProgressTrackingCellValue{basisPoints} ... on FormulaCellValue{numberText error applicable} ... on MirrorCellValue{kind values{itemId boardId itemName columnId text color done} numberResult doneOnly issue} ... on TimeTrackingCellValue{completedSeconds runningSince runningId} ... on CheckboxCellValue{checked} ... on DateCellValue{date time} ... on LinkCellValue{url label} ... on EmailCellValue{address label} ... on PhoneCellValue{number country} ... on CountryCellValue{code name} ... on LocationCellValue{address latitude longitude} ... on TimelineCellValue{start end} ... on DocCellValue{title html} ... on VoteCellValue{voters checked} ... on PeopleCellValue{people} ... on DropdownCellValue{labelIds} ... on TagsCellValue{tags} ... on ConnectionCell{itemRevision columnRevision links{itemId boardId itemName available} totalCount hasMore originalText}}}}}";
    const STATUS_CHOICE: &str = "{key label color state}";
    const STATUS_CELL: &str = "{itemId revision value}";
    const STATUS_TABLE: &str =
        "{columnId title choices{key label color state} cells{itemId revision value}}";
    const STATUS_LABELS: &str = "{actorId columnId choices{key label color state} canEdit}";
    const CONNECTION_CELL: &str = "{itemRevision columnRevision links{itemId boardId itemName available} totalCount hasMore originalText}";
    const CONNECTION_PREVIEW: &str = "{boardId itemId boardName itemName groupId groupName groupColor canEdit canApprove columns{actorId userPresentation{revision dateFormat timeFormat calendarToday calendarWeekStart} boardRevision canManage columns{id title kind position width revision legacyField isImportedConnection labels{id name color position archived} connectionConfig{boardIds allowMultiple} connectedBoards{id name workspaceName} button{text color} autoNumber{acrossBoard descending prefix} progressTracking{sources{columnId basisPoints}} statusCompletion{key label isDone state} formula{expression scope} mirror{connectionColumnId targets{boardId columnId} numbers doneOnly} extraction{sourceColumnId mode instructions}} hiddenColumns{id title kind position width revision legacyField isImportedConnection labels{id name color position archived} connectionConfig{boardIds allowMultiple} connectedBoards{id name workspaceName} button{text color} autoNumber{acrossBoard descending prefix} progressTracking{sources{columnId basisPoints}} statusCompletion{key label isDone state} formula{expression scope} mirror{connectionColumnId targets{boardId columnId} numbers doneOnly} extraction{sourceColumnId mode instructions}} cells{columnId itemId revision value{kind value{__typename ... on TextCellValue{text audit{actorId actorName at localDate localTime}} ... on FilesCellValue{count} ... on ProgressTrackingCellValue{basisPoints} ... on FormulaCellValue{numberText error applicable} ... on MirrorCellValue{kind values{itemId boardId itemName columnId text color done} numberResult doneOnly issue} ... on TimeTrackingCellValue{completedSeconds runningSince runningId} ... on CheckboxCellValue{checked} ... on DateCellValue{date time} ... on LinkCellValue{url label} ... on EmailCellValue{address label} ... on PhoneCellValue{number country} ... on CountryCellValue{code name} ... on LocationCellValue{address latitude longitude} ... on TimelineCellValue{start end} ... on DocCellValue{title html} ... on VoteCellValue{voters checked} ... on PeopleCellValue{people} ... on DropdownCellValue{labelIds} ... on TagsCellValue{tags} ... on ConnectionCell{itemRevision columnRevision links{itemId boardId itemName available} totalCount hasMore originalText}}}}} statusLabels{actorId columnId choices{key label color state} canEdit} people{id username email role active teams} teamNames{id name}}";
    const FILE_PAGE: &str = "{boardId columnId itemId itemRevision columnRevision totalCount files{id name size contentType ownerId createdAt postId canRemove} hasMore offset}";
    const AUTOMATION_CATALOG: &str = "{boardName columns{id name kind choices{value name}} triggers actions maximumConditions maximumActions maximumRules people{id name canAssign canMention team} items{id name}}";
    const AUTOMATION_RULE: &str = "{id name trigger conditions actions enabled revision disposition dependencyIssue productColumnId assigneeIds sourceRecipes evidence decision canonicalRuleId definition{trigger{kind columnId value previousValue} conditions{columnId operator value} actions{kind columnId value personIds days recipient title message dateBasis} conditionsMode actionGroups{conditions{columnId operator value} actions{kind columnId value personIds days recipient title message dateBasis} mode}} position archived createdBy createdAt}";
    const AUTOMATION_HISTORY: &str = "{runs{id idempotencyKey ruleId ruleName ruleRevision itemId itemRevision actorId outcome triggerSnapshot actionSnapshot createdAt} hasMore}";
    const NOTIFICATION: &str = "{id boardId itemId automationId kind title message senderName excerpt pushEligible dontMissRoot boardName itemName automationName createdAt createdAtIso readAt seenAt}";
    const INBOX: &str = "{unread hasMore notifications{id boardId itemId automationId kind title message senderName excerpt pushEligible dontMissRoot boardName itemName automationName createdAt createdAtIso readAt seenAt}}";
    const HOME: &str = "{personName canCreateBoard unread favorites{boardId name workspaceName favorite} recent{boardId name workspaceName favorite} workspaces{id name} theme{mode background homeBackground surface raised foreground secondary accent selected outline link favorites favoriteStar art artPanel artRow artGreen artAmber artRed}}";
    const THEME_STATE: &str = "{preference palette{mode background homeBackground surface raised foreground secondary accent selected outline link favorites favoriteStar art artPanel artRow artGreen artAmber artRed}}";
    const PROFILE: &str = "{id revision name email role title phone mobilePhone location birthday workAnniversary avatarDataUrl}";
    const NOTIFICATION_SETTINGS: &str = "{revision email pushEnabled emailEnabled mentions assignments replies reactions automations deliveryStatus}";
    const MY_WORK: &str = concat!(
        "{preferences{revision boardIds personIds hideDone} ",
        "boards{id name workspaceName canCreate} people{id name} canCreate ",
        "buckets{kind totalCount nextOffset items{id name boardId boardName groupId groupName ",
        "parentItemId due status{id name color} dateColumn{id name} statusColumn{id name} ",
        "people{id name} isDone}}}"
    );
    const ACTIVITY: &str =
        "{id boardId itemId actorId actorName occurredAt field before after revision}";
    const ARCHIVE: &str = "{boardRevision canManage total hasMore itemOffset items{id title sourceId groupName parentName revision state effectiveState restorable groupActive restoreBlockReason} groups{id name revision deleted} nextGroupOffset columns{id title kind state}}";
    const BOARD_RECORD: &str = "{id workspaceId name position revision state folder accessType isTemplate favorite subscriberIds}";
    const GROUP_RECEIPT: &str = "{boardId groupId boardRevision}";
    const FOLD_RECEIPT: &str = "{boardId viewRevision}";
    const ORDER_RECEIPT: &str = "{boardId boardRevision}";
    const LIFECYCLE_RECEIPT: &str = "{operationId itemId boardId}";
    const SELECTION_RECEIPT: &str = "{boardId operationId affectedIds destinationBoardId}";
    const REORDER_RECEIPT: &str = "{operationId itemId boardId}";
    const ITEM_IMPORT: &str = concat!(
        "{id fileName revision state preview{headers rows distinctValues totalRows headerRow sheets sheet} ",
        "configuration{boardRevision groupId headerRow sheet itemNameIndex duplicates matchColumnId ",
        "columns{sourceIndex columnId createColumn dateFormat numberFormat people{source personIds}}} ",
        "issues{row column value message} error receipt{added updated skipped updatedItem}}",
    );
    match field {
        "navigation" => Some(NAVIGATION),
        "csvImport" | "csvImports" | "validateItemImport" | "importSpreadsheetItems" => {
            Some(ITEM_IMPORT)
        }
        "postSeen" => Some("{count readers{personId displayName seenAt} hasMore}"),
        "workspaceChats" => Some(
            "{channels{workspaceId name canSend latestMessageText latestMessageAt} hasMore nextSkip}",
        ),
        "workspaceChat" => Some(
            "{channel{workspaceId name canSend latestMessageText latestMessageAt} messages{id workspaceId sequence authorId authorName text createdAt deletedAt canDelete} hasMore nextBeforeSequence}",
        ),
        "sendWorkspaceChatMessage" | "deleteWorkspaceChatMessage" => {
            Some("{id workspaceId sequence authorId authorName text createdAt deletedAt canDelete}")
        }
        "workspaceDetails" => Some(WORKSPACE_DETAILS),
        "createBoard" => Some("{id workspaceId name}"),
        "home" => Some(HOME),
        "theme" | "setThemePreference" => Some(THEME_STATE),
        "personalProfile" | "saveProfileTitle" => Some(PROFILE),
        "notificationSettings" | "saveNotificationSettings" => Some(NOTIFICATION_SETTINGS),
        "myWork" => Some(MY_WORK),
        "saveMyWorkPreferences" => Some("{revision boardIds personIds hideDone}"),
        "myWorkCreateGroups" => Some("{id name}"),
        "createMyWorkItem" => Some("{id boardId groupId name revision}"),
        "quickSearch" => Some("{rows{kind id boardId title subtitle} recents total hasMore}"),
        "setBoardFavorite" | "recordBoardVisit" => None,
        "boardRecord" | "archivedBoards" | "renameBoard" | "changeBoardState" | "moveBoard"
        | "setBoardFolder" | "setBoardTemplate" | "setBoardAccess" | "copyBoardStructure" => {
            Some(BOARD_RECORD)
        }
        "board" => Some(SNAPSHOT),
        "mainTableItem" | "saveItem" | "moveItem" | "createKanbanItem" => Some(ITEM),
        "saveMapView" | "saveVisualView" | "saveBoardView" | "duplicateBoardView" => Some(VIEW),
        "visualReport" => Some(
            "{boardId viewId viewRevision boardRevision matchedItems lanes{id name color total} cards{id name revision groupId statusLabelId people startDate endDate color} issues peopleColumnId peopleColumnName today timeZone weekStart}",
        ),
        "chartReport" => Some(
            "{boardId viewId viewRevision boardRevision evaluatedAt timeZone policy widgets{id name kind total matchedItems plottedItems issues mapPoints{id name address latitude longitude} series{id name color points{key label value color}}}}",
        ),
        "mapReport" => Some(
            "{boardId viewId viewRevision matchedItems points{id name address latitude longitude} issues evaluatedAt timeZone}",
        ),
        "viewFacets" => {
            Some("{matchedItems columns{columnId values{value label count color} hasMore} issues}")
        }
        "mondayAccountCatalog" => {
            Some("{files imports{id fileName subdomain state message createdAt}}")
        }
        "mondayAccountDetails" => Some("{rows{title subtitle fields} more}"),
        "viewPrincipals" => Some("{id name label kind eligible avatarDataUrl}"),
        "columns"
        | "saveColumn"
        | "saveColumnOptions"
        | "changeColumnState"
        | "reorderBoardResources" => Some(COLUMNS),
        "pressColumnButton" => None,
        "extractionAvailability" => Some("{aiConfigured message}"),
        "runColumnExtraction" => Some("{text found itemRevision columnRevision sourceName}"),
        "saveExtractedValue" => Some(
            "{columnId itemId revision value{kind value{__typename ... on TextCellValue{text}}}}",
        ),
        "timeTrackingHistory" => {
            Some("{sessions{id actorId actorName startedAt endedAt revision edited} hasMore}")
        }
        "changeTimeSession" => Some(
            "{columnId itemId revision value{kind value{__typename ... on TimeTrackingCellValue{completedSeconds runningSince runningId}}}}",
        ),
        "statusTable" => Some(STATUS_TABLE),
        "statusLabels" => Some(STATUS_LABELS),
        "accountStatusDefaults" | "saveAccountStatusDefaults" => {
            Some("{revision labels{id name color}}")
        }
        "saveStatusCell" => Some(STATUS_CELL),
        "saveCell" => Some(
            "{columnId itemId revision value{kind value{__typename ... on TextCellValue{text audit{actorId actorName at localDate localTime}} ... on FilesCellValue{count} ... on ProgressTrackingCellValue{basisPoints} ... on FormulaCellValue{numberText error applicable} ... on MirrorCellValue{kind values{itemId boardId itemName columnId text color done} numberResult doneOnly issue} ... on TimeTrackingCellValue{completedSeconds runningSince runningId} ... on CheckboxCellValue{checked} ... on DateCellValue{date time} ... on LinkCellValue{url label} ... on EmailCellValue{address label} ... on PhoneCellValue{number country} ... on CountryCellValue{code name} ... on LocationCellValue{address latitude longitude} ... on TimelineCellValue{start end} ... on DocCellValue{title html} ... on VoteCellValue{voters checked} ... on PeopleCellValue{people} ... on DropdownCellValue{labelIds} ... on TagsCellValue{tags} ... on ConnectionCell{itemRevision columnRevision links{itemId boardId itemName available} totalCount hasMore originalText}}}}",
        ),
        "saveStatusLabel" => Some(STATUS_CHOICE),
        "users" => Some("{id username email role active teams}"),
        "boardFileColumn" | "itemFiles" => Some(FILE_PAGE),
        "linkedUpdate" => Some(
            "{boardId itemId itemRevision targetPostId posts{id parentId authorId authorName body html bodyFormat mentionIds files{id name size contentType ownerId createdAt postId canRemove} createdAt edited pinned replyCount canEdit historical reactions{kind count selected people}}}",
        ),
        "itemConversation" | "saveItemPost" | "changeItemPost" => Some(
            "{boardId itemId itemRevision totalCount offset hasMore canWrite mentionTargets{id label kind canMention} posts{id parentId authorId authorName body html bodyFormat mentionIds files{id name size contentType ownerId createdAt postId canRemove} createdAt edited pinned replyCount canEdit historical reactions{kind count selected people}}}",
        ),
        "conversationReplies" => Some(
            "{boardId itemId itemRevision rootId replyCount offset hasMore posts{id parentId authorId authorName body html bodyFormat mentionIds files{id name size contentType ownerId createdAt postId canRemove} createdAt edited pinned replyCount canEdit historical reactions{kind count selected people}}}",
        ),
        "scheduledPosts" => Some(
            "{posts{id itemId parentId authorId html bodySource bodyFormat scheduledAt state revision createdAt publishedAt nextAttemptAt attempts automaticAttempts error files{id name size contentType ownerId createdAt postId canRemove}} hasMore}",
        ),
        "schedulePost"
        | "cancelScheduledPost"
        | "retryScheduledPost"
        | "editScheduledPost"
        | "publishScheduledPost" => Some(
            "{id itemId parentId authorId html bodySource bodyFormat scheduledAt state revision createdAt publishedAt nextAttemptAt attempts automaticAttempts error files{id name size contentType ownerId createdAt postId canRemove}}",
        ),
        "submitBoardForm" => Some(
            "{submissionId boardId viewId itemId formRevision successTitle successMessage submitAgain}",
        ),
        "automationCatalog" => Some(AUTOMATION_CATALOG),
        "automationRules"
        | "saveAutomationRule"
        | "setAutomationRuleEnabled"
        | "archiveAutomationRule"
        | "resolveAutomationRule" => Some(AUTOMATION_RULE),
        "automationHistory" => Some(AUTOMATION_HISTORY),
        "notificationInbox" => Some(INBOX),
        "markNotificationRead" => Some(NOTIFICATION),
        "capturedItemActivity" => Some(
            "{boardId itemId offset search hasMore totalCount capturedAt notice entries{id actorName occurredAt localDate localTime description columnName previousValue currentValue}}",
        ),
        "itemRevisionEntries" | "boardRevisionEntries" => Some(ACTIVITY),
        "connectionPreview" => Some(CONNECTION_PREVIEW),
        "connectionBoards" => Some("{items{id name workspaceName} hasMore}"),
        "mirrorChoices" => Some("{id name columns{id name kind}}"),
        "connectionItems" => {
            Some("{items{id boardId name boardName groupId groupName groupColor} hasMore offset}")
        }
        "connectionCell" | "saveBoardConnections" => Some(CONNECTION_CELL),
        "boardLifecycleItems" => Some(ARCHIVE),
        "changeItemState" => Some(LIFECYCLE_RECEIPT),
        "changeItems" => Some(SELECTION_RECEIPT),
        "saveGroup" | "changeGroupState" => Some(GROUP_RECEIPT),
        "reorderGroups" => Some(ORDER_RECEIPT),
        "setMainTableFold" => Some(FOLD_RECEIPT),
        "reorderItem" => Some(REORDER_RECEIPT),
        "boardIntegrations" | "saveBoardIntegration" => Some(INTEGRATION),
        _ => None,
    }
}

fn canonical_table_call(
    board: &str,
    field: &'static str,
    body: Option<&Value>,
    query: &Query,
    window: Option<(&str, &str)>,
) -> Result<Call, EditError> {
    let body = body.ok_or(EditError::InvalidDraft)?;
    let mut variables = json!({"boardId":board,"viewId":body.get("view_id"),"viewSettings":body.get("settings").filter(|settings| !settings.is_null()).map(Value::to_string)});
    let mut declarations = String::from("$boardId:UUID!,$viewId:UUID,$viewSettings:String");
    let mut arguments = String::from("boardId:$boardId,viewId:$viewId,viewSettings:$viewSettings");
    let rows = "items{id title revision parentItemId groupId updateCount}";
    let selection = match field {
        "board" => {
            arguments.push_str(",includeItems:false,includeColumnSummaries:true");
            let saved = selection_for("saveVisualView").expect("saved view selection");
            format!(
                "searchRevision previewTitles previewParents{{ordinal parent}} savedView{saved} viewGroups{{id name color totalCount subitemCount sourceGroupId statusColumnId statusLabelId}} issues columnSummaries{{groupId columnId labelId count start end value}} groups{{id name color revision collapsed itemCount subitemCount subitemCounts{{itemId count}} summaries{{columnId labelId count start end value}}}}"
            )
        }
        "mainTableWindow" => {
            let (offset, limit) = window.ok_or(EditError::InvalidDraft)?;
            variables["offset"] =
                json!(offset.parse::<i32>().map_err(|_| EditError::InvalidDraft)?);
            variables["limit"] = json!(limit.parse::<i32>().map_err(|_| EditError::InvalidDraft)?);
            declarations.push_str(",$offset:Int!,$limit:Int!");
            arguments.push_str(",offset:$offset,limit:$limit");
            if let Some(item) = query.get("item") {
                variables["itemId"] = json!(item);
                declarations.push_str(",$itemId:UUID!");
                arguments.push_str(",itemId:$itemId");
            }
            let columns = selection_for("columns").expect("column selection");
            let status = selection_for("statusTable").expect("status selection");
            format!(
                "offset boardRevision viewRevision searchRevision {rows} columns{columns} status{status}"
            )
        }
        "groupSelection" => {
            variables["groupId"] = json!(query.required("group")?);
            declarations.push_str(",$groupId:String!");
            arguments.push_str(",groupId:$groupId");
            format!("groupId boardRevision viewRevision searchRevision {rows}")
        }
        "rangeSelection" => {
            variables["anchorId"] = json!(query.required("anchor")?);
            variables["targetId"] = json!(query.required("target")?);
            declarations.push_str(",$anchorId:UUID!,$targetId:UUID!");
            arguments.push_str(",anchorId:$anchorId,targetId:$targetId");
            format!(
                "anchorId targetId boardRevision viewRevision searchRevision {rows} groups{{groupId itemIds}}"
            )
        }
        _ => return Err(EditError::InvalidDraft),
    };
    Ok(Call {
        field,
        document: format!("query({declarations}){{{field}({arguments}){{{selection}}}}}"),
        variables,
    })
}

fn snapshot_call(board: &str) -> Result<Call, EditError> {
    call(
        "board",
        "query",
        &[("boardId", "UUID!")],
        &[],
        Some(json!({ "boardId": board })),
    )
}

fn main_table_window_call(
    board: &str,
    offset: &str,
    limit: &str,
    query: &Query,
) -> Result<Call, EditError> {
    let offset: i32 = offset.parse().map_err(|_| EditError::Transport)?;
    let limit: i32 = limit.parse().map_err(|_| EditError::Transport)?;
    let columns = selection_for("columns").expect("typed column selection");
    let status = selection_for("statusTable").expect("status selection");
    let mut variables = json!({"boardId": board, "offset": offset, "limit": limit});
    let (declarations, arguments, stamp) = main_table_projection(query, &mut variables)?;
    let (item_declaration, item_argument) = if let Some(item) = query.get("item") {
        if offset != 0 || limit != 1 {
            return Err(EditError::Transport);
        }
        let item = Uuid::parse_str(&item).map_err(|_| EditError::Transport)?;
        if item.is_nil() {
            return Err(EditError::Transport);
        }
        variables["itemId"] = json!(item);
        (",$itemId:UUID!", ",itemId:$itemId")
    } else {
        ("", "")
    };
    Ok(Call {
        field: "mainTableWindow",
        document: format!(
            "query($boardId:UUID!,$offset:Int!,$limit:Int!{declarations}{item_declaration}){{mainTableWindow(boardId:$boardId,offset:$offset,limit:$limit{arguments}{item_argument}){{{stamp}offset boardRevision viewRevision items{{id title revision parentItemId updateCount}} columns{columns} status{status}}}}}"
        ),
        variables,
    })
}

fn main_table_projection(
    query: &Query,
    variables: &mut Value,
) -> Result<(&'static str, &'static str, &'static str), EditError> {
    let search = query.get("search").filter(|search| !search.is_empty());
    let filters: Option<ViewFilters> = query
        .get("filters")
        .map(|filters| serde_json::from_str(&filters))
        .transpose()
        .map_err(|_| EditError::Transport)?;
    let filters = filters.filter(|filters| *filters != ViewFilters::default());
    if search.is_none() && filters.is_none() {
        return Ok(("", "", ""));
    }
    variables["search"] = json!(search);
    variables["filters"] = json!(filters.map(|filters| {
        json!({
            "statusValues": filters.status_values,
            "includeEmptyStatus": filters.include_empty_status,
            "groupIds": filters.group_ids,
        })
    }));
    Ok((
        ",$search:String,$filters:GqlViewFilters",
        ",search:$search,filters:$filters",
        "searchRevision ",
    ))
}

fn board_call(board: &str, field: &'static str, kind: &str, arg: &str) -> Result<Call, EditError> {
    let ty = if field == "boardTagSuggestions" {
        "String"
    } else {
        "UUID!"
    };
    call(field, kind, &[(arg, ty)], &[], Some(json!({ arg: board })))
}

fn board_input(field: &'static str, board: &str, input: String) -> Result<Call, EditError> {
    call(
        field,
        "mutation",
        &[("boardId", "UUID!"), ("input", "String!")],
        &[],
        Some(json!({ "boardId": board, "input": input })),
    )
}

fn item_read(board: &str, item: &str, field: &'static str) -> Result<Call, EditError> {
    call(
        field,
        "query",
        &[("boardId", "UUID!"), ("itemId", "UUID!")],
        &[],
        Some(json!({"boardId": board, "itemId": item})),
    )
}

fn item_write(
    board: &str,
    item: Option<&str>,
    field: &'static str,
    input_text: &Option<String>,
) -> Result<Call, EditError> {
    match item {
        Some(item) => call(
            field,
            "mutation",
            &[
                ("boardId", "UUID!"),
                ("itemId", "UUID!"),
                ("input", "String!"),
            ],
            &[],
            Some(
                json!({"boardId": board, "itemId": item, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
        None => call(
            field,
            "mutation",
            &[("boardId", "UUID!"), ("input", "String!")],
            &[],
            Some(
                json!({"boardId": board, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
    }
}

fn group_write(
    board: &str,
    group: Option<&str>,
    field: &'static str,
    input_text: &Option<String>,
) -> Result<Call, EditError> {
    match group {
        Some(group) => call(
            field,
            "mutation",
            &[
                ("boardId", "UUID!"),
                ("groupId", "String!"),
                ("input", "String!"),
            ],
            &[],
            Some(json!({
                "boardId": board,
                "groupId": decode_segment(group)?,
                "input": input_text.clone().unwrap_or_else(|| "null".to_string()),
            })),
        ),
        None => call(
            field,
            "mutation",
            &[("boardId", "UUID!"), ("input", "String!")],
            &[],
            Some(
                json!({"boardId": board, "input": input_text.clone().unwrap_or_else(|| "null".to_string())}),
            ),
        ),
    }
}

fn lifecycle(
    board: &str,
    state: &str,
    extra_params: &[(&str, &str)],
    extra: Option<Value>,
) -> Result<Call, EditError> {
    let mut params = vec![("boardId", "UUID!"), ("state", "String!")];
    params.extend_from_slice(extra_params);
    let mut variables = json!({"boardId": board, "state": state});
    if let Some(Value::Object(extra)) = extra {
        if let Value::Object(map) = &mut variables {
            map.extend(extra);
        }
    }
    call(
        "boardLifecycleItems",
        "query",
        &params,
        &[],
        Some(variables),
    )
}

fn int(value: &str) -> Result<i64, EditError> {
    value.parse().map_err(|_| EditError::Transport)
}

pub(crate) fn decode_segment(value: &str) -> Result<String, EditError> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = bytes
                .get(index + 1..index + 3)
                .and_then(|pair| std::str::from_utf8(pair).ok())
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or(EditError::Transport)?;
            out.push(hex);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| EditError::Transport)
}

/// Decode one GraphQL response into the caller's DTO and its metadata.
pub fn decode<T: DeserializeOwned>(call: &Call, response: &Value) -> Result<(T, Meta), EditError> {
    if let Some(errors) = response.get("errors").and_then(Value::as_array)
        && let Some(error) = errors.first()
    {
        if personal_field(call.field) || pal_field(call.field) {
            match error["extensions"]["code"].as_str() {
                Some("CONFLICT") => return Err(EditError::Conflict),
                Some("ACCESS") => return Err(EditError::PermissionDenied),
                Some("UNAUTHENTICATED") => return Err(EditError::SessionRejected),
                _ => {}
            }
        }
        return Err(error_for(error));
    }
    let payload = response
        .get("data")
        .and_then(|data| data.get(call.field))
        .ok_or(EditError::Transport)?;
    if personal_field(call.field) || pal_field(call.field) {
        // This contract uses the typed camelCase wire fields directly.
        return T::deserialize(payload)
            .map(|settings| (settings, Meta::default()))
            .map_err(|_| EditError::Transport);
    }
    if matches!(
        call.field,
        "globalSearchJson"
            | "exportGlobalSearchJson"
            | "searchHomeJson"
            | "saveGlobalSearchJson"
            | "boardLog"
            | "accountDirectory"
            | "searchWorkspaceChoicesJson"
            | "searchSuggestionsJson"
    ) {
        let json = payload.as_str().ok_or(EditError::Transport)?;
        let data = serde_json::from_str(json).map_err(|_| EditError::Transport)?;
        return Ok((data, Meta::default()));
    }
    if call.field == "workspaceChat" && payload.is_null() {
        return Err(EditError::Missing);
    }
    let search_revision = if matches!(call.field, "board" | "mainTableWindow")
        && (call.variables["filters"].is_object()
            || call
                .variables
                .as_object()
                .is_some_and(|variables| variables.contains_key("viewId"))
            || call.variables["search"]
                .as_str()
                .is_some_and(|search| !search.trim().is_empty()))
    {
        let revision = payload["searchRevision"]
            .as_str()
            .and_then(|revision| Uuid::parse_str(revision).ok())
            .filter(|revision| !revision.is_nil())
            .ok_or(EditError::Transport)?;
        Some(revision)
    } else {
        None
    };
    let value = match payload {
        Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| payload.clone()),
        _ => payload.clone(),
    };
    let value = cell_payloads_to_client_wire(graphql_keys_to_snake(value));
    let value = if matches!(
        call.field,
        "createMyWorkItem" | "visualReport" | "chartReport" | "workspaceChats" | "workspaceChat"
    ) {
        // These DTOs retain `name`; table snapshots project item names to `title`.
        value
    } else {
        snapshot_keys_to_client_dto(value)
    };
    // Table pages and projected structures are decoded as a whole. Cloning
    // the entire cell grid and all titles for alternate shapes costs a frame.
    let mut candidates = Vec::new();
    if call.field != "mainTableWindow"
        && !(call.field == "board" && value.get("view_groups").is_some())
        && let Value::Object(object) = &value
    {
        for key in ["items", "groups"] {
            if let Some(value) = object.get(key) {
                candidates.push(value.clone());
            }
        }
        if let Some(Value::Array(boards)) = object.get("boards") {
            // The application's BoardRecord carries more than the client's catalog
            // summary; project the shared fields the navigation list needs.
            candidates.push(Value::Array(
                boards
                    .iter()
                    .map(|board| {
                        json!({
                            "id": board.get("id").cloned().unwrap_or(Value::Null),
                            "workspace_id": board.get("workspace_id").cloned().unwrap_or(Value::Null),
                            "name": board.get("name").cloned().unwrap_or(Value::Null),
                        })
                    })
                    .collect(),
            ));
        }
    }
    let value = std::iter::once(value)
        .chain(candidates)
        .find_map(|candidate| serde_json::from_value(candidate).ok())
        .ok_or(EditError::Transport)?;
    let mut meta = Meta {
        search_revision,
        ..Meta::default()
    };
    if let Some(boardcraft) = response
        .get("extensions")
        .and_then(|extensions| extensions.get("boardcraft"))
    {
        meta.editable = boardcraft
            .get("editable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        meta.manageable = boardcraft
            .get("manageable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        meta.board_revision = boardcraft.get("boardRevision").and_then(Value::as_i64);
        meta.view_revision = boardcraft.get("viewRevision").and_then(Value::as_i64);
    }
    Ok((value, meta))
}

pub fn decode_status_label_save(
    call: &Call,
    response: &Value,
) -> Result<(SavedStatusLabel, Meta), EditError> {
    let (choice, meta) = decode(call, response)?;
    // Keep the GraphQL selection compatible with hosts that only return the choice.
    let revisions = response
        .pointer("/extensions/boardcraft/statusLabelRevisions")
        .map(|value| serde_json::from_value::<StatusLabelRevisions>(value.clone()))
        .transpose()
        .map_err(|_| EditError::Transport)?;
    if revisions.is_some_and(|revisions| !revisions.is_valid()) {
        return Err(EditError::Transport);
    }
    Ok((SavedStatusLabel { choice, revisions }, meta))
}

pub fn decode_column_save<T: DeserializeOwned>(
    call: &Call,
    response: &Value,
) -> Result<(T, Meta), ColumnSaveError> {
    if let Some(error) = response
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|errors| errors.first())
        && error["extensions"]["http"].as_i64() == Some(422)
        && let Some(message) = error["message"]
            .as_str()
            .filter(|message| !message.trim().is_empty())
    {
        match error["extensions"]["code"].as_str() {
            Some("formula_invalid") => return Err(ColumnSaveError::FormulaInvalid(message.into())),
            Some("mirror_invalid") => return Err(ColumnSaveError::MirrorInvalid(message.into())),
            Some("extraction_invalid") => {
                return Err(ColumnSaveError::ExtractionInvalid(message.into()));
            }
            _ => (),
        }
    }
    decode(call, response).map_err(ColumnSaveError::from)
}

pub fn decode_time_session(
    call: &Call,
    response: &Value,
) -> Result<(TimeSessionOutcome, Meta), EditError> {
    if let Some(error) = response
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|errors| errors.first())
        && matches!(error["extensions"]["http"].as_i64(), Some(404 | 409 | 422))
        && error["extensions"]["code"].as_str() == Some("time_tracking_rejected")
        && let Some(message) = error["message"]
            .as_str()
            .filter(|message| !message.trim().is_empty())
    {
        return Ok((
            TimeSessionOutcome::Rejected(message.into()),
            Meta::default(),
        ));
    }
    decode(call, response)
}

pub fn decode_board_form<T: DeserializeOwned>(
    call: &Call,
    response: &Value,
) -> Result<(T, Meta), crate::BoardFormError> {
    if let Some(error) = response
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|errors| errors.first())
        && let (Some(code), Some(message)) = (
            error["extensions"]["code"].as_str(),
            error["message"].as_str(),
        )
        && matches!(
            code,
            "VALIDATION" | "CONFLICT" | "INACTIVE" | "NOT_FOUND" | "ACCESS"
        )
    {
        return Err(crate::BoardFormError::Rejected {
            code: code.into(),
            message: message.into(),
        });
    }
    if let Some(error) = response
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|errors| errors.first())
    {
        return Err(match error["extensions"]["http"].as_i64() {
            Some(401) => crate::EditError::SessionRejected,
            Some(403) => crate::EditError::PermissionDenied,
            Some(503) => crate::EditError::AccessUnavailable,
            _ => crate::EditError::Transport,
        }
        .into());
    }
    decode(call, response).map_err(crate::BoardFormError::from)
}

pub fn decode_extraction<T: DeserializeOwned>(
    call: &Call,
    response: &Value,
) -> Result<(T, Meta), ExtractionError> {
    if let Some(error) = response
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|errors| errors.first())
        && matches!(
            error["extensions"]["code"].as_str(),
            Some("extraction_rejected" | "extraction_not_configured")
        )
        && let Some(message) = error["message"]
            .as_str()
            .filter(|message| !message.trim().is_empty())
    {
        match error["extensions"]["http"].as_i64() {
            Some(409) => return Err(ExtractionError::Conflict(message.into())),
            Some(404 | 422) => return Err(ExtractionError::Rejected(message.into())),
            _ => (),
        }
    }
    decode(call, response).map_err(ExtractionError::from)
}

pub fn decode_item_import<T: DeserializeOwned>(
    call: &Call,
    response: &Value,
) -> Result<(T, Meta), ItemImportError> {
    if let Some(error) = response
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|errors| errors.first())
    {
        if error["extensions"]["code"].as_str() == Some("item_import_rejected")
            && let Some(message) = error["message"].as_str().filter(|s| !s.trim().is_empty())
        {
            match error["extensions"]["http"].as_i64() {
                Some(409) => return Err(ItemImportError::Conflict(message.into())),
                Some(422) => return Err(ItemImportError::Rejected(message.into())),
                _ => (),
            }
        }
        return Err(error_for(error).into());
    }
    // Spreadsheet strings are literal. In particular they can start with the
    // legacy JSON payload marker used elsewhere by the GraphQL adapter.
    fn import_keys_to_snake(value: Value) -> Value {
        match value {
            Value::Array(values) => {
                Value::Array(values.into_iter().map(import_keys_to_snake).collect())
            }
            Value::Object(values) => Value::Object(
                values
                    .into_iter()
                    .map(|(key, value)| (camel_to_snake(&key), import_keys_to_snake(value)))
                    .collect(),
            ),
            value => value,
        }
    }
    let value = response
        .get("data")
        .and_then(|data| data.get(call.field))
        .ok_or(EditError::Transport)?;
    let record = serde_json::from_value(import_keys_to_snake(value.clone()))
        .map_err(|_| EditError::Transport)?;
    Ok((record, Meta::default()))
}

fn graphql_keys_to_snake(value: Value) -> Value {
    match value {
        Value::Array(values) => {
            Value::Array(values.into_iter().map(graphql_keys_to_snake).collect())
        }
        Value::String(value) if value.starts_with("__boardcraft_json__") => {
            let encoded = &value["__boardcraft_json__".len()..];
            serde_json::from_str(encoded)
                .map(graphql_keys_to_snake)
                .unwrap_or(Value::String(value))
        }
        Value::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| {
                    // Preview titles are literal user text, never encoded JSON.
                    let value = if key == "previewTitles" {
                        value
                    } else {
                        graphql_keys_to_snake(value)
                    };
                    (camel_to_snake(&key), value)
                })
                .collect(),
        ),
        value => value,
    }
}

/// Turn a typed GraphQL cell payload back into the shared `CellValue` wire.
///
/// The GraphQL `CellPayload` union carries the same values as the shared
/// `CellValue` union, but GraphQL flattens each member into an object. The
/// client DTO decoder is unchanged: this restores `{kind, value}` before it runs.
fn cell_payloads_to_client_wire(value: Value) -> Value {
    match value {
        Value::Array(values) => Value::Array(
            values
                .into_iter()
                .map(cell_payloads_to_client_wire)
                .collect(),
        ),
        Value::Object(object) => {
            let mut object: Map<String, Value> = object
                .into_iter()
                .map(|(key, value)| (key, cell_payloads_to_client_wire(value)))
                .collect();
            if let (Some(Value::String(kind)), Some(Value::Object(payload))) =
                (object.get("kind").cloned(), object.get("value").cloned())
                && let Some(name) = payload
                    .get("__typename")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            {
                let mut payload = payload;
                payload.remove("__typename");
                let converted = match name.as_str() {
                    "TextCellValue" if matches!(kind.as_str(), "creation_log" | "last_updated") => {
                        payload
                            .remove("audit")
                            .filter(|audit| !audit.is_null())
                            .or_else(|| payload.remove("text"))
                            .unwrap_or(Value::Null)
                    }
                    "TextCellValue" => payload.remove("text").unwrap_or(Value::Null),
                    "FilesCellValue" => payload.remove("count").unwrap_or(Value::Null),
                    "ProgressTrackingCellValue" => {
                        payload.remove("basis_points").unwrap_or(Value::Null)
                    }
                    "CheckboxCellValue" => payload.remove("checked").unwrap_or(Value::Null),
                    _ => Value::Object(payload),
                };
                object.insert("value".into(), converted);
            }
            Value::Object(object)
        }
        value => value,
    }
}

fn snapshot_keys_to_client_dto(value: Value) -> Value {
    match value {
        Value::Array(values) => Value::Array(
            values
                .into_iter()
                .map(snapshot_keys_to_client_dto)
                .collect(),
        ),
        Value::Object(mut object) => {
            if let (Some(Value::Array(groups)), Some(Value::Array(items))) =
                (object.get("groups").cloned(), object.get("items").cloned())
            {
                let groups = groups
                    .into_iter()
                    .map(|mut group| {
                        if let Value::Object(ref mut group) = group {
                            let group_id = group.get("id").cloned();
                            let group_items = items
                                .iter()
                                .filter(|item| {
                                    group_id
                                        .as_ref()
                                        .is_some_and(|id| item.get("group_id") == Some(id))
                                })
                                .cloned()
                                .collect();
                            group.insert("items".into(), Value::Array(group_items));
                        }
                        group
                    })
                    .collect();
                object.insert("groups".into(), Value::Array(groups));
            }
            if let Some(Value::String(name)) = object.get("name").cloned()
                && !object.contains_key("title")
                && !object.contains_key("has_token")
                && !object.contains_key("enabled")
                && !(object.contains_key("kind") && object.contains_key("settings"))
                && object.contains_key("revision")
                && (object.contains_key("board_id")
                    || object.contains_key("group_id")
                    || object.contains_key("collapsed"))
            {
                object.insert("title".into(), Value::String(name));
            }
            if object.contains_key("items")
                && object.contains_key("collapsed")
                && let Some(Value::String(color)) = object.remove("color")
            {
                object.insert("colour".into(), Value::String(color));
            }
            Value::Object(
                object
                    .into_iter()
                    .map(|(key, value)| (key, snapshot_keys_to_client_dto(value)))
                    .collect(),
            )
        }
        value => value,
    }
}

fn camel_to_snake(key: &str) -> String {
    let mut result = String::with_capacity(key.len());
    for character in key.chars() {
        if character.is_ascii_uppercase() {
            result.push('_');
            result.push(character.to_ascii_lowercase());
        } else {
            result.push(character);
        }
    }
    result
}

fn error_for(error: &Value) -> EditError {
    let extensions = error.get("extensions");
    if let Some(code) = extensions
        .and_then(|extensions| extensions.get("code"))
        .and_then(Value::as_str)
    {
        return EditError::from_code(code);
    }
    match extensions
        .and_then(|extensions| extensions.get("http"))
        .and_then(Value::as_i64)
    {
        Some(401) => EditError::SessionRejected,
        Some(403) => EditError::PermissionDenied,
        Some(404) => EditError::Missing,
        Some(409) => EditError::Conflict,
        Some(413) | Some(422) => EditError::InvalidDraft,
        Some(503) => EditError::AccessUnavailable,
        Some(_) => EditError::HostFault,
        None => EditError::Transport,
    }
}

struct Query(Vec<(String, String)>);

impl Query {
    fn parse(raw: &str) -> Result<Self, EditError> {
        let mut pairs = Vec::new();
        if raw.is_empty() {
            return Ok(Self(pairs));
        }
        for pair in raw.split('&') {
            let (key, value) = pair.split_once('=').ok_or(EditError::Transport)?;
            pairs.push((decode_segment(key)?, decode_segment(value)?));
        }
        Ok(Self(pairs))
    }

    fn get(&self, key: &str) -> Option<String> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
    }

    fn required(&self, key: &str) -> Result<String, EditError> {
        self.get(key).ok_or(EditError::Transport)
    }

    fn bool(&self, key: &str, default: bool) -> bool {
        match self.get(key).as_deref() {
            Some("1" | "true") => true,
            Some("0" | "false") | None => default,
            Some(_) => default,
        }
    }

    fn int(&self, key: &str, default: i64) -> Result<i64, EditError> {
        match self.get(key) {
            Some(value) => value.parse().map_err(|_| EditError::Transport),
            None => Ok(default),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn worksheet_name_survives_preview_and_mapping() {
        let sheet = "Q1 + Q2 & café";
        let path = super::item_import_path(uuid::Uuid::nil(), uuid::Uuid::nil(), 2, Some(sheet));
        let read = super::translate("GET", &path, None).unwrap();
        assert_eq!(read.variables["sheet"], sheet);
        let mut draft = json!({
            "board_revision": 1, "header_row": 2, "item_name_index": 0,
            "duplicates": "skip", "match_column_id": "$name", "columns": []
        });
        assert!(super::item_import_configuration(Some(&draft)).unwrap()["sheet"].is_null());
        draft["sheet"] = json!(sheet);
        assert_eq!(
            super::item_import_configuration(Some(&draft)).unwrap()["sheet"],
            sheet
        );
        for name in [None, Some("QA & review + café")] {
            let path =
                super::item_import_validation_path(uuid::Uuid::nil(), uuid::Uuid::nil(), 1, name);
            let call = super::translate("POST", &path, Some(&draft)).unwrap();
            assert_eq!(call.variables["newBoardName"], json!(name));
            assert_eq!(call.variables["input"]["configuration"]["sheet"], sheet);
        }
    }

    #[test]
    fn account_catalog_and_chunk_decode_for_native_and_web() {
        let catalog = super::translate("GET", "/navigation/monday-account/catalog", None).unwrap();
        assert!(
            catalog
                .document
                .contains("files imports{id fileName subdomain state message createdAt}")
        );
        let response = json!({"data":{"mondayAccountCatalog":{"files":["one.zip"],"imports":[{"id":"run-1","fileName":"one.zip","subdomain":"demo","state":"done","message":"ok","createdAt":"now"}]}}});
        let (decoded, _) =
            super::decode_item_import::<crate::AccountImportCatalog>(&catalog, &response).unwrap();
        assert_eq!(decoded.imports[0].id, "run-1");
        let file = super::translate(
            "POST",
            "/navigation/monday-account/file",
            Some(&json!({"runId":"run-1","path":"a.txt"})),
        )
        .unwrap();
        let (encoded, _) = super::decode_item_import::<String>(
            &file,
            &json!({"data":{"mondayAccountFile":"AQID"}}),
        )
        .unwrap();
        assert_eq!(crate::decode_account_file(&encoded).unwrap(), vec![1, 2, 3]);
        assert!(crate::decode_account_file("!").is_err());
        let details = super::translate(
            "POST",
            "/navigation/monday-account/details",
            Some(&json!({"runId":"run-1","team":true,"search":"x","offset":0})),
        )
        .unwrap();
        let response = json!({"data":{"mondayAccountDetails":{"rows":[{"title":"A","subtitle":"B","fields":["C"]}],"more":true}}});
        let (page, _) =
            super::decode_item_import::<crate::AccountImportDetails>(&details, &response).unwrap();
        assert_eq!(page.rows[0].fields, vec!["C"]);
        assert!(page.more);
        assert_eq!(decoded.imports[0].file_name, "one.zip");
        assert_eq!(decoded.imports[0].created_at, "now");
        let body =
            crate::account_chunk_body(uuid::Uuid::nil(), "one.zip".into(), 0, 1, vec![1], false)
                .unwrap();
        let chunk =
            super::translate("POST", "/navigation/monday-account/chunk", Some(&body)).unwrap();
        for value in ["", "one.zip"] {
            let response = json!({"data":{"uploadMondayAccountChunk":value}});
            let (decoded, _) = super::decode_item_import::<String>(&chunk, &response).unwrap();
            assert_eq!(decoded, value);
        }
        assert!(
            crate::account_chunk_body(
                uuid::Uuid::nil(),
                "one.zip".into(),
                0,
                0,
                vec![0; 1024 * 1024 + 1],
                false
            )
            .is_err()
        );
    }

    #[test]
    fn monday_account_mutations_return_scalars_and_only_publication_waits_an_hour() {
        let import = super::translate(
            "POST",
            "/navigation/monday-account",
            Some(&json!({"fileName": "account.zip", "subdomain": "demo", "skipExisting": true})),
        )
        .unwrap();
        assert_eq!(
            import.search_timeout(),
            Some(std::time::Duration::from_secs(3600))
        );
        assert!(import.document.contains("skipExisting:$skipExisting"));
        assert_eq!(import.variables["skipExisting"], true);
        let message = "Imported 3 boards, skipped 1 existing board.";
        let result = json!({"data": {"importMondayAccount": message}});
        assert_eq!(
            super::decode_item_import::<String>(&import, &result)
                .unwrap()
                .0,
            message
        );
        let poll = super::translate(
            "POST",
            "/navigation/monday-account/progress",
            Some(&json!({"cancel": false, "paused": null})),
        )
        .unwrap();
        assert!(poll.document.contains("paused:$paused"));
        assert!(poll.variables["paused"].is_null());
        assert_eq!(poll.search_timeout(), None);
        for status in ["", "Reading 2 of 6"] {
            let result = json!({"data": {"mondayAccountProgress": status}});
            assert_eq!(
                super::decode_item_import::<String>(&poll, &result)
                    .unwrap()
                    .0,
                status
            );
        }
    }

    #[test]
    fn pal_settings_keep_keys_write_only_and_use_accepted_revisions() {
        use crate::{PalEdit, PalPersonal, PalSettings};
        let call = |edit: PalEdit| {
            let body = serde_json::to_string(&edit).unwrap();
            super::translate_text("POST", "/navigation/pal-settings", Some(&body)).unwrap()
        };
        let read = call(PalEdit::Read {
            refresh_models: true,
        });
        assert_eq!(read.field, "sidekickSettings");
        assert_eq!(read.variables, json!({"refreshModels": true}));
        let settings = PalSettings::default();
        let response = json!({"data":{"sidekickSettings": settings}});
        assert_eq!(decode::<PalSettings>(&read, &response).unwrap().0, settings);
        let personal = call(PalEdit::Personal(PalPersonal {
            revision: 7,
            ..Default::default()
        }));
        assert_eq!(personal.field, "savePersonalSidekick");
        let input = &personal.variables["input"];
        assert_eq!(input["expectedRevision"], 7);
        assert!(input.get("ownerId").is_none());
        assert!(input.get("defaultPersonality").is_none());
        let save = call(PalEdit::Provider {
            provider: "OPEN_AI".into(),
            model: "test".into(),
            api_key: Some("write-only-test".into()),
            expected_revision: 4,
        });
        assert_eq!(save.field, "saveSidekickProvider");
        assert!(save.document.contains("$expectedRevision: Long!"));
        assert!(!format!("{save:?}").contains("write-only-test"));
        let remove = call(PalEdit::Remove {
            provider: "OPEN_AI".into(),
            expected_revision: 5,
        });
        assert_eq!(remove.field, "removeSidekickProvider");
        assert_eq!(
            remove.variables,
            json!({"provider":"OPEN_AI","expectedRevision":5})
        );
    }

    #[test]
    fn personal_settings_use_typed_revision_checked_graphql_inputs() {
        use crate::{PersonalEdit::*, PersonalSettings};
        let path = "/navigation/personal-settings";
        let read = translate("GET", path, None).unwrap();
        assert_eq!(read.field, "currentUser");
        let accepted = PersonalSettings {
            name: "Alex".into(),
            revision: 7,
            current_year: 2026,
            time_zones: vec!["Australia/Brisbane".into()],
            time_zone_offsets: vec![600],
            effective_working_status: "IN_OFFICE".into(),
            ..Default::default()
        };
        let response = json!({"data":{"currentUser":accepted}});
        assert_eq!(
            decode::<PersonalSettings>(&read, &response).unwrap().0,
            accepted
        );
        let id = Uuid::from_u128(100);
        let edits = [
            (
                "saveUserProfile",
                Profile {
                    expected_revision: 7,
                    name: "Alex".into(),
                    email: None,
                    profile: Default::default(),
                },
            ),
            (
                "saveUserRegionalPreferences",
                Regional {
                    expected_revision: 7,
                    regional_preferences: Default::default(),
                },
            ),
            (
                "addUserTimeOff",
                AddTimeOff {
                    expected_revision: 7,
                    id,
                    start_date: "2026-12-16".into(),
                    end_date: "2026-12-17".into(),
                },
            ),
            (
                "removeUserTimeOff",
                RemoveTimeOff {
                    expected_revision: 7,
                    id,
                },
            ),
            (
                "saveUserWorkingStatus",
                WorkingStatus {
                    expected_revision: 7,
                    working_status: Default::default(),
                },
            ),
            (
                "saveUserNotificationChannels",
                Channels {
                    expected_revision: 7,
                    email: None,
                    notification_preferences: Default::default(),
                    notification_channels: Default::default(),
                },
            ),
        ];
        for (field, edit) in edits {
            let call = translate("PUT", path, Some(&json!(edit))).unwrap();
            assert_eq!(call.field, field);
            assert_eq!(call.variables["input"]["expectedRevision"], 7);
            assert!(call.document.contains("Input!"));
            assert!(call.document.contains("ownedItemUpdateInApp"));
            let stale = json!({"errors":[{"extensions":{"code":"CONFLICT"}}]});
            assert_eq!(
                decode::<PersonalSettings>(&call, &stale).unwrap_err(),
                crate::EditError::Conflict
            );
        }
    }

    #[test]
    fn account_directory_retains_action_and_response_names() {
        use crate::teams::{DirectoryAction, DirectoryPage, DirectoryQuery, DirectoryRequest};
        let id = Uuid::from_u128(471);
        let request = DirectoryRequest {
            query: DirectoryQuery {
                team: Some(id),
                ..Default::default()
            },
            action: Some(DirectoryAction::CreateTeam {
                id,
                name: "R&D".into(),
                avatar: None,
                members: vec![],
            }),
        };
        let body = serde_json::to_value(request).unwrap();
        let call = translate("POST", "/navigation/directory", Some(&body)).unwrap();
        assert_eq!(call.field, "accountDirectory");
        assert_eq!(call.variables["input"], body.to_string());
        let page = DirectoryPage {
            current: id,
            active_admins: 2,
            boards: vec![crate::teams::TeamBoard {
                id,
                name: "Review".into(),
                workspace: "Main".into(),
            }],
            ..Default::default()
        };
        let response = json!({"data": {"accountDirectory": serde_json::to_string(&page).unwrap()}});
        let (decoded, _) = decode::<DirectoryPage>(&call, &response).unwrap();
        assert_eq!(decoded.boards[0].name, "Review");
        assert_eq!(decoded.active_admins, 2);
    }

    #[test]
    fn view_principals_keep_optional_authorized_avatar_projection() {
        let board = Uuid::from_u128(771);
        let call = translate(
            "POST",
            &format!("/navigation/boards/{board}/view-principals"),
            Some(&json!({"retained_ids":[]})),
        )
        .unwrap();
        assert!(call.document.contains("eligible avatarDataUrl"));
        let image = "data:image/png;base64,AQID";
        let response = json!({"data":{"viewPrincipals":[
            {"id":"person","name":"Person","label":"Person","kind":"Local","eligible":true,"avatarDataUrl":image},
            {"id":"legacy","name":"Legacy","label":"Legacy","kind":"Local","eligible":true},
            {"id":"team:1","name":"Team","label":"Team","kind":"Team","eligible":true,"avatarDataUrl":null}
        ]}});
        let (principals, _) = decode::<Vec<crate::ViewPrincipal>>(&call, &response).unwrap();
        assert_eq!(principals[0].avatar_data_url.as_deref(), Some(image));
        assert!(principals[1].avatar_data_url.is_none());
        assert!(principals[2].avatar_data_url.is_none());
        let denied = json!({"errors":[{"message":"Forbidden","extensions":{"http":403}}]});
        assert_eq!(
            decode::<Vec<crate::ViewPrincipal>>(&call, &denied),
            Err(EditError::PermissionDenied)
        );
    }

    #[test]
    fn canonical_table_catalogue_projection_keeps_definition_physical_identity_and_footers() {
        use crate::{TableStructure, TableViewQuery, TableWindow, ViewCatalog, ViewSettings};
        let board = Uuid::from_u128(701);
        let view = Uuid::from_u128(702);
        let actor = Uuid::from_u128(703);
        let item = Uuid::from_u128(704);
        let column = Uuid::from_u128(705);
        let fingerprint = Uuid::from_u128(706);
        let mut preview = ViewSettings::default();
        preview.search = "Preview search".into();
        preview.group_by_column_id = Some(column);
        let query = TableViewQuery::preview(Some(view), preview);
        let body = serde_json::to_value(&query).unwrap();
        let structure = translate(
            "POST",
            &format!("/navigation/boards/{board}/main-table/structure"),
            Some(&body),
        )
        .unwrap();
        assert_eq!(structure.variables["viewId"], json!(view));
        let settings: Value =
            serde_json::from_str(structure.variables["viewSettings"].as_str().unwrap()).unwrap();
        assert_eq!(settings["search"], "Preview search");
        assert!(structure.document.contains("sourceGroupId"));
        assert!(structure.document.contains("columnSummaries{groupId"));
        let saved = json!({"id":view,"boardId":board,"name":"Canonical","filter":"","shared":true,"owner":actor,"kind":"table","settings":{"search":"Saved search"},"revision":3,"position":0,"isMain":true,"issues":[]});
        let response = json!({"data":{"board":{"savedView":saved.clone(),"searchRevision":fingerprint,"issues":[],"groups":[{"id":"physical","name":"Physical","color":"#123456","revision":2,"collapsed":false,"itemCount":1,"subitemCount":0,"summaries":[]}],"viewGroups":[{"id":"$status:bucket","name":"Done","color":"#123456","totalCount":1,"subitemCount":0,"sourceGroupId":null,"statusColumnId":column,"statusLabelId":"done"}],"columnSummaries":[{"groupId":"$status:bucket","columnId":column,"labelId":"done","count":1,"start":null,"end":null,"value":null}]}},"extensions":{"boardcraft":{"editable":true,"manageable":true,"boardRevision":9,"viewRevision":3}}});
        let (wire, meta) = decode::<TableStructure>(&structure, &response).unwrap();
        let read = wire.checked(board, &query, meta).unwrap();
        assert_eq!(read.saved_view().unwrap().name, "Canonical");
        assert_eq!(
            read.saved_view().unwrap().settings.as_ref().unwrap().search,
            "Saved search"
        );
        assert_eq!(read.groups()[0].id(), "physical");
        assert_eq!(read.view_groups()[0].source_group_id, None);
        assert_eq!(
            read.column_summaries()[0].group_id.as_deref(),
            Some("$status:bucket")
        );
        assert_eq!(read.search_revision(), Some(fingerprint));
        let page_call = translate(
            "POST",
            &format!("/navigation/boards/{board}/main-table/window/0/1"),
            Some(&body),
        )
        .unwrap();
        assert_eq!(
            page_call.variables["viewSettings"],
            structure.variables["viewSettings"]
        );
        let page_reply = json!({"data":{"mainTableWindow":{"offset":0,"boardRevision":9,"viewRevision":3,"searchRevision":fingerprint,"items":[{"id":item,"title":"Physical identity","revision":2,"parentItemId":null,"groupId":"physical"}],"columns":{"actorId":actor,"userPresentation":{"revision":1,"dateFormat":"day_first","timeFormat":"twenty_four_hour"},"boardRevision":9,"canManage":true,"columns":[],"cells":[]},"status":null}}});
        let (page, _) = decode::<TableWindow>(&page_call, &page_reply).unwrap();
        let page = page.checked_view(0, 1).unwrap();
        assert_eq!(page.items[0].group_id.as_deref(), Some("physical"));
        assert!(page_call.document.contains("calendarToday"));
        assert!(page_call.document.contains("calendarWeekStart"));
        assert!(page.columns.user_presentation.calendar_today().is_none());
        assert!(
            page.columns
                .user_presentation
                .calendar_week_start()
                .is_none()
        );
        let mut dated_reply = page_reply.clone();
        dated_reply["data"]["mainTableWindow"]["columns"]["userPresentation"]["calendarToday"] =
            json!("2026-12-12");
        dated_reply["data"]["mainTableWindow"]["columns"]["userPresentation"]["calendarWeekStart"] =
            json!("sunday");
        let (dated_page, _) = decode::<TableWindow>(&page_call, &dated_reply).unwrap();
        let dated_page = dated_page.checked_view(0, 1).unwrap();
        assert_eq!(
            dated_page.columns.user_presentation.calendar_today(),
            Some("2026-12-12")
        );
        assert_eq!(
            dated_page.columns.user_presentation.calendar_week_start(),
            Some(crate::UserWeekStart::Sunday)
        );
        let preview_call = translate(
            "GET",
            &format!("/navigation/connections/{board}/preview/{item}"),
            None,
        )
        .unwrap();
        assert!(preview_call.document.contains("calendarToday"));
        assert!(preview_call.document.contains("calendarWeekStart"));
        for suffix in [
            format!("group-selection?group=%24status%3Abucket"),
            format!("range-selection?anchor={item}&target={item}"),
        ] {
            let call = translate(
                "POST",
                &format!("/navigation/boards/{board}/main-table/{suffix}"),
                Some(&body),
            )
            .unwrap();
            assert_eq!(
                call.variables["viewSettings"],
                structure.variables["viewSettings"]
            );
            assert!(call.document.contains("groupId"));
        }
        let catalog_call = translate(
            "GET",
            &format!("/navigation/boards/{board}/views/catalogue"),
            None,
        )
        .unwrap();
        let catalog_reply = json!({"data":{"viewCatalog":{"views":[saved],"selectedViewId":view,"boardRevision":9,"selectionRevision":2}}});
        let (catalog, _) = decode::<ViewCatalog>(&catalog_call, &catalog_reply).unwrap();
        assert_eq!(catalog.checked(board).unwrap().selected_view_id, view);
        for (method, suffix, input, field) in [
            (
                "PUT",
                "".to_owned(),
                json!({"id":view,"name":"Renamed","expected_revision":3,"kind":"table","settings":{}}),
                "saveBoardView",
            ),
            (
                "POST",
                format!("/{view}/duplicate"),
                json!({"expected_revision":3,"new_id":item,"name":"Copy"}),
                "duplicateBoardView",
            ),
            (
                "DELETE",
                format!("/{view}"),
                json!({"expected_revision":3}),
                "deleteBoardView",
            ),
            (
                "POST",
                "/reorder".to_owned(),
                json!({"expected_board_revision":9,"expected_selection_revision":2,"ids":[view]}),
                "reorderBoardViews",
            ),
        ] {
            assert_eq!(
                translate(
                    method,
                    &format!("/navigation/boards/{board}/views{suffix}"),
                    Some(&input)
                )
                .unwrap()
                .field,
                field
            );
        }
        assert_eq!(
            translate(
                "POST",
                &format!("/navigation/boards/{board}/views/{view}/select"),
                None
            )
            .unwrap()
            .field,
            "selectBoardView"
        );
        let mut missing = response;
        missing["data"]["board"]["searchRevision"] = Value::Null;
        assert!(decode::<TableStructure>(&structure, &missing).is_err());
    }
    #[test]
    fn form_definition_submission_and_rejection_keep_source_contract() {
        use crate::{
            BoardFormDefinition, BoardFormError, BoardFormResult, FormAnswerInput,
            FormSubmitAgainMode, SubmitBoardForm, ViewKind,
        };
        let board = Uuid::from_u128(81);
        let view = Uuid::from_u128(82);
        let submission = Uuid::from_u128(83);
        let mut answer = FormAnswerInput::new("$name".into());
        answer.text = Some("  Retained answer  ".into());
        let input = SubmitBoardForm::new(4, submission, vec![answer]);
        let call = translate(
            "POST",
            &format!("/navigation/boards/{board}/views/{view}/form-submissions"),
            Some(&serde_json::to_value(&input).unwrap()),
        )
        .unwrap();
        assert_eq!(call.field, "submitBoardForm");
        let sent: Value = serde_json::from_str(call.variables["input"].as_str().unwrap()).unwrap();
        assert_eq!(sent["answers"][0]["text"], "  Retained answer  ");
        let reply = json!({"data":{"submitBoardForm":{"submissionId":submission,"boardId":board,"viewId":view,"itemId":Uuid::from_u128(84),"formRevision":4,"successTitle":"Thank you!","successMessage":"Saved","submitAgain":"button"}}});
        let (result, _) = decode_board_form::<BoardFormResult>(&call, &reply).unwrap();
        assert_eq!(
            result
                .clone()
                .checked(board, view, &input)
                .unwrap()
                .submit_again,
            FormSubmitAgainMode::Button
        );
        assert!(result.checked(board, Uuid::from_u128(85), &input).is_err());
        let rejection = json!({"errors":[{"message":"Name is required.","extensions":{"http":422,"code":"VALIDATION"}}]});
        let error = decode_board_form::<BoardFormResult>(&call, &rejection).unwrap_err();
        assert_eq!(error.message(), "Name is required.");
        assert!(!error.uncertain());
        assert!(matches!(error, BoardFormError::Rejected { .. }));
        assert!(
            decode_board_form::<BoardFormResult>(&call, &json!({"data":{"submitBoardForm":null}}))
                .unwrap_err()
                .uncertain()
        );
        let mut form = BoardFormDefinition::default();
        form.title = "Intake".into();
        let save = translate("PUT", &format!("/navigation/boards/{board}/visual-views"), Some(&json!({"id":view,"name":"Form","expected_revision":4,"kind":"form","settings":{"form":form}}))).unwrap();
        assert!(save.document.contains("showWhen{columnId values}"));
        assert!(save.document.contains("issues"));
        let input: Value = serde_json::from_str(save.variables["input"].as_str().unwrap()).unwrap();
        assert_eq!(
            serde_json::from_value::<ViewKind>(input["kind"].clone()).unwrap(),
            ViewKind::Form
        );
        assert_eq!(input["settings"]["form"]["accept_responses"], true);
    }
    use super::{Call, decode, decode_board_form, decode_status_label_save, translate};
    use crate::{
        BoardSummary, ButtonOutcome, CreateBoard, CreatedMyWorkItem, EditError, MyWorkBucketKind,
        MyWorkData, MyWorkInput, QuickSearchKind, QuickSearchPage, StatusLabelRevisions,
        quick_search_path,
    };
    use serde_json::{Value, json};
    use uuid::Uuid;

    #[test]
    fn chart_operations_keep_definitions_metrics_map_names_and_preview_privacy() {
        let board = Uuid::from_u128(1);
        let view = Uuid::from_u128(2);
        let query = json!({"settings":{"chart_widgets":[{"id":"draft","name":"Draft metric","kind":"number","aggregation":"median","value_column_id":Uuid::from_u128(3)}]}});
        let read = translate(
            "POST",
            &format!("/navigation/boards/{board}/views/{view}/charts"),
            Some(&query),
        )
        .unwrap();
        assert_eq!(read.field, "chartReport");
        assert!(
            read.document
                .contains("savedView{id boardId position isMain name")
        );
        assert!(read.document.contains("chartWidgets{id name kind"));
        assert!(
            read.document
                .contains("mapPoints{id name address latitude longitude}")
        );
        assert_eq!(
            read.document.chars().filter(|c| *c == '{').count(),
            read.document.chars().filter(|c| *c == '}').count()
        );
        let reply = json!({"data":{"chartReport":{
            "boardId":board,"viewId":view,"viewRevision":2,"boardRevision":9,
            "savedView":{"id":view,"name":"Accepted","filter":"","shared":true,"owner":board,"kind":"charts","revision":2,"filters":{},"settings":{"chartWidgets":[{"id":"saved","name":"Original","kind":"bar","breakdownColumnId":"$group"}]}},
            "evaluatedAt":"2026-12-11T01:02:03Z","timeZone":"Australia/Brisbane","policy":"Complete matching board",
            "widgets":[{"id":"draft","name":"Draft metric","kind":"number","total":-10.125,"matchedItems":5,"plottedItems":4,"issues":[],
                "series":[{"id":"items","name":"Draft metric","color":"#579bfc","points":[{"key":"items","label":"Items","value":-10.125,"color":"#579bfc"}]}],
                "mapPoints":null},
                {"id":"map","name":"Map","kind":"map","total":1.0,"matchedItems":5,"plottedItems":1,"issues":[],"series":[],
                "mapPoints":[{"id":Uuid::from_u128(4),"name":"Exact item name","address":"Brisbane","latitude":"-27.47","longitude":"153.02"}]}]
        }}});
        let (report, _) = decode::<crate::ChartReport>(&read, &reply).unwrap();
        assert_eq!(report.saved_view.kind, crate::ViewKind::Charts);
        assert_eq!(
            report.saved_view.settings.as_ref().unwrap().chart_widgets[0].id,
            "saved"
        );
        assert_eq!(report.widgets[0].id, "draft");
        assert_eq!(report.widgets[0].total, -10.125);
        assert_eq!(
            report.widgets[1].map_points.as_ref().unwrap()[0].name,
            "Exact item name"
        );
        let mut missing = reply;
        missing["data"]["chartReport"]
            .as_object_mut()
            .unwrap()
            .remove("savedView");
        assert!(matches!(
            decode::<crate::ChartReport>(&read, &missing),
            Err(EditError::Transport)
        ));
        let draft = crate::SaveVisualView::new(
            view,
            "Chart".into(),
            2,
            crate::ViewKind::Charts,
            crate::ViewSettings::default(),
        );
        let save = translate(
            "PUT",
            &format!("/navigation/boards/{board}/visual-views"),
            Some(&serde_json::to_value(draft).unwrap()),
        )
        .unwrap();
        assert_eq!(save.field, "saveVisualView");
        let input: Value = serde_json::from_str(save.variables["input"].as_str().unwrap()).unwrap();
        assert_eq!(input["kind"], "charts");
    }

    #[test]
    fn visual_operations_keep_view_identity_dates_and_card_revision() {
        let board = Uuid::from_u128(1);
        let view = Uuid::from_u128(2);
        let status = Uuid::from_u128(3);
        let query = json!({"settings":{"status_column_id":status,"group_by_column_id":status}});
        let read = translate(
            "POST",
            &format!("/navigation/boards/{board}/views/{view}/visual"),
            Some(&query),
        )
        .unwrap();
        assert_eq!(read.field, "visualReport");
        assert_eq!(read.variables["viewId"], view.to_string());
        assert_eq!(
            serde_json::from_str::<Value>(read.variables["input"].as_str().unwrap()).unwrap(),
            query
        );
        assert!(read.document.contains("boardRevision"));
        assert!(read.document.contains(
            "savedView{id boardId position isMain name filter shared owner kind issues settings{"
        ));
        assert!(read.document.contains(
            "cards{id name revision groupId statusLabelId people startDate endDate color}"
        ));
        let reply = json!({"data":{"visualReport":{
            "boardId":board,"viewId":view,"viewRevision":4,"boardRevision":9,"matchedItems":1,
            "savedView":{"id":view,"name":"Canonical","filter":"","shared":true,"owner":board,"kind":"calendar","revision":4,"filters":{},"settings":{"dateColumnId":status,"search":"Saved search"}},
            "lanes":[{"id":"","name":"Blank","color":"#cccccc","total":1}],
            "cards":[{"id":Uuid::from_u128(5),"name":"Draft","revision":7,"groupId":"main","statusLabelId":null,"people":["The Owner"],"startDate":"2026-12-12","endDate":"2026-12-10","color":"#fdab3d"}],
            "issues":[],"peopleColumnId":null,"peopleColumnName":null,"today":"2026-12-11","timeZone":"Australia/Brisbane","weekStart":"sunday"
        }}});
        let (report, _) = decode::<crate::VisualReport>(&read, &reply).unwrap();
        assert_eq!(report.board_revision, 9);
        assert_eq!(report.saved_view.id, view);
        assert_eq!(report.saved_view.revision, report.view_revision);
        assert_eq!(report.saved_view.name, "Canonical");
        assert_eq!(
            report.saved_view.settings.as_ref().unwrap().search,
            "Saved search"
        );
        assert_ne!(
            serde_json::to_value(&report.saved_view.settings).unwrap(),
            query["settings"]
        );
        assert_eq!(report.cards[0].revision, 7);
        assert_eq!(report.cards[0].status_label_id, None);
        assert_eq!(report.cards[0].start_date.as_deref(), Some("2026-12-12"));
        assert_eq!(report.cards[0].end_date.as_deref(), Some("2026-12-10"));
        assert_eq!(report.cards[0].color, "#fdab3d");
        assert_eq!(report.today, "2026-12-11");
        assert_eq!(report.time_zone, "Australia/Brisbane");
        assert_eq!(report.week_start, crate::UserWeekStart::Sunday);
        assert_eq!(report.lanes[0].id, "");
        let mut missing = reply.clone();
        missing["data"]["visualReport"]
            .as_object_mut()
            .unwrap()
            .remove("savedView");
        assert!(matches!(
            decode::<crate::VisualReport>(&read, &missing),
            Err(EditError::Transport)
        ));
        let mut settings = crate::ViewSettings::default();
        settings.date_column_id = Some(status);
        settings.end_date_column_id = Some(Uuid::from_u128(4));
        let calendar = serde_json::to_value(crate::SaveVisualView::new(
            view,
            "Calendar".into(),
            4,
            crate::ViewKind::Calendar,
            settings,
        ))
        .unwrap();
        let saved = translate(
            "PUT",
            &format!("/navigation/boards/{board}/visual-views"),
            Some(&calendar),
        )
        .unwrap();
        assert_eq!(saved.field, "saveVisualView");
        assert!(saved.document.contains("dateColumnId endDateColumnId"));
        let saved_input: Value =
            serde_json::from_str(saved.variables["input"].as_str().unwrap()).unwrap();
        assert_eq!(saved_input["kind"], "calendar");
        assert_eq!(
            saved_input["settings"]["date_column_id"],
            status.to_string()
        );
        assert_eq!(
            saved_input["settings"]["end_date_column_id"],
            Uuid::from_u128(4).to_string()
        );
        for (kind, wire) in [
            (crate::ViewKind::Timeline, "timeline"),
            (crate::ViewKind::Gantt, "gantt"),
        ] {
            let mut input = calendar.clone();
            input["kind"] = json!(wire);
            let write = translate(
                "PUT",
                &format!("/navigation/boards/{board}/visual-views"),
                Some(&input),
            )
            .unwrap();
            assert_eq!(write.field, "saveVisualView");
            let serialized: Value =
                serde_json::from_str(write.variables["input"].as_str().unwrap()).unwrap();
            assert_eq!(serialized["kind"], wire);
            let mut interval = reply.clone();
            interval["data"]["visualReport"]["savedView"]["kind"] = json!(wire);
            let (report, _) = decode::<crate::VisualReport>(&read, &interval).unwrap();
            assert_eq!(report.saved_view.kind, kind);
            assert_eq!(report.cards[0].start_date.as_deref(), Some("2026-12-12"));
            assert_eq!(report.cards[0].end_date.as_deref(), Some("2026-12-10"));
        }
        let input = json!({"id":Uuid::from_u128(5),"expected_view_revision":4,"name":"Draft","status_label_id":null});
        let create = translate(
            "POST",
            &format!("/navigation/boards/{board}/views/{view}/kanban/items"),
            Some(&input),
        )
        .unwrap();
        assert_eq!(create.field, "createKanbanItem");
        assert!(create.document.starts_with("mutation"));
        assert_eq!(
            serde_json::from_str::<Value>(create.variables["input"].as_str().unwrap()).unwrap(),
            input
        );
    }

    #[test]
    fn label_save_decodes_legacy_and_checked_revision_receipts() {
        let call = translate(
            "PUT",
            &format!(
                "/navigation/status/{}/{}/labels/done",
                Uuid::from_u128(1),
                Uuid::from_u128(2)
            ),
            Some(&json!({"label":"Reviewed"})),
        )
        .unwrap();
        let choice = json!({"key":"done","label":"Reviewed","color":"#123456"});
        let mut response = json!({"data":{"saveStatusLabel":choice}});
        let (saved, _) = decode_status_label_save(&call, &response).unwrap();
        assert_eq!(saved.revisions, None);
        assert_eq!(serde_json::to_value(saved).unwrap(), choice);

        let revisions = StatusLabelRevisions {
            previous_board_revision: 12,
            board_revision: 13,
            previous_column_revision: 7,
            column_revision: 8,
        };
        response["extensions"] = json!({"boardcraft":{"statusLabelRevisions":revisions}});
        let (saved, _) = decode_status_label_save(&call, &response).unwrap();
        assert_eq!(saved.revisions, Some(revisions));

        for malformed in [
            Value::Null,
            json!({"board_revision": 13}),
            json!(StatusLabelRevisions {
                previous_board_revision: 0,
                board_revision: 1,
                ..revisions
            }),
            json!(StatusLabelRevisions {
                column_revision: 7,
                ..revisions
            }),
            json!(StatusLabelRevisions {
                board_revision: 14,
                column_revision: 9,
                ..revisions
            }),
        ] {
            response["extensions"]["boardcraft"]["statusLabelRevisions"] = malformed;
            assert_eq!(
                decode_status_label_save(&call, &response),
                Err(EditError::Transport)
            );
        }
    }

    #[test]
    fn quick_search_preserves_text_offset_and_row_kind_in_graphql() {
        let query = "Plan & design + café?";
        let call = translate("GET", &quick_search_path(query, 20), None).unwrap();
        assert_eq!(call.field, "quickSearch");
        assert_eq!(call.variables, json!({"query": query, "offset": 20}));
        let board = Uuid::from_u128(7);
        let item = Uuid::from_u128(8);
        let reply = json!({"data": {"quickSearch": {
            "rows": [{
                "kind": "item", "id": item, "boardId": board,
                "title": query, "subtitle": "Upcoming"
            }],
            "recents": [], "total": 21, "hasMore": false
        }}});
        let (page, _) = decode::<QuickSearchPage>(&call, &reply).unwrap();
        assert_eq!(page.rows[0].kind, QuickSearchKind::Item);
        assert_eq!(page.rows[0].board_id, Some(board));
        assert_eq!(page.total, 21);
        assert!(!page.has_more);
    }

    #[test]
    fn title_write_keeps_input_revision_and_requests_accepted_profile_revision() {
        let input = json!({"expected_revision": 9, "title": "Design lead"});
        let call = translate("PUT", "/navigation/profile/title", Some(&input)).unwrap();
        assert_eq!(call.field, "saveProfileTitle");
        assert_eq!(call.variables, json!({"input": input.to_string()}));
        assert!(call.document.contains("{id revision name"));
    }

    #[test]
    fn my_work_decodes_bucket_pages_and_preserves_the_selected_bucket() {
        let input = serde_json::to_value(MyWorkInput {
            bucket: Some(MyWorkBucketKind::NextWeek),
            offset: 30,
            ..MyWorkInput::default()
        })
        .unwrap();
        let call = translate("GET", "/navigation/my-work", Some(&input)).unwrap();
        assert_eq!(call.field, "myWork");
        assert_eq!(
            call.variables,
            json!({"input": {"bucket": "NEXT_WEEK", "offset": 30, "pageSize": 30}})
        );
        let response = json!({"data": {"myWork": {
            "preferences": {"revision": 2, "boardIds": [], "personIds": [], "hideDone": false},
            "boards": [], "people": [], "canCreate": true,
            "buckets": [{"kind": "NEXT_WEEK", "totalCount": 60, "nextOffset": null, "items": []}],
        }}});
        let (page, _) = decode::<MyWorkData>(&call, &response).unwrap();
        assert_eq!(page.buckets[0].kind, MyWorkBucketKind::NextWeek);
        assert_eq!(page.buckets[0].total_count, 60);
    }

    #[test]
    fn create_board_keeps_the_workspace_and_retry_identity() {
        let input = CreateBoard {
            id: Uuid::from_u128(6),
            workspace_id: Uuid::from_u128(7),
            name: "Release".into(),
        };
        let body = serde_json::to_value(&input).unwrap();
        let path = format!("/navigation/workspaces/{}/boards", input.workspace_id);
        let call = translate("POST", &path, Some(&body)).unwrap();
        assert_eq!(
            call.document,
            "mutation($input: CreateBoardInput!){createBoard(input:$input){id workspaceId name}}"
        );
        let receipt =
            json!({"id": input.id, "workspaceId": input.workspace_id, "name": input.name});
        assert_eq!(call.variables, json!({"input": receipt}));
        assert_eq!(
            translate("POST", &path, Some(&body)).unwrap().variables,
            call.variables
        );
        let response = json!({"data": {"createBoard": receipt}});
        let (board, _) = decode::<BoardSummary>(&call, &response).unwrap();
        assert_eq!(board.id, input.id);
        assert_eq!(board.workspace_id, input.workspace_id);
        assert_eq!(board.name, input.name);
    }

    #[test]
    fn my_work_create_keeps_the_typed_input_and_receipt_name() {
        let id = Uuid::from_u128(6);
        let board = Uuid::from_u128(7);
        let input = json!({"id": id, "board_id": board, "group_id": "group", "name": "Release"});
        let call = translate("POST", "/navigation/my-work/items", Some(&input)).unwrap();
        assert_eq!(call.field, "createMyWorkItem");
        let receipt = json!({"id": id, "boardId": board, "groupId": "group", "name": "Release"});
        assert_eq!(call.variables, json!({ "input": receipt }));
        let mut receipt = receipt;
        receipt["revision"] = json!(1);
        let response = json!({"data": {"createMyWorkItem": receipt}});
        let (item, _) = decode::<CreatedMyWorkItem>(&call, &response).unwrap();
        assert_eq!(item.name, "Release");
        assert_eq!(item.revision, 1);
    }

    fn press_call(click_id: Uuid) -> Call {
        let board = Uuid::from_u128(1);
        let column = Uuid::from_u128(2);
        let item = Uuid::from_u128(3);
        translate(
            "POST",
            &format!("/navigation/columns/{board}/{column}/{item}/run"),
            Some(&json!({ "click_id": click_id })),
        )
        .expect("button operation translates")
    }

    #[test]
    fn button_press_sends_click_id_and_decodes_scalar_outcomes() {
        let click_id = Uuid::from_u128(4);
        let call = press_call(click_id);

        assert_eq!(call.field, "pressColumnButton");
        assert_eq!(
            call.document,
            "mutation($boardId: UUID!,$columnId: UUID!,$itemId: UUID!,$clickId: UUID!){pressColumnButton(boardId:$boardId,columnId:$columnId,itemId:$itemId,clickId:$clickId)}"
        );
        assert_eq!(
            call.variables,
            json!({
                "boardId": Uuid::from_u128(1),
                "columnId": Uuid::from_u128(2),
                "itemId": Uuid::from_u128(3),
                "clickId": click_id,
            })
        );

        for (wire, expected) in [
            ("succeeded", ButtonOutcome::Succeeded),
            ("condition_not_met", ButtonOutcome::ConditionNotMet),
        ] {
            let (outcome, _) =
                decode::<ButtonOutcome>(&call, &json!({ "data": { "pressColumnButton": wire } }))
                    .expect("scalar button outcome decodes");
            assert_eq!(outcome, expected);
        }
    }

    #[test]
    fn button_press_decodes_typed_automation_required_errors() {
        let call = press_call(Uuid::from_u128(4));
        let response = json!({
            "errors": [{
                "message": "A Button column needs an enabled automation.",
                "extensions": {
                    "code": "button_automation_required",
                    "http": 422
                }
            }]
        });

        assert_eq!(
            decode::<ButtonOutcome>(&call, &response),
            Err(EditError::ButtonAutomationRequired)
        );
        assert_eq!(
            EditError::from_validation_body(r#"{"code":"button_automation_required"}"#),
            EditError::ButtonAutomationRequired
        );
    }

    #[test]
    fn saved_item_update_count_decodes_and_main_table_documents_request_it() {
        use crate::{SavedItem, TableViewQuery};
        let board = Uuid::from_u128(801);
        let item = Uuid::from_u128(802);
        let call = translate(
            "GET",
            &format!("/navigation/events/items/{board}/{item}"),
            None,
        )
        .unwrap();
        assert_eq!(call.field, "mainTableItem");
        assert!(call.document.contains("updateCount"));
        let response = json!({"data":{"mainTableItem":{
            "id":item,"title":"Row","revision":2,"parentItemId":null,
            "groupId":"main","updateCount":7
        }}});
        let (decoded, _) = decode::<SavedItem>(&call, &response).unwrap();
        assert_eq!(decoded.update_count, 7);
        let legacy = json!({"data":{"mainTableItem":{
            "id":item,"title":"Row","revision":2,"parentItemId":null,"groupId":"main"
        }}});
        let (decoded, _) = decode::<SavedItem>(&call, &legacy).unwrap();
        assert_eq!(decoded.update_count, 0);

        let body = serde_json::to_value(TableViewQuery::default()).unwrap();
        for (method, path, body) in [
            (
                "POST",
                format!("/navigation/boards/{board}/main-table/window/0/10"),
                Some(body.clone()),
            ),
            (
                "GET",
                format!("/navigation/boards/{board}/main-table/window/0/10"),
                None,
            ),
            (
                "POST",
                format!("/navigation/boards/{board}/main-table/group-selection?group=main"),
                Some(body.clone()),
            ),
            (
                "GET",
                format!("/navigation/boards/{board}/main-table/group-selection?group=main"),
                None,
            ),
            (
                "POST",
                format!(
                    "/navigation/boards/{board}/main-table/range-selection?anchor={item}&target={item}"
                ),
                Some(body.clone()),
            ),
            (
                "GET",
                format!(
                    "/navigation/boards/{board}/main-table/range-selection?anchor={item}&target={item}"
                ),
                None,
            ),
            ("GET", format!("/navigation/boards/{board}"), None),
        ] {
            let call = translate(method, &path, body.as_ref()).unwrap();
            assert!(
                call.document.contains("updateCount")
                    && (call
                        .document
                        .contains("items{id title revision parentItemId")
                        || call.document.contains("items{id boardId name")),
                "{method} {path}: {}",
                call.document
            );
        }
    }

    #[test]
    fn conversation_reply_pages_translate_and_decode_post_counts() {
        use crate::ConversationReplies;
        let board = Uuid::from_u128(901);
        let item = Uuid::from_u128(902);
        let root = Uuid::from_u128(903);
        let reply = Uuid::from_u128(904);
        let call = translate(
            "GET",
            &format!("/navigation/conversations/{board}/{item}/replies?root_id={root}&offset=100"),
            None,
        )
        .unwrap();
        assert_eq!(call.field, "conversationReplies");
        assert_eq!(call.variables["rootId"], json!(root.to_string()));
        assert_eq!(call.variables["offset"], json!(100));
        assert!(call.document.contains("replyCount"));
        let reply_json = json!({
            "id":reply,"parentId":root,"authorId":Uuid::from_u128(905),"authorName":"Author",
            "body":"Reply","html":"<p>Reply</p>","bodyFormat":"markdown","mentionIds":[],
            "files":[],"createdAt":"2026-12-13T00:00:00Z","edited":false,"pinned":false,
            "replyCount":0,"canEdit":false,"historical":false,"reactions":[]
        });
        let response = json!({"data":{"conversationReplies":{
            "boardId":board,"itemId":item,"itemRevision":7,"rootId":root,
            "replyCount":101,"offset":100,"hasMore":false,"posts":[reply_json]
        }}});
        let (page, _) = decode::<ConversationReplies>(&call, &response).unwrap();
        assert_eq!(page.reply_count, 101);
        assert_eq!(page.posts[0].reply_count, 0);
        assert!(page.clone().checked(board, item, root, 100).is_ok());
        let mut stale = page;
        stale.item_revision = 0;
        assert_eq!(
            stale.checked(board, item, root, 100),
            Err(EditError::Transport)
        );
        for path in [
            format!("/navigation/conversations/{board}/{item}?offset=0"),
            format!("/navigation/conversations/{board}/{item}/linked?post_id={reply}"),
        ] {
            let call = translate("GET", &path, None).unwrap();
            assert!(call.document.contains("replyCount"), "{path}");
        }
    }

    #[test]
    fn scheduled_management_translates_and_decodes_posts() {
        use crate::{SchedulePostInput, ScheduledPost, ScheduledPostPage, ScheduledPostState};
        let board = Uuid::from_u128(921);
        let item = Uuid::from_u128(922);
        let id = Uuid::from_u128(923);
        let read = translate(
            "GET",
            &format!("/navigation/conversations/{board}/{item}/scheduled?offset=50"),
            None,
        )
        .unwrap();
        assert_eq!(read.field, "scheduledPosts");
        assert_eq!(read.variables["itemId"], json!(item.to_string()));
        assert_eq!(read.variables["offset"], json!(50));
        assert!(read.document.contains("bodySource"));
        let post_json = json!({
            "id":id,"itemId":item,"parentId":null,"authorId":Uuid::from_u128(924),
            "html":"<p>Hi</p>","bodySource":"<p>Hi</p>","bodyFormat":"html",
            "scheduledAt":"2026-12-17T00:00:00.000000Z","state":"pending","revision":1,
            "createdAt":"2026-12-16T00:00:00.000000Z","publishedAt":null,
            "nextAttemptAt":"2026-12-17T00:00:00.000000Z","attempts":0,
            "automaticAttempts":0,"error":null
        });
        let response = json!({"data":{"scheduledPosts":{"posts":[post_json],"hasMore":false}}});
        let (page, _) = decode::<ScheduledPostPage>(&read, &response).unwrap();
        assert_eq!(page.posts[0].id, id);
        assert_eq!(page.posts[0].state, ScheduledPostState::Pending);
        assert!(page.checked(item).is_ok());

        let input = SchedulePostInput {
            id,
            parent_id: None,
            expected_revision: 1,
            html: "<p>Hi</p>".into(),
            format: "html".into(),
            scheduled_at: "2026-12-17T00:00:00Z".into(),
            attachments: vec![crate::PostAttachment {
                id: Uuid::from_u128(925),
                name: "photo.png".into(),
                content: vec![1, 2, 3],
            }],
        };
        let body = serde_json::to_value(&input).unwrap();
        let call = translate(
            "POST",
            &format!("/navigation/conversations/{board}/{item}/scheduled"),
            Some(&body),
        )
        .unwrap();
        assert_eq!(call.field, "schedulePost");
        assert_eq!(call.variables["input"]["itemId"], json!(item.to_string()));
        assert_eq!(call.variables["input"]["expectedRevision"], json!(1));
        assert_eq!(
            call.variables["input"]["scheduledAt"],
            json!(input.scheduled_at)
        );
        assert_eq!(
            call.variables["input"]["attachments"][0]["name"],
            "photo.png"
        );
        assert_eq!(
            call.variables["input"]["attachments"][0]["content"],
            json!([1, 2, 3])
        );
        let response = json!({"data":{"schedulePost":post_json.clone()}});
        let (post, _) = decode::<ScheduledPost>(&call, &response).unwrap();
        assert_eq!(post.id, id);
        assert_eq!(post.state, ScheduledPostState::Pending);

        for (suffix, field, body) in [
            (
                "cancel",
                "cancelScheduledPost",
                json!({"id": id, "revision": 2}),
            ),
            (
                "retry",
                "retryScheduledPost",
                json!({"id": id, "revision": 2, "scheduled_at": "2026-12-17T00:00:00Z"}),
            ),
            (
                "publish",
                "publishScheduledPost",
                json!({"id": id, "revision": 2}),
            ),
            (
                "edit",
                "editScheduledPost",
                json!({"id": id, "expected_revision": 2, "html": "<p>New</p>", "format": "html"}),
            ),
        ] {
            let call = translate(
                "POST",
                &format!("/navigation/conversations/{board}/{item}/scheduled/{suffix}"),
                Some(&body),
            )
            .unwrap();
            assert_eq!(call.field, field);
            let mut data = serde_json::Map::new();
            data.insert(field.to_string(), post_json.clone());
            let response = json!({"data": Value::Object(data)});
            let (post, _) = decode::<ScheduledPost>(&call, &response).unwrap();
            assert_eq!(post.id, id);
        }
    }
}

/// Every GraphQL field the client selects must name its selection set;
/// otherwise the host rejects the document and the surface reads as a
/// connection failure.
#[test]
fn integrations_read_and_save_carry_their_selection_sets() {
    let board = Uuid::from_u128(7);
    let read = translate(
        "GET",
        &format!("/navigation/boards/{board}/integrations"),
        None,
    )
    .unwrap();
    assert_eq!(
        read.document,
        "query($boardId: UUID!){boardIntegrations(boardId:$boardId){id boardId revision name \
             kind groupId phoneColumnId reportedByColumnId messageColumnId enabled hasToken \
             actorId createdBy}}"
    );
    assert_eq!(read.variables, json!({ "boardId": board.to_string() }));

    let draft = json!({
        "id": Uuid::from_u128(8),
        "revision": 2,
        "name": "Aircall · Log a call",
        "kind": "call",
        "group_id": "main",
        "enabled": false,
    });
    let save = translate(
        "PUT",
        &format!("/navigation/boards/{board}/integrations"),
        Some(&draft),
    )
    .unwrap();
    assert_eq!(save.variables["boardId"], json!(board.to_string()));
    assert_eq!(save.variables["input"], json!(draft.to_string()));
    assert_eq!(
        save.document,
        "mutation($boardId: UUID!,$input: String!){saveBoardIntegration(boardId:$boardId,input:$input){id boardId revision name kind groupId phoneColumnId reportedByColumnId messageColumnId enabled hasToken actorId createdBy}}"
    );
    assert!(save.document.contains("{id boardId revision name"));
}

/// An accepted integration decodes as the typed DTO. The snapshot `name` to
/// `title` alias must not be injected into a typed row, because the DTO
/// refuses unknown fields and the surface would read as a connection error.
#[test]
fn integration_rows_decode_as_typed_records() {
    use crate::BoardIntegration;
    let board = Uuid::from_u128(7);
    let call = translate(
        "GET",
        &format!("/navigation/boards/{board}/integrations"),
        None,
    )
    .unwrap();
    let row = json!({
        "actorId": Uuid::from_u128(601),
        "boardId": board,
        "createdBy": Uuid::from_u128(601),
        "enabled": false,
        "groupId": "main",
        "hasToken": false,
        "id": Uuid::from_u128(8),
        "kind": "call",
        "messageColumnId": Value::Null,
        "name": "Aircall · Log a call",
        "phoneColumnId": Value::Null,
        "reportedByColumnId": Value::Null,
        "revision": 1
    });
    let response = json!({ "data": { "boardIntegrations": [row] } });
    let (rows, _): (Vec<BoardIntegration>, _) = decode(&call, &response).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].revision, 1);
    assert_eq!(rows[0].name, "Aircall · Log a call");
    assert!(!rows[0].enabled && !rows[0].has_token);
}
