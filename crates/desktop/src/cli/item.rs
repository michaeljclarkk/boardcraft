use super::{choice, failure, id, locate};
use boardcraft_client::{CellEdit, CellValue, EditClient, NameEdit, SavePost, UploadItemFile};
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Debug, PartialEq)]
pub(super) enum Action<'a> {
    Get,
    Status(&'a str),
    Rename(&'a str),
    Cell(Uuid, Box<CellValue>),
    Move(&'a str),
    Archive,
    Button(Uuid, Option<Uuid>),
    Updates(u32),
    Post(Option<Uuid>, &'a str),
    Files(u32),
    Upload(&'a str),
    Download(Uuid, &'a str),
}

pub(super) fn parse<'a>(name: &str, verb: &str, args: &[&'a str]) -> Result<Action<'a>, String> {
    use Action::*;
    let invalid = "Invalid item command. Run boardcraft --help.";
    Ok(match (name, verb, args) {
        ("items", "get", []) => Get,
        ("items", "update", ["--status", label]) if !label.trim().is_empty() => Status(label),
        ("items", "update", ["--title", title]) if !title.trim().is_empty() => Rename(title),
        ("items", "update", ["--column", column, "--value", value]) => Cell(
            id(column)?,
            serde_json::from_str(value).map_err(|e| format!("Invalid cell value: {e}"))?,
        ),
        ("items", "move", ["--group", group]) if !group.is_empty() => Move(group),
        ("buttons", "run", ["--column", column]) => Button(id(column)?, None),
        ("buttons", "run", ["--column", column, "--click-id", click]) => {
            Button(id(column)?, Some(id(click)?))
        }
        ("items", "archive", []) => Archive,
        ("updates", "list", []) => Updates(0),
        ("updates", "list", ["--offset", n]) => Updates(n.parse().map_err(|_| invalid)?),
        ("updates", "add", [body]) if !body.trim().is_empty() => Post(None, body),
        ("updates", "reply", [parent, body]) if !body.trim().is_empty() => {
            Post(Some(id(parent)?), body)
        }
        ("files", "list", []) => Files(0),
        ("files", "list", ["--offset", n]) => Files(n.parse().map_err(|_| invalid)?),
        ("files", "upload", [path]) if !path.is_empty() => Upload(path),
        ("files", "download", [file, path]) if !path.is_empty() => Download(id(file)?, path),
        _ => return Err(invalid.into()),
    })
}

pub(super) fn execute(
    client: &EditClient,
    item: Uuid,
    board: Option<Uuid>,
    action: Action<'_>,
    bytes: &mut Vec<u8>,
) -> Result<Value, String> {
    use Action::*;
    let (board, row) = locate(client, item, board)?;
    let revision = row.revision;
    Ok(match action {
        Get => {
            let window = client
                .read_projected_table_item(board, item, "", &Default::default())
                .map_err(failure)?;
            let row = window.items.first().unwrap_or(&row);
            json!({"board_id":board,"item":row,"cells":window.columns.cells,"status":window.status})
        }
        Status(label) => {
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
            json!({"board_id":board,"item_id":saved.item_id,"revision":saved.revision,"status":status,"value":saved.value})
        }
        Rename(title) => json!(
            client
                .rename_main_table_item(
                    board,
                    item,
                    &NameEdit {
                        title: title.into(),
                        revision
                    }
                )
                .map_err(failure)?
        ),
        Cell(column, value) => json!(
            client
                .save_cell(
                    board,
                    column,
                    item,
                    &CellEdit {
                        revision,
                        value: *value
                    }
                )
                .map_err(failure)?
        ),
        Move(group) => {
            let saved = client
                .move_main_table_item(board, item, group, revision)
                .map_err(failure)?;
            json!(saved)
        }
        Button(column, click) => {
            let click = click.unwrap_or_else(Uuid::new_v4);
            let outcome = client
                .run_button(board, column, item, click)
                .map_err(|e| format!("{} (click ID {click})", failure(e)))?;
            json!({"board_id":board,"item_id":item,"column_id":column,"click_id":click,"outcome":outcome})
        }
        Archive => {
            let operation = Uuid::new_v4();
            let board_revision = client.board_record(board).map_err(failure)?.revision;
            client
                .archive_main_table_item(board, item, operation, board_revision, revision, false)
                .map_err(failure)?;
            json!({"board_id":board,"item_id":item,"operation_id":operation,"archived":true})
        }
        Updates(offset) => json!(
            client
                .read_conversation(board, item, offset)
                .map_err(failure)?
        ),
        Post(parent_id, body) => {
            let post = SavePost {
                id: Uuid::new_v4(),
                parent_id,
                item_revision: revision,
                body: body.into(),
                body_format: "markdown".into(),
                attachments: vec![],
            };
            post.validate().map_err(failure)?;
            let page = client.save_post(board, item, &post).map_err(failure)?;
            json!({"board_id":board,"item_id":item,"post_id":post.id,"parent_id":parent_id,"revision":page.item_revision})
        }
        Files(offset) => json!(
            client
                .read_item_files(board, item, offset)
                .map_err(failure)?
        ),
        Upload(name) => {
            let input = UploadItemFile::new(
                Uuid::new_v4(),
                name.to_string(),
                std::mem::take(bytes),
                revision,
            );
            json!(
                client
                    .upload_item_file(board, item, &input)
                    .map_err(failure)?
            )
        }
        Download(file, _) => {
            *bytes = client.read_item_file(board, item, file).map_err(failure)?;
            json!({"board_id":board,"item_id":item,"file_id":file,"size":bytes.len()})
        }
    })
}
