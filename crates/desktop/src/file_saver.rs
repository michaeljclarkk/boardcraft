//! Windows save-path adapters for the shared UI.
//!
//! The desktop shell owns the OS save dialog, its initial folder, and the
//! destination write. Android supplies its own Storage Access Framework saver
//! through the same shared capability hooks.
use boardcraft_ui::session::{FileDownload, FileSaveFuture};
use std::fs;
use std::path::PathBuf;

/// Starts in the person's Downloads folder when it exists; otherwise the
/// temporary directory is a valid writable location.
pub(super) fn download_directory() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    home.map(PathBuf::from)
        .map(|home| home.join("Downloads"))
        .filter(|downloads| downloads.is_dir())
        .unwrap_or_else(std::env::temp_dir)
}

/// The desktop save-path adapter installed into the shared session and
/// transport. The dialog starts in the click gesture; the accepted bytes are
/// written once the person chooses a destination.
pub(super) fn save(cx: &mut gpui_kit::App, download: FileDownload) -> FileSaveFuture {
    let name = download.name().to_owned();
    let prompt = cx.prompt_for_new_path(&download_directory(), Some(&name));
    let executor = cx.background_executor().clone();
    Box::pin(async move {
        let path = prompt
            .await
            .map_err(|_| "The save dialog was interrupted.".to_owned())?
            .map_err(|_| "Could not open the save dialog.".to_owned())?;
        let Some(path) = path else {
            return Ok(false);
        };
        let (_, _, bytes) = download.into_parts();
        executor
            .spawn(async move {
                fs::write(&path, &bytes)
                    .map(|_| true)
                    .map_err(|_| "The file could not be saved. Choose another location.".to_owned())
            })
            .await
    })
}

/// Windows streamed account-export save flow. The desktop shell owns the save
/// dialog and the client call that writes the chosen destination; the shared
/// UI keeps the account-export screen and its feedback.
#[cfg(windows)]
pub(super) fn save_account_entry(
    client: boardcraft_client::EditClient,
    cx: &mut gpui_kit::App,
    run_id: String,
    path: String,
    name: String,
) -> boardcraft_ui::session::ItemImportFuture<bool> {
    let selected = cx.prompt_for_new_path(&download_directory(), Some(&name));
    let executor = cx.background_executor().clone();
    Box::pin(async move {
        let destination = selected
            .await
            .map_err(|_| boardcraft_client::EditError::Transport)?
            .map_err(|_| boardcraft_client::EditError::Transport)?;
        let Some(destination) = destination else {
            return Ok(false);
        };
        executor
            .spawn(async move {
                client
                    .save_account_entry(run_id, path, destination)
                    .map(|_| true)
            })
            .await
    })
}
