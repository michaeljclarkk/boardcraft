use serde_json::{Value, json};

const INPUTS: &[(&str, &str, &str)] = &[
    (
        "save_item",
        "SaveItemInput",
        "id:UUID! expectedRevision:Int! name:String! groupId:String! status:Int category:Int priority:Int approved:Boolean! assigned:[String!]! due:Date completed:Date changedFields:[String!] boardId:UUID parentItemId:UUID",
    ),
    (
        "save_cell",
        "SaveCellInput",
        "boardId:UUID! itemId:UUID! columnId:String! expectedRevision:Int! text:String labelId:String people:[String!] date:Date checked:Boolean number:Decimal numberText:String labelIds:[String!] timelineStart:Date timelineEnd:Date time:LocalTime linkUrl:String linkText:String locationAddress:String locationLatitude:String locationLongitude:String countryCode:String countryName:String",
    ),
    (
        "save_post",
        "SavePostInput",
        "id:UUID! itemId:UUID! parentId:UUID expectedRevision:Int! html:String! format:String=html",
    ),
    (
        "change_items",
        "ChangeItemsInput",
        "operationId:UUID! boardId:UUID! expectedBoardRevision:Int! items:[ItemRevisionInput!]! action:ItemBatchAction! destinationBoardId:UUID destinationGroupId:String parentItemId:UUID columnMappings:[ColumnMoveMappingInput!] beforeItemId:UUID afterItemId:UUID",
    ),
    (
        "search",
        "GlobalSearchInput",
        "query:String mode:SearchMode types:[SearchResultKind!] workspaceIds:[UUID!] boardIds:[UUID!] groupIds:[String!] personIds:[String!] relation:SearchRelation sort:SearchSort includeArchived:Boolean postFilters:[UpdateSearchFilter!] fileTypes:[SearchFileType!] dateFrom:Date dateTo:Date offset:Int limit:Int",
    ),
    ("", "ItemRevisionInput", "id:UUID! expectedRevision:Int!"),
    (
        "",
        "ColumnMoveMappingInput",
        "sourceColumnId:String! targetColumnId:String",
    ),
];
const ENUMS: &[(&str, &str)] = &[
    (
        "ItemBatchAction",
        "DUPLICATE ARCHIVE DELETE RESTORE MOVE CONVERT_TO_SUBITEM CONVERT_TO_ITEM",
    ),
    ("SearchMode", "CLASSIC QUICK"),
    (
        "SearchResultKind",
        "BOARD ITEM UPDATE FILE PERSON TAG DOCUMENT WORKSPACE DASHBOARD AGENT",
    ),
    ("SearchSort", "RELEVANCE TIME"),
    (
        "SearchRelation",
        "ANY ASSIGNED_TO_ME MENTIONED_ME MY_FILES ARCHIVED_BOARDS",
    ),
    (
        "UpdateSearchFilter",
        "I_MENTIONED I_WROTE HAS_ATTACHMENTS HAS_LINKS IS_REPLY I_DID_NOT_REPLY ARCHIVED",
    ),
    (
        "SearchFileType",
        "IMAGE WORD POWER_POINT EXCEL PDF ZIP MUSIC VIDEO PLAIN",
    ),
];

fn fields(spec: &str) -> Vec<Value> {
    spec.split_whitespace().map(|entry|{
        let (name,t)=entry.split_once(':').unwrap();
        let (ty,default)=t.split_once('=').map_or((t,None),|(ty,d)|(ty,Some(d)));
        json!({"name":name,"description":null,"type":ty,"required":ty.ends_with('!') && default.is_none(),"defaultValue":default})
    }).collect()
}
fn field_schema(ty: &str) -> Value {
    let inner = ty.trim_end_matches('!');
    let schema = match inner {
        "UUID" => json!({"type":"string","format":"uuid"}),
        "Int" => json!({"type":"integer","minimum":i32::MIN,"maximum":i32::MAX}),
        "Decimal" => json!({"type":"number"}),
        "Boolean" => json!({"type":"boolean"}),
        "Date" => json!({"type":"string","format":"date"}),
        s if s.starts_with('[') => json!({"type":"array","items":field_schema(&s[1..s.len()-1])}),
        s => {
            if let Some((_, values)) = ENUMS.iter().find(|(n, _)| *n == s) {
                json!({"type":"string","enum":values.split_whitespace().collect::<Vec<_>>()})
            } else if let Some((_, _, spec)) = INPUTS.iter().find(|(_, n, _)| *n == s) {
                object(spec)
            } else {
                json!({"type":"string"})
            }
        }
    };
    if inner == ty {
        json!({"anyOf":[schema,{"type":"null"}]})
    } else {
        schema
    }
}
fn object(spec: &str) -> Value {
    let mut props = json!({});
    let mut required = Vec::new();
    for f in fields(spec) {
        let n = f["name"].as_str().unwrap();
        if f["required"] == true {
            required.push(n.to_owned());
        }
        props[n] = field_schema(f["type"].as_str().unwrap());
        if !f["defaultValue"].is_null() {
            props[n]["default"] = f["defaultValue"].clone();
        }
    }
    json!({"type":"object","properties":props,"required":required,"additionalProperties":false})
}

pub(super) fn arguments(tool: &str) -> Option<Value> {
    if let Some((_, name, spec)) = INPUTS.iter().find(|(t, _, _)| *t == tool) {
        return Some(
            json!({"type":"object","$defs":{(*name):object(spec)},"properties":{"input":{"$ref":format!("#/$defs/{name}")}},"required":["input"],"additionalProperties":false}),
        );
    }
    Some(object(match tool {
        "get_item" => "id:UUID! boardId:UUID postOffset:Int fileOffset:Int",
        "get_board_items_page" => {
            "boardId:UUID! viewId:UUID offset:Int search:String mine:Boolean includeInactiveItems:Boolean"
        }
        "get_board_info" => "boardId:UUID! viewId:UUID",
        _ => return None,
    }))
}

pub(super) fn details(name: &str) -> Option<Value> {
    let mut d = json!({"name":name,"description":null,"fields":[],"inputFields":[],"enumValues":[],"possibleTypes":[]});
    if let Some((_, _, spec)) = INPUTS.iter().find(|(_, n, _)| *n == name) {
        d["kind"] = json!("INPUT_OBJECT");
        d["inputFields"] = json!(fields(spec));
        d["jsonSchema"] = object(spec);
    } else if let Some((_, values)) = ENUMS.iter().find(|(n, _)| *n == name) {
        d["kind"] = json!("ENUM");
        d["enumValues"] = json!(
            values
                .split_whitespace()
                .map(|v| json!({"name":v,"description":null}))
                .collect::<Vec<_>>()
        );
        d["jsonSchema"] = field_schema(&format!("{name}!"));
    } else {
        return None;
    }
    Some(d)
}

fn type_ref(r: &Value) -> String {
    match r["kind"].as_str() {
        Some("NON_NULL") => format!("{}!", type_ref(&r["ofType"])),
        Some("LIST") => format!("[{}]", type_ref(&r["ofType"])),
        _ => r["name"].as_str().unwrap_or_default().to_string(),
    }
}
fn format_fields(list: &mut Value) {
    if let Some(fields) = list.as_array_mut() {
        fields.retain(|f| f["name"] != "accountDirectory");
        for f in fields {
            let ty = type_ref(&f["type"]);
            f["type"] = json!(ty);
            if let Some(args) = f.get_mut("args") {
                format_fields(args);
                f["arguments"] = args.take();
                f.as_object_mut().unwrap().remove("args");
            } else {
                f["required"] = json!(ty.ends_with('!') && f["defaultValue"].is_null());
            }
        }
    } else {
        *list = json!([])
    }
}
pub(super) fn describe_type(mut data: Value) -> Value {
    for key in ["fields", "inputFields"] {
        format_fields(&mut data[key]);
    }
    for key in ["possibleTypes", "enumValues"] {
        if data[key].is_null() {
            data[key] = json!([]);
        }
    }
    if let Some(types) = data["possibleTypes"].as_array_mut() {
        for t in types {
            *t = t["name"].take()
        }
    }
    data
}

pub(super) fn overview(mut schema: Value, args: &Value) -> Value {
    let search = args["search"].as_str().unwrap_or_default().to_lowercase();
    let matches = |v: &Value| {
        v["name"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .contains(&search)
    };
    let mut out = json!({"query_fields":[],"mutation_fields":[],"coverage":[],"types":[],"notice":"Queries may initialize metadata. Separate mutation root fields commit independently. File bytes use authenticated HTTP."});
    let mut coverage = Vec::new();
    for (root, kind, target) in [
        ("queryType", "read", "query_fields"),
        ("mutationType", "write", "mutation_fields"),
    ] {
        let mut list = schema[root]["fields"].take();
        format_fields(&mut list);
        if let Some(fields) = list.as_array_mut() {
            fields.retain(&matches);
            for f in fields {
                coverage.push(json!({"operation":kind,"field":f["name"],"tool":format!("all_api_{kind}"),"supported":true,"reason":null}));
            }
        }
        if args["operationType"].as_str().is_none_or(|s| s == kind) {
            out[target] = list;
        }
    }
    let mut types = schema["types"].take();
    if let Some(list) = types.as_array_mut() {
        for (_, name, _) in INPUTS {
            list.push(json!({"name":name,"kind":"INPUT_OBJECT"}));
        }
        for (name, _) in ENUMS {
            list.push(json!({"name":name,"kind":"ENUM"}));
        }
        list.retain(matches);
        list.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        list.dedup_by(|a, b| a["name"] == b["name"]);
    }
    out["coverage"] = json!(coverage);
    out["types"] = types;
    out
}
