//! Case-insensitive substring filtering over the already-authorized board list.

use boardcraft_client::BoardRecord;
use uuid::Uuid;

pub(crate) struct SidebarRow {
    pub id: Uuid,
    pub name: String,
    pub plugin: Option<String>,
}

/// Search shortcuts and boards in the same order on every platform.
pub(crate) fn filter_workspace_boards(
    boards: &[BoardRecord],
    workspace: Option<Uuid>,
    query: &str,
) -> Vec<SidebarRow> {
    let query = query.to_lowercase();
    let mut rows = Vec::new();
    for board in boards
        .iter()
        .filter(|board| workspace.is_none_or(|id| board.workspace_id == id))
    {
        for app in &board.extensions {
            if let Some(entry) = &app.ui.workspace_sidebar {
                let name = format!("{} · {}", entry.label, app.id);
                if name.to_lowercase().contains(&query) {
                    rows.push(SidebarRow {
                        id: board.id,
                        name,
                        plugin: Some(app.id.clone()),
                    });
                }
            }
        }
        if board.name.to_lowercase().contains(&query) {
            rows.push(SidebarRow {
                id: board.id,
                name: board.name.clone(),
                plugin: None,
            });
        }
    }
    rows
}
