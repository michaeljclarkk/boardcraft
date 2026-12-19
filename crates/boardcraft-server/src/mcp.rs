//! Stateless Streamable HTTP. Tool calls run through the same Juniper schema and
//! transactions as the application. No tool accepts an actor or a session.
use crate::{
    ApiError, ApiResult, BoardId, Mode,
    access::Actor,
    api_keys, graphql, realtime,
    wire::{BufferedRequest, WireRequest},
};
use postgres::{Client, Config};
use serde_json::{Value, json};
use tiny_http::Method;
mod reads;
mod schema;
mod writes;

struct Tool {
    name: &'static str,
    description: &'static str,
    args: &'static str,
    document: &'static str,
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "get_graphql_schema",
        description: "Discover the GraphQL query and mutation fields and types. Filter by search or operationType (read or write).",
        args: "search? operationType?",
        document: "{__schema{queryType{fields{...Field}} mutationType{fields{...Field}} types{name kind}}} fragment Field on __Field {name description args{name description defaultValue type{...Ref}} type{...Ref}} fragment Ref on __Type {name kind ofType{name kind ofType{name kind ofType{name kind ofType{name kind}}}}}",
    },
    Tool {
        name: "get_type_details",
        description: "Inspect an exact GraphQL type, its fields, arguments and enum values.",
        args: "typeName",
        document: "query($typeName:String!){__type(name:$typeName){name kind description fields{name description args{name defaultValue type{...Ref}} type{...Ref}} inputFields{name defaultValue type{...Ref}} enumValues{name description} possibleTypes{name}}} fragment Ref on __Type {name kind ofType{name kind ofType{name kind ofType{name kind}}}}",
    },
    Tool {
        name: "all_api_read",
        description: "Execute a GraphQL query. Supply variables as a JSON object encoded once as a string.",
        args: "query variables? operationName?",
        document: "",
    },
    Tool {
        name: "all_api_write",
        description: "Execute a GraphQL mutation. Re-read accepted changes before retrying. Supply variables as a JSON object encoded once as a string.",
        args: "query variables? operationName?",
        document: "",
    },
    Tool {
        name: "get_user_context",
        description: "Current account, visible workspaces and boards.",
        args: "",
        document: "{navigation{me{id name role canAssign} workspaces{id name revision state isClosed} boards{id workspaceId name revision state}}}",
    },
    Tool {
        name: "get_board_info",
        description: "Read groups, columns and saved views before editing.",
        args: "boardId viewId?",
        document: "query($boardId:UUID!,$viewId:UUID){board(boardId:$boardId,viewId:$viewId,includeItems:false){board{id name revision workspaceId state} groups{id name position color revision state itemCount} issues} columns(boardId:$boardId,includeCells:false){columns{id title kind legacyField revision labels{id name color position archived}}} viewCatalog(boardId:$boardId){selectedViewId selectionRevision views{id name kind revision}}}",
    },
    Tool {
        name: "get_board_items_page",
        description: "Read up to 100 items from a board. Start offset at zero.",
        args: "boardId viewId? offset? search? mine? includeInactiveItems?",
        document: "query($boardId:UUID!,$viewId:UUID,$offset:Int!=0,$search:String,$mine:Boolean!=false,$includeInactiveItems:Boolean!=false){board(boardId:$boardId,viewId:$viewId,includeItems:false){board{id name revision}} mainTableWindow(boardId:$boardId,viewId:$viewId,offset:$offset,limit:100,search:$search,parentsOnly:true,mine:$mine,includeInactiveItems:$includeInactiveItems){offset boardRevision totalMatches viewIssues items{id title groupId revision parentItemId updateCount} columns{columns{id legacyField} cells{...Cell}}}}",
    },
    Tool {
        name: "get_item",
        description: "Read an item with posts and files.",
        args: "boardId itemId postOffset? fileOffset?",
        document: "query($boardId:UUID!,$itemId:UUID!,$postOffset:Int!=0,$fileOffset:Int!=0){mainTableItem(boardId:$boardId,itemId:$itemId){id title revision groupId parentItemId updateCount} connectionPreview(boardId:$boardId,itemId:$itemId){canEdit canApprove columns{columns{id legacyField} cells{...Cell}}} itemConversation(boardId:$boardId,itemId:$itemId,offset:$postOffset){posts{id parentId authorId body html bodyFormat mentionIds createdAt pinned edited replyCount} hasMore} itemFiles(boardId:$boardId,itemId:$itemId,offset:$fileOffset){files{id name contentType size} hasMore}}",
    },
    Tool {
        name: "search",
        description: "Search visible resources using a typed global search input.",
        args: "input",
        document: "query($input:String!){globalSearch:globalSearchJson(input:$input)}",
    },
    Tool {
        name: "save_item",
        description: "Create an item or rename an existing item using its current revision. Supply the item input with a stable id, groupId, approved and assigned.",
        args: "boardId itemId? input",
        document: "mutation($boardId:UUID!,$itemId:UUID,$input:String!){saveItem(boardId:$boardId,itemId:$itemId,input:$input){id title revision}}",
    },
    Tool {
        name: "save_cell",
        description: "Update a typed cell using the column ID and current item revision.",
        args: "boardId itemId columnId input",
        document: "mutation($boardId:UUID!,$itemId:UUID!,$columnId:UUID!,$input:String!){saveCell(boardId:$boardId,itemId:$itemId,columnId:$columnId,input:$input){...Cell}}",
    },
    Tool {
        name: "save_post",
        description: "Create or edit an update using the post ID, body, format and item revision.",
        args: "boardId itemId input",
        document: "mutation($boardId:UUID!,$itemId:UUID!,$input:String!){saveItemPost(boardId:$boardId,itemId:$itemId,input:$input){itemRevision posts{id parentId authorId html body edited}}}",
    },
    Tool {
        name: "change_items",
        description: "Move, duplicate or change state using a stable operation ID and the current board and item revisions.",
        args: "boardId action input",
        document: "mutation($boardId:UUID!,$action:String!,$input:String!){changeItems(boardId:$boardId,action:$action,input:$input){boardId operationId affectedIds destinationBoardId}}",
    },
];

impl Tool {
    fn describe(&self) -> Value {
        let mut props = json!({});
        let mut required = Vec::new();
        for arg in self.args.split_whitespace() {
            let name = arg.trim_end_matches('?');
            if !arg.ends_with('?') {
                required.push(name)
            }
            props[name] = if name.ends_with("Offset") || name == "offset" {
                json!({"type":"integer","minimum":0})
            } else if name.ends_with("Id") {
                json!({"type":"string","format":"uuid"})
            } else {
                json!({"type":"string"})
            };
        }
        let input=schema::arguments(self.name).unwrap_or_else(||json!({"type":"object","properties":props,"required":required,"additionalProperties":false}));
        let discovery = matches!(self.name, "get_graphql_schema" | "get_type_details");
        json!({"name":self.name,"description":self.description,"inputSchema":input,"annotations":{"readOnlyHint":discovery,"idempotentHint":discovery,"destructiveHint":!discovery,"openWorldHint":!discovery}})
    }
    fn request(&self, args: &Value) -> Option<Value> {
        if schema::arguments(self.name).is_none() {
            let schema = self.describe();
            let input = &schema["inputSchema"];
            if input["required"]
                .as_array()?
                .iter()
                .any(|k| args.get(k.as_str().unwrap()).is_none())
                || args.as_object()?.iter().any(|(k, v)| {
                    match input["properties"][k]["type"].as_str() {
                        Some("integer") => v.as_u64().is_none(),
                        Some("string") => !v.is_string(),
                        _ => true,
                    }
                })
            {
                return None;
            }
        }
        if !self.document.is_empty() {
            let mut query = self.document.to_owned();
            if query.contains("...Cell") {
                query.push_str(r#"
                fragment Cell on TypedCell {
                    columnId itemId revision value { kind value {
                        __typename
                        ... on TextCellValue { text }
                        ... on FilesCellValue { count }
                        ... on ProgressTrackingCellValue { basisPoints }
                        ... on FormulaCellValue { numberText error applicable }
                        ... on MirrorCellValue { kind values { itemId boardId itemName columnId text color done } numberResult doneOnly issue }
                        ... on TimeTrackingCellValue { completedSeconds runningSince runningId }
                        ... on CheckboxCellValue { checked }
                        ... on DateCellValue { date time }
                        ... on LinkCellValue { url label }
                        ... on EmailCellValue { address label }
                        ... on PhoneCellValue { number country }
                        ... on CountryCellValue { code name }
                        ... on LocationCellValue { address latitude longitude }
                        ... on TimelineCellValue { start end }
                        ... on DocCellValue { title html }
                        ... on VoteCellValue { voters checked }
                        ... on PeopleCellValue { people }
                        ... on DropdownCellValue { labelIds }
                        ... on TagsCellValue { tags }
                        ... on ConnectionCell { itemRevision columnRevision links { itemId boardId itemName available } totalCount hasMore originalText }
                    } }
                }"#);
            }
            return Some(json!({"query":query,"variables":args}));
        }
        let query = args["query"].as_str()?;
        let name = args["operationName"].as_str();
        if query.len() > 65536
            || !graphql::matches_operation(query, name, self.name == "all_api_write")
        {
            return None;
        }
        let variables: Value =
            serde_json::from_str(args["variables"].as_str().unwrap_or("{}")).ok()?;
        variables
            .is_object()
            .then(|| json!({"query":query,"variables":variables,"operationName":name}))
    }
}

pub(super) fn route(
    config: &Config,
    db: &mut Client,
    req: &mut dyn WireRequest,
    board: BoardId,
    mode: Mode,
    actor: Result<Actor, u16>,
    hub: &realtime::Hub,
) -> ApiResult<ApiError> {
    let actor = actor?;
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    api_keys::admit(&mut tx, &actor)?;
    tx.commit().map_err(|_| 503u16)?;
    if req.method() != &Method::Post {
        return Err(405u16.into());
    }
    let call: Value = crate::read_json_limit(req, 256 * 1024)?;
    let id = &call["id"];
    let reply = |v: Value| Ok((v.to_string().into_bytes(), None));
    let error = |code: i32, message: &str| {
        reply(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}))
    };
    if call["jsonrpc"] != "2.0" || !call["method"].is_string() {
        return error(-32600, "Invalid request");
    }
    let params = &call["params"];
    let result = match call["method"].as_str().unwrap_or_default() {
        m if m.starts_with("notifications/") && call.get("id").is_none() => {
            return Ok((vec![], None));
        }
        "initialize" => {
            let version = match params["protocolVersion"].as_str() {
                Some(v @ ("2025-03-26" | "2025-06-18" | "2025-11-25")) => v,
                _ => "2025-11-25",
            };
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"Boardcraft","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":TOOLS.iter().map(Tool::describe).collect::<Vec<_>>()}),
        "tools/call" => {
            let Some(tool) = TOOLS.iter().find(|t| params["name"] == t.name) else {
                return error(-32602, "Unknown tool");
            };
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let name = tool.name;
            let mutation = matches!(
                name,
                "all_api_write" | "save_item" | "save_cell" | "save_post" | "change_items"
            );
            let mut started = false;
            let rejected = |message: &str, began: bool, completed: bool| {
                let code = message
                    .split_once(':')
                    .map(|p| p.0)
                    .filter(|code| code.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
                    .unwrap_or("INVALID_ARGUMENTS");
                json!({"data":null,"errors":[{"message":message,"extensions":{"code":code}}],"extensions":{"boardcraftMcp":{"executionStarted":began,"executionCompleted":completed,"mutationMayHaveCommitted":mutation&&began,"retryMutationAutomatically":false},"executionStarted":began,"mutationMayHaveCommitted":mutation&&began,"retryMutationAutomatically":false}})
            };
            let execute = |body: &Value| -> Result<Value, String> {
                if body.get("data").is_some() {
                    return Ok(body.clone());
                }
                let mut request = BufferedRequest::post("/graphql")
                    .json(body)
                    .map_err(|_| "Invalid request.")?;
                let (bytes, _) =
                    graphql::route(config, &mut request, board, mode, Ok(actor.clone()), hub)
                        .map_err(|e| match e.wire().0 {
                            401 | 403 => "ACCESS: This operation is not available.",
                            _ => "Could not complete GraphQL request.",
                        })?;
                serde_json::from_slice(&bytes).map_err(|_| "Invalid GraphQL result.".into())
            };
            let call_tool = || -> Result<Value, String> {
                if args.to_string().len() > 128 * 1024 {
                    return Err("ARGUMENT_LIMIT: Tool arguments must fit within 128 KiB.".into());
                }
                let mut vars = args.clone();
                if let Some(schema) = schema::arguments(name) {
                    let supplied = args.as_object().ok_or("Expected an arguments object.")?;
                    if supplied
                        .keys()
                        .any(|k| schema["properties"].get(k).is_none())
                        || schema["required"].as_array().is_some_and(|keys| {
                            keys.iter().any(|k| args[k.as_str().unwrap()].is_null())
                        })
                    {
                        return Err("Check the required arguments in the tool schema.".into());
                    }
                }
                if name == "get_type_details"
                    && let Some(detail) =
                        schema::details(args["typeName"].as_str().unwrap_or_default())
                {
                    return Ok(json!({"data":detail}));
                }
                if name == "get_item" {
                    vars["itemId"] = vars["id"].take();
                    vars["boardId"] = json!(reads::item_board(
                        db,
                        &actor,
                        &vars["itemId"],
                        &vars["boardId"]
                    )?);
                }
                if name == "search" {
                    vars["input"] = json!(reads::search_input(&args["input"])?);
                }
                if name == "get_graphql_schema"
                    && args.get("operationType").is_some()
                    && !matches!(args["operationType"].as_str(), Some("read" | "write"))
                {
                    return Err("Choose read or write.".into());
                }
                let body = if mutation && name != "all_api_write" {
                    started = true;
                    writes::request(db, name, &args, &actor, hub)?
                } else {
                    tool.request(&vars)
                        .ok_or("Check the tool arguments and selected operation type.")?
                };
                started = true;
                let mut result = execute(&body)?;
                if result["errors"].is_array() {
                    return Ok(result);
                }
                let data = result["data"].take();
                let data = match name {
                    "get_graphql_schema" => schema::overview(data["__schema"].clone(), &args),
                    "get_type_details" if data["__type"].is_null() => {
                        return Err("UNKNOWN_TYPE: Choose an exact GraphQL type.".into());
                    }
                    "get_type_details" => schema::describe_type(data["__type"].clone()),
                    "all_api_read" | "all_api_write" => data,
                    "save_post" => {
                        let page = &data["saveItemPost"];
                        let existing = page["posts"].as_array().and_then(|posts| {
                            posts.iter().find(|p| p["id"] == args["input"]["id"])
                        });
                        let post = if let Some(found) = existing {
                            found.clone()
                        } else {
                            let linked = execute(&json!({
                                "query":"query($b:UUID!,$i:UUID!,$p:UUID!){linkedUpdate(boardId:$b,itemId:$i,postId:$p){posts{id parentId authorId body html bodyFormat mentionIds createdAt edited pinned replyCount}}}",
                                "variables":{"b":page["boardId"],"i":page["itemId"],"p":args["input"]["id"]}
                            }))?;
                            linked["data"]["linkedUpdate"]["posts"]
                                .as_array()
                                .and_then(|posts| {
                                    posts.iter().find(|p| p["id"] == args["input"]["id"])
                                })
                                .cloned()
                                .ok_or("Read the accepted post again.")?
                        };
                        json!({"savePost":reads::post(post,&page["itemId"])})
                    }
                    "change_items" => {
                        let receipt = &data["changeItems"];
                        let dest = receipt
                            .get("destinationBoardId")
                            .filter(|d| !d.is_null())
                            .unwrap_or(&receipt["boardId"]);
                        json!({"changeItems":{"boardId":receipt["boardId"],"itemIds":receipt["affectedIds"],"destinationBoardId":dest}})
                    }
                    "save_cell" | "save_item" => {
                        let key = if name == "save_cell" {
                            "saveCell"
                        } else {
                            "saveItem"
                        };
                        let item_id = if key == "saveCell" {
                            &data[key]["itemId"]
                        } else {
                            &data[key]["id"]
                        };
                        let read_args =
                            json!({"boardId":body["variables"]["boardId"],"itemId":item_id});
                        let read = TOOLS
                            .iter()
                            .find(|t| t.name == "get_item")
                            .unwrap()
                            .request(&read_args)
                            .ok_or("Read the accepted item again.")?;
                        let detail = execute(&read)?;
                        if detail["errors"].is_array() {
                            return Ok(detail);
                        }
                        let mut item = reads::shape(
                            db,
                            &actor,
                            "get_item",
                            &read_args,
                            detail["data"].clone(),
                        )?["item"]["item"]
                            .take();
                        if key == "saveItem" {
                            item.as_object_mut().unwrap().remove("cells");
                        }
                        json!({(key):item})
                    }
                    _ => reads::shape(db, &actor, name, &vars, data)?,
                };
                Ok(json!({"data":data}))
            };
            let mut call_tool = call_tool;
            let mut value =
                call_tool().unwrap_or_else(|message| rejected(&message, started, false));
            if value.to_string().len() > 1024 * 1024 {
                value = rejected(
                    "RESULT_LIMIT: Result exceeded 1 MiB. Re-read a smaller projection before retrying.",
                    true,
                    true,
                );
            }
            let failed = value.get("errors").is_some_and(|e| !e.is_null());
            json!({"isError":failed,"content":[{"type":"text","text":value.to_string()}],"structuredContent":value})
        }
        _ => return error(-32601, "Method not found"),
    };
    reply(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
