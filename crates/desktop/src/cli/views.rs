use boardcraft_client::{DeleteView, EditClient, SaveBoardView, ViewKind, ViewSettings};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{failure, id};

#[derive(Debug, PartialEq)]
pub(super) enum View {
    List,
    Get(Uuid),
    Create(String, ViewKind, Option<Box<ViewSettings>>),
    Update(Uuid, Option<String>, Option<Box<ViewSettings>>),
    Delete(Uuid),
}

pub(super) fn parse(args: &[&str]) -> Result<(Uuid, View), String> {
    let invalid = "Expected views list|get|create|update|delete <board-id> ... See --help.";
    let [action, board, rest @ ..] = args else {
        return Err(invalid.into());
    };
    let board = id(board)?;
    let (view, options) = match (*action, rest) {
        ("list", []) => return Ok((board, View::List)),
        ("get", [view]) => return Ok((board, View::Get(id(view)?))),
        ("delete", [view]) => return Ok((board, View::Delete(id(view)?))),
        ("create", options) => (None, options),
        ("update", [view, options @ ..]) => (Some(id(view)?), options),
        _ => return Err(invalid.into()),
    };
    let mut kind = None;
    let mut name = None;
    let mut settings = None;
    for option in options.chunks(2) {
        match option {
            ["--name", n] if name.is_none() && !n.trim().is_empty() => name = Some(n.to_string()),
            ["--kind", k] if view.is_none() && kind.is_none() => {
                kind = Some(serde_json::from_value(json!(k)).map_err(|_| "Unknown view kind.")?)
            }
            ["--settings", s] if settings.is_none() => {
                settings = Some(
                    serde_json::from_str(s).map_err(|e| format!("Invalid view settings: {e}"))?,
                )
            }
            _ => return Err(invalid.into()),
        }
    }
    let command = match view {
        Some(id) if name.is_some() || settings.is_some() => View::Update(id, name, settings),
        Some(_) => return Err("Provide --name or --settings.".into()),
        None => View::Create(
            name.ok_or("Provide --name.")?,
            kind.unwrap_or_default(),
            settings,
        ),
    };
    Ok((board, command))
}

pub(super) fn execute(client: &EditClient, board: Uuid, action: View) -> Result<Value, String> {
    let read = |id| {
        client
            .read_view_catalog(board)
            .map_err(failure)?
            .views
            .into_iter()
            .find(|v| v.id == id)
            .ok_or_else(|| String::from("View not found on that board."))
    };
    let input = match action {
        View::List => return Ok(json!(client.read_view_catalog(board).map_err(failure)?)),
        View::Get(id) => return Ok(json!(read(id)?)),
        View::Delete(id) => {
            let view = read(id)?;
            if view.is_main {
                return Err("The main view cannot be deleted.".into());
            }
            let deleted = client
                .delete_board_view(board, id, &DeleteView::new(view.revision))
                .map_err(failure)?;
            if !deleted {
                return Err("View was not deleted.".into());
            }
            return Ok(json!({"board_id":board,"id":id,"deleted":true}));
        }
        View::Create(name, kind, settings) => {
            let id = Uuid::new_v4();
            let settings = match settings {
                Some(settings) => *settings,
                None => {
                    let columns = client.read_selection_columns(board).map_err(failure)?;
                    boardcraft_ui::groups::new_visual_settings(kind, id, &columns.columns)
                }
            };
            SaveBoardView::new(id, name, 0, kind, settings)
        }
        View::Update(id, name, settings) => {
            let view = read(id)?;
            let settings = settings
                .map(|v| *v)
                .or(view.settings)
                .ok_or("This view needs explicit settings.")?;
            SaveBoardView::new(
                id,
                name.unwrap_or(view.name),
                view.revision,
                view.kind,
                settings,
            )
        }
    };
    Ok(json!(
        client.save_board_view(board, &input).map_err(failure)?
    ))
}
