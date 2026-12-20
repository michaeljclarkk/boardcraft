//! Windows app-private draft locations owned by the desktop shell.
//!
//! The shared UI decides which draft keys exist and maps them to file names.
//! This shell chooses the directory under `%LOCALAPPDATA%` for the current
//! server origin and remembers the older, pre-per-origin status-label layout.
use std::path::{Path, PathBuf};

/// `%LOCALAPPDATA%\Boardcraft\origin-{host}-{port}`: the per-origin
/// app-private directory holding this connection's draft files.
pub(super) fn origin_draft_directory(host: impl std::fmt::Display, port: u16) -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")?;
    Some(origin_draft_directory_in(Path::new(&root), host, port))
}

fn origin_draft_directory_in(root: &Path, host: impl std::fmt::Display, port: u16) -> PathBuf {
    root.join(boardcraft_ui::DATA_DIRECTORY)
        .join(format!("origin-{host}-{port}"))
}

/// `%LOCALAPPDATA%\Boardcraft\status-label-drafts\{port}-{suffix}.json`: the
/// pre-per-origin location shared with older Windows releases. Only
/// `status-labels:` draft keys ever used it.
pub(super) fn legacy_status_label_draft(port: u16, suffix: &str) -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")?;
    Some(legacy_status_label_draft_in(Path::new(&root), port, suffix))
}

fn legacy_status_label_draft_in(root: &Path, port: u16, suffix: &str) -> PathBuf {
    root.join(boardcraft_ui::DATA_DIRECTORY)
        .join("status-label-drafts")
        .join(format!("{port}-{suffix}.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_origin_drafts_live_under_the_local_app_data_product_directory() {
        let root = Path::new(r"C:\Users\person\AppData\Local");
        assert_eq!(
            origin_draft_directory_in(root, "127.0.0.1", 5085),
            root.join("Boardcraft").join("origin-127.0.0.1-5085")
        );
    }

    #[test]
    fn legacy_status_label_drafts_keep_the_windows_layout() {
        let root = Path::new(r"C:\Users\person\AppData\Local");
        assert_eq!(
            legacy_status_label_draft_in(root, 5085, "actor-board-column"),
            root.join("Boardcraft")
                .join("status-label-drafts")
                .join("5085-actor-board-column.json")
        );
    }
}
