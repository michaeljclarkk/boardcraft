use boardcraft_client::{
    EditClient, EditError, GlobalSearchInput, SavePost, SearchResultKind, StatusChoice,
};
use serde_json::{Value, json};
use uuid::Uuid;

mod local;

pub use local::{mount, start};

const HELP: &str = r#"boardcraft <command> [--json]

  boards list
  items search <text> [--offset N]
  items update <item-uuid> --status <label> [--board <board-uuid>]
  updates add <item-uuid> <markdown> [--board <board-uuid>]
  notifications list [--unread]

Keep Boardcraft open and signed in. Use IDs from items search.
With no arguments Boardcraft opens the desktop. Other launch forms:
  browse <server> | connect <server> <board-uuid> | <board-uuid>"#;

#[derive(Debug, PartialEq)]
enum Command<'a> {
    Boards,
    Search(&'a str, usize),
    Status(Uuid, &'a str, Option<Uuid>),
    Post(Uuid, &'a str, Option<Uuid>),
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
    let (words, board) = match words.as_slice() {
        [rest @ .., "--board", b] => (rest, Some(id(b)?)),
        other => (other, None),
    };
    Ok(match words {
        ["boards", "list"] if board.is_none() => Command::Boards,
        ["notifications", "list"] if board.is_none() => Command::Notifications(false),
        ["notifications", "list", "--unread"] if board.is_none() => Command::Notifications(true),
        ["items", "search", q] if board.is_none() && !q.trim().is_empty() => Command::Search(q, 0),
        ["items", "search", q, "--offset", n] if board.is_none() && !q.trim().is_empty() => {
            Command::Search(q, n.parse().map_err(|_| invalid)?)
        }
        ["items", "update", item, "--status", label] if !label.trim().is_empty() => {
            Command::Status(id(item)?, label, board)
        }
        ["updates", "add", item, body] if !body.trim().is_empty() => {
            Command::Post(id(item)?, body, board)
        }
        _ => return Err(invalid.into()),
    })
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
    let result = if matches!(args.as_slice(),[s] if matches!(s.as_str(),"help"|"-h"|"--help")) {
        Ok(json!({"help":HELP}))
    } else if let Err(e) = parse(&args) {
        Err((2, e))
    } else {
        local::request(&args).map_err(|e| (1, e))
    };
    match result {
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

fn locate(client: &EditClient, item: Uuid, board: Option<Uuid>) -> Result<(Uuid, i64), String> {
    if let Some(board) = board {
        return client
            .read_main_table_item(board, item)
            .map(|row| (board, row.revision))
            .map_err(failure);
    }
    for board in client.list_board_records().map_err(failure)? {
        match client.read_main_table_item(board.id, item) {
            Ok(row) => return Ok((board.id, row.revision)),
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

fn execute(client: &EditClient, args: &[String]) -> Result<Value, String> {
    Ok(match parse(args)? {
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
        Command::Status(item, label, board) => {
            let (board, revision) = locate(client, item, board)?;
            let table = client.read_status(board).map_err(failure)?;
            let value = choice(&table.choices, label)?;
            let saved = client
                .set_status(board, table.column_id, item, revision, value)
                .map_err(failure)?;
            let status = table
                .choices
                .iter()
                .find(|c| c.value() == saved.value)
                .map(|c| &c.label);
            json!({
                "board_id":board, "item_id":saved.item_id, "revision":saved.revision,
                "status":status, "value":saved.value
            })
        }
        Command::Post(item, body, board) => {
            let (board, item_revision) = locate(client, item, board)?;
            let post = SavePost {
                id: Uuid::new_v4(),
                parent_id: None,
                item_revision,
                body: body.into(),
                body_format: "markdown".into(),
                attachments: vec![],
            };
            post.validate().map_err(failure)?;
            let page = client.save_post(board, item, &post).map_err(failure)?;
            json!({"board_id":board,"item_id":item,"post_id":post.id,"revision":page.item_revision})
        }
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
            Ok(Command::Status(item, "In progress", Some(board)))
        );
        assert!(parse(&args[..4]).is_err());
        assert!(parse(&["updates", "add", "123", "text"].map(str::to_owned)).is_err());
        assert!(parse(&["boards", "list", "--token", "abc"].map(str::to_owned)).is_err());
        assert!(parse(&["admin", "reset"].map(str::to_owned)).is_err());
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
