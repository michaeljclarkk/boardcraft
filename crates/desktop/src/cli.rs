use boardcraft_client::{
    EditClient, EditError, GlobalSearchInput, SavedItem, SearchResultKind, StatusChoice,
};
use serde_json::{Value, json};
use uuid::Uuid;

mod api;
mod capture;
pub use capture::Mounted;
mod item;
mod local;
mod views;
use item::Action;

pub use local::{mount, start};

const HELP: &str = r#"boardcraft <command> [--json]

  schema [type-name]
  query <document|-> [--variables <json>] [--operation <name>]
  mutation <document|-> [--variables <json>] [--operation <name>]
  screenshot <new-path.png> [--board <board> --view <view>]
  buttons run <item> --column <column> [--click-id <uuid>]
  boards list | boards get <board>
  items list <board> [--offset N] | items search <text> [--offset N]
  items create <board> --group <group-id> --title <title>
  items get <item>
  items update <item> --status <label> | --title <title> | --column <id> --value <json>
  items move <item> --group <group-id>
  items archive <item>
  updates list <item> [--offset N] | updates add <item> <markdown>
  updates reply <item> <post> <markdown>
  users list [search]
  files list <item> [--offset N] | files upload <item> <path>
  files download <item> <file> <new-path>
  views list <board> | views get <board> <view>
  views create <board> --name <name> [--kind <kind>] [--settings <json>]
  views update <board> <view> [--name <name>] [--settings <json>]
  views delete <board> <view>
  notifications list [--unread]

Use UUIDs for boards, items, posts, files and views. Append --board <board> to
commands targeting an existing item. Use - to read a GraphQL document from stdin.
Keep Boardcraft open and signed in. Use IDs from items search.
With no arguments Boardcraft opens the desktop. Other launch forms:
  browse <server> | connect <server> <board-uuid> | <board-uuid>"#;

#[derive(Debug, PartialEq)]
enum Command<'a> {
    Screenshot(&'a str, Option<(Uuid, Uuid)>),
    Boards,
    Search(&'a str, usize),
    Api {
        mutation: bool,
        document: &'a str,
        variables: Value,
        operation: Option<&'a str>,
    },
    Board(Uuid),
    List(Uuid, usize),
    Create(Uuid, &'a str, &'a str),
    Item(Uuid, Option<Uuid>, Action<'a>),
    Users(&'a str),
    View(Uuid, views::View),
    Notifications(bool),
}

fn id(s: &str) -> Result<Uuid, String> {
    Uuid::parse_str(s)
        .ok()
        .filter(|v| !v.is_nil())
        .ok_or_else(|| "Expected a nonzero UUID from boards list or items search.".into())
}

fn parse(args: &[String]) -> Result<Command<'_>, String> {
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    let invalid = "Invalid command or arguments. Run boardcraft --help.";
    Ok(match words.as_slice() {
        ["schema" | "query" | "mutation", ..] => return api::parse(&words),
        ["screenshot", path] if !path.is_empty() => Command::Screenshot(path, None),
        ["screenshot", path, "--board", board, "--view", view] if !path.is_empty() => {
            Command::Screenshot(path, Some((id(board)?, id(view)?)))
        }
        ["boards", "list"] => Command::Boards,
        ["boards", "get", board] => Command::Board(id(board)?),
        ["notifications", "list"] => Command::Notifications(false),
        ["notifications", "list", "--unread"] => Command::Notifications(true),
        ["users", "list"] => Command::Users(""),
        ["users", "list", q] => Command::Users(q),
        ["items", "search", q] if !q.trim().is_empty() => Command::Search(q, 0),
        ["items", "search", q, "--offset", n] if !q.trim().is_empty() => {
            Command::Search(q, n.parse().map_err(|_| invalid)?)
        }
        ["items", "list", board] => Command::List(id(board)?, 0),
        ["items", "list", board, "--offset", n] => {
            Command::List(id(board)?, n.parse().map_err(|_| invalid)?)
        }
        ["items", "create", board, "--group", group, "--title", title]
        | ["items", "create", board, "--title", title, "--group", group]
            if !group.is_empty() && !title.trim().is_empty() =>
        {
            Command::Create(id(board)?, group, title)
        }
        ["views", rest @ ..] => {
            let (board, action) = views::parse(rest)?;
            Command::View(board, action)
        }
        [
            noun @ ("items" | "updates" | "files" | "buttons"),
            verb,
            item,
            rest @ ..,
        ] => {
            let (options, board) = match rest {
                [options @ .., "--board", board] => (options, Some(id(board)?)),
                _ => (rest, None),
            };
            Command::Item(id(item)?, board, item::parse(noun, verb, options)?)
        }
        _ => return Err(invalid.into()),
    })
}

fn dispatch(args: &mut [String]) -> Result<Value, (i32, String)> {
    if matches!(args,[s] if matches!(s.as_str(),"help"|"-h"|"--help")) {
        return Ok(json!({"help":HELP}));
    }
    if matches!(args,[kind,doc,..] if matches!(kind.as_str(),"query"|"mutation") && doc=="-") {
        use std::io::Read;
        let mut text = String::new();
        std::io::stdin()
            .take(65537)
            .read_to_string(&mut text)
            .map_err(|e| (2, e.to_string()))?;
        args[1] = text;
    }
    let command = parse(args).map_err(|e| (2, e))?;
    local::request(args, &command).map_err(|e| (1, e))
}

pub fn run(mut args: Vec<String>) -> ! {
    let json = if args.first().is_some_and(|s| s == "--json") {
        args.remove(0);
        true
    } else if args.last().is_some_and(|s| s == "--json") {
        args.pop();
        true
    } else {
        false
    };
    match dispatch(&mut args) {
        Ok(value)
            if value["errors"]
                .as_array()
                .is_some_and(|errors| !errors.is_empty()) =>
        {
            eprintln!("{value}");
            std::process::exit(1)
        }
        Ok(value) => {
            if json {
                println!("{value}");
            } else if let Some(help) = value["help"].as_str() {
                println!("{help}");
            } else {
                print_result(&value);
            }
            std::process::exit(0)
        }
        Err((code, error)) => {
            if json {
                eprintln!("{}", json!({"error":error}));
            } else {
                eprintln!("{error}");
            }
            std::process::exit(code)
        }
    }
}

// Names and messages come from other users. Keep terminal control sequences inert.
fn field(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .replace(char::is_control, " ")
}

fn print_result(value: &Value) {
    if let Some(rows) = value["boards"].as_array() {
        for row in rows {
            println!("{}  {}", field(&row["id"]), field(&row["name"]));
        }
        println!("{} boards", rows.len());
    } else if let Some(rows) = value["results"].as_array() {
        for row in rows {
            println!(
                "{}  {}  ({})",
                field(&row["item_id"]),
                field(&row["title"]),
                field(&row["board_name"])
            );
        }
        println!("{} matches", value["total_count"]);
        if value["has_more"] == true {
            println!(
                "Next page: --offset {}",
                value["offset"].as_u64().unwrap_or_default() + rows.len() as u64
            );
        }
    } else if let Some(rows) = value["notifications"].as_array() {
        for row in rows {
            println!("{}  {}", field(&row["title"]), field(&row["message"]));
        }
        println!("{} unread", value["unread"]);
    } else {
        println!("{value:#}");
    }
}

fn failure(e: EditError) -> String {
    match e {
        EditError::SessionRejected => "Session expired. Sign in again.".into(),
        EditError::PermissionDenied => "Permission denied.".into(),
        EditError::Conflict => "Revision conflict. Read the item again.".into(),
        EditError::Network | EditError::Transport | EditError::HostFault => {
            "Server request failed. Check for saved changes before retrying.".into()
        }
        _ => format!("{e:?}"),
    }
}

fn locate(
    client: &EditClient,
    item: Uuid,
    board: Option<Uuid>,
) -> Result<(Uuid, SavedItem), String> {
    if let Some(board) = board {
        return client
            .read_main_table_item(board, item)
            .map(|row| (board, row))
            .map_err(failure);
    }
    for board in client.list_board_records().map_err(failure)? {
        match client.read_main_table_item(board.id, item) {
            Ok(row) => return Ok((board.id, row)),
            Err(
                EditError::Missing | EditError::AccessUnavailable | EditError::PermissionDenied,
            ) => continue,
            Err(e) => return Err(failure(e)),
        }
    }
    Err("Item not found on visible boards. Check the item ID and --board.".into())
}

fn choice(choices: &[StatusChoice], label: &str) -> Result<Option<String>, String> {
    let mut matches = choices
        .iter()
        .filter(|v| v.state == 0 && v.label.eq_ignore_ascii_case(label));
    match (matches.next(), matches.next()) {
        (Some(v), None) => Ok(v.value()),
        (None, _) => Err("No active status matches that label.".into()),
        _ => Err("Multiple active statuses match that label.".into()),
    }
}

fn execute(mounted: &Mounted, command: Command<'_>, bytes: &mut Vec<u8>) -> Result<Value, String> {
    let client = &mounted.client;
    Ok(match command {
        Command::Screenshot(_, target) => mounted.screenshot(target, bytes)?,
        Command::Boards => {
            let boards = client
                .list_board_records()
                .map_err(failure)?
                .into_iter()
                .map(|b| json!({"id":b.id,"name":b.name,"workspace_id":b.workspace_id}))
                .collect::<Vec<_>>();
            json!({"boards":boards})
        }
        Command::Search(query, offset) => {
            let page = client
                .global_search(&GlobalSearchInput {
                    query: query.into(),
                    types: vec![SearchResultKind::Item],
                    offset,
                    ..Default::default()
                })
                .map_err(failure)?;
            json!({
                "results":page.results, "offset":page.offset, "total_count":page.total_count,
                "has_more":page.has_more, "issues":page.issues
            })
        }
        Command::Notifications(unread) => {
            json!(client.list_notifications(unread).map_err(failure)?)
        }
        Command::Api {
            mutation,
            document,
            variables,
            operation,
        } => client
            .graphql_operation(mutation, document, &variables, operation)
            .map_err(|e| match e {
                EditError::InvalidDraft => {
                    "Check the document, operation name and query/mutation kind.".into()
                }
                _ => failure(e),
            })?,
        Command::Board(board) => {
            let table = client.read_main_table_structure(board).map_err(failure)?;
            let groups = table
                .groups()
                .iter()
                .map(|g| json!({"id":g.id(),"name":g.name()}))
                .collect::<Vec<_>>();
            let columns = client
                .read_selection_columns(board)
                .map_err(failure)?
                .columns;
            json!({"board":client.board_record(board).map_err(failure)?,"groups":groups,"columns":columns})
        }
        Command::List(board, offset) => {
            let page = client
                .read_main_table_window(board, offset, 100)
                .map_err(failure)?;
            json!({"board_id":board,"items":page.items,"offset":offset,"next_offset":(page.items.len()==100).then(||offset.saturating_add(page.items.len()))})
        }
        Command::Create(board, group, title) => {
            let saved = client
                .create_main_table_item(board, group, Uuid::new_v4(), title)
                .map_err(failure)?;
            json!(saved)
        }
        Command::Item(id, board, action) => item::execute(client, id, board, action, bytes)?,
        Command::Users(query) => json!({"users":client.list_users(query).map_err(failure)?}),
        Command::View(board, action) => views::execute(client, board, action)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_reject_invalid_targets_and_unexpected_arguments() {
        let item = Uuid::new_v4();
        let board = Uuid::new_v4();
        let args = [
            "items",
            "update",
            &item.to_string(),
            "--status",
            "In progress",
            "--board",
            &board.to_string(),
        ]
        .map(str::to_owned);
        assert_eq!(
            parse(&args),
            Ok(Command::Item(
                item,
                Some(board),
                Action::Status("In progress")
            ))
        );
        assert!(parse(&args[..4]).is_err());
        assert!(parse(&["updates", "add", "123", "text"].map(str::to_owned)).is_err());
        assert!(parse(&["boards", "list", "--token", "abc"].map(str::to_owned)).is_err());
        assert!(parse(&["admin", "reset"].map(str::to_owned)).is_err());
    }

    #[test]
    fn graphql_options_require_an_object_and_one_operation_name() {
        assert!(matches!(
            api::parse(&[
                "mutation",
                "mutation Write { __typename }",
                "--operation",
                "Write",
                "--variables",
                "{}"
            ]),
            Ok(Command::Api {
                mutation: true,
                operation: Some("Write"),
                ..
            })
        ));
        assert!(api::parse(&["query", "{}", "--variables", "[]"]).is_err());
        assert!(api::parse(&["query", "{}", "--operation", "A", "--operation", "B"]).is_err());
    }

    #[test]
    fn view_edits_preserve_unspecified_settings_and_reject_kind_changes() {
        let id = Uuid::new_v4().to_string();
        assert!(matches!(
            views::parse(&["update", &id, &id, "--name", "Planning"]),
            Ok((_, views::View::Update(_, Some(_), None)))
        ));
        assert!(views::parse(&["update", &id, &id, "--kind", "map"]).is_err());
        assert!(views::parse(&["create", &id, "--name", "Planning", "--kind", "typo"]).is_err());
    }

    #[test]
    fn screenshot_targets_and_button_retries_are_explicit() {
        let id = Uuid::new_v4().to_string();
        let shot = ["screenshot", "view.png", "--board", &id, "--view", &id].map(str::to_owned);
        assert!(parse(&shot[..4]).is_err());
        assert!(matches!(parse(&shot), Ok(Command::Screenshot(_, Some(_)))));
        assert!(matches!(
            item::parse("buttons", "run", &["--column", &id, "--click-id", &id]),
            Ok(Action::Button(_, Some(_)))
        ));
        assert!(item::parse("buttons", "run", &["--column", &id, "--click-id", "bad"]).is_err());
    }

    #[test]
    fn status_uses_active_keys_and_rejects_ambiguous_labels() {
        let mut entry = StatusChoice {
            key: "finished".into(),
            label: "Done".into(),
            color: String::new(),
            state: 0,
        };
        assert_eq!(
            choice(std::slice::from_ref(&entry), "done"),
            Ok(Some("finished".into()))
        );
        assert!(choice(&[entry.clone(), entry.clone()], "Done").is_err());
        entry.state = 1;
        assert!(choice(&[entry], "Done").is_err());
    }
}
