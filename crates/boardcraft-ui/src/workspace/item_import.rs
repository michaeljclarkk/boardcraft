use super::{Page, Workspace, WorkspaceEvent};
use crate::session::{FileDownload, FilePickFuture, SelectedFile, Session};
use boardcraft_client::{
    BoardColumn, ColumnKind, DirectoryUser, EditError, ITEM_IMPORT_SIZE_MESSAGE, ItemImportColumn,
    ItemImportConfig, ItemImportDuplicates, ItemImportError, ItemImportPerson, ItemImportPreview,
    ItemImportRecord, ItemImportState, MAXIMUM_ITEM_IMPORT_BYTES,
};
use gpui_kit::{
    App, AppContext, Context, Div, ElementId, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    TestSupportExt, WeakEntity, Window,
    assets::IconName,
    base::Disableable,
    component::{
        ActiveTheme, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogTitle,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        radio::Radio,
    },
    div, point,
    prelude::FluentBuilder,
    px, rems,
};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, collections::HashSet, future::Future, rc::Rc};
use uuid::Uuid;

fn account_import_available(touch: bool, owner: bool) -> bool {
    !touch && owner
}

const NO_ITEM_COLUMN: u32 = u32::MAX;
const STEPS: [(Step, &str); 3] = [
    (Step::Upload, "Upload"),
    (Step::Map, "Map columns"),
    (Step::Matches, "Handle matches"),
];

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Step {
    Upload,
    Map,
    Matches,
}

#[derive(Serialize, Deserialize)]
struct ImportDraft {
    id: Uuid,
    #[serde(default)]
    new_board_name: Option<String>,
    step: Step,
    configuration: Option<ItemImportConfig>,
}

struct ImportBoard {
    id: Uuid,
    revision: i64,
    groups: Vec<(String, String)>,
    columns: Vec<BoardColumn>,
}

pub(super) struct ItemImportDialog {
    view: Entity<ItemImport>,
    open: bool,
}

impl ItemImportDialog {
    pub(super) fn is_busy(&self, cx: &App) -> bool {
        self.open && self.view.read(cx).is_busy()
    }

    fn close(&mut self, w: &mut Window, cx: &mut App) {
        self.open = false;
        w.close_dialog(cx);
    }
}

struct ItemImport {
    owner: WeakEntity<Workspace>,
    binding: Session,
    board: ImportBoard,
    touch: bool,
    key: String,
    step: Step,
    record: Option<ItemImportRecord>,
    preview: Option<ItemImportPreview>,
    configuration: Option<ItemImportConfig>,
    recent: Vec<ItemImportRecord>,
    recent_open: bool,
    recent_failed: bool,
    users: Vec<DirectoryUser>,
    users_failed: bool,
    upload: Option<(Uuid, SelectedFile)>,
    resume_retry: Option<Uuid>,
    paste_open: bool,
    paste: Entity<TextareaState>,
    account_open: bool,
    account_catalog: Option<boardcraft_client::AccountImportCatalog>,
    account_details_target: Option<(String, bool)>,
    account_details_search: Entity<InputState>,
    account_details_offset: i32,
    account_details: Option<boardcraft_client::AccountImportDetails>,
    account_details_load: Option<gpui_kit::Task<()>>,
    account_details_error: bool,
    account_details_expanded: HashSet<usize>,
    account_catalog_load: Option<gpui_kit::Task<()>>,
    account_file: Option<SelectedFile>,
    account_upload_cancel: Option<Rc<Cell<bool>>>,
    account_upload_progress: String,
    account_zip: Entity<InputState>,
    account_domain: Entity<InputState>,
    account_poll: Option<gpui_kit::Task<()>>,
    account_progress: String,
    cancelling_account: bool,
    account_paused: bool,
    changing_pause: bool,
    new_board: bool,
    board_name: Entity<InputState>,
    skip_existing: bool,
    account_result: Option<String>,
    header_row: Entity<InputState>,
    layout_sheet: Option<String>,
    layout_open: bool,
    scroll: ScrollHandle,
    busy: Option<&'static str>,
    error: Option<String>,
    stored: Option<String>,
    wanted: Option<String>,
    storing: bool,
    storage_failed: bool,
}

fn supports(kind: ColumnKind) -> bool {
    matches!(
        kind,
        ColumnKind::Text
            | ColumnKind::ExtractInfo
            | ColumnKind::Status
            | ColumnKind::People
            | ColumnKind::Date
            | ColumnKind::Checkbox
            | ColumnKind::Number
    )
}

impl Workspace {
    pub(super) fn open_item_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.page, Page::Board)
            || self.item_import.as_ref().is_some_and(|dialog| dialog.open)
        {
            return;
        }
        let Some(destination) = self.destination else {
            return;
        };
        let Some((source, columns)) = self
            .table
            .as_ref()
            .and_then(|table| table.read(cx).item_import_source())
        else {
            return;
        };
        let board = ImportBoard {
            id: destination.board_id,
            revision: source.revision(),
            groups: source
                .groups()
                .iter()
                .map(|group| (group.id().to_owned(), group.name().to_owned()))
                .collect(),
            columns: columns
                .columns
                .iter()
                .chain(&columns.hidden_columns)
                .filter(|column| supports(column.kind))
                .cloned()
                .collect(),
        };
        let key = format!("item-import:{}:{}", columns.actor_id, board.id);
        let ownership = cx.weak_entity();
        let touch = self.presentation.is_touch();
        let safe_top = self.safe_top;
        let retained = self
            .item_import
            .take()
            .filter(|dialog| dialog.view.read(cx).key == key);
        let view = if let Some(retained) = retained {
            retained.view.update(cx, |view, _| view.board = board);
            retained.view
        } else {
            cx.new(|cx| {
                ItemImport::new(
                    ownership.clone(),
                    self.session.clone(),
                    board,
                    key,
                    touch,
                    w,
                    cx,
                )
            })
        };
        self.item_import = Some(ItemImportDialog {
            view: view.clone(),
            open: true,
        });
        w.open_dialog(cx, move |dialog, w, cx| {
            let busy = view.read(cx).is_busy();
            let viewport = w.viewport_size();
            let rem = w.rem_size();
            let close_owner = ownership.clone();
            let content = view.clone();
            let cancel = view.clone();
            let close_view = view.clone();
            let dialog = dialog
                .width(viewport.width - rem * if touch { 1. } else { 4. })
                .h(if touch {
                    (viewport.height - safe_top - rem * 8.5).max(rems(14.).to_pixels(rem))
                } else {
                    (viewport.height - rem * 4.).max(rems(14.).to_pixels(rem))
                })
                .pt_0()
                .pb_0()
                .keyboard(!busy)
                .overlay_closable(!busy)
                .close_button(!busy)
                .on_ok(|_, _, _| false)
                .on_cancel(move |_, _, cx| !cancel.read(cx).is_busy())
                .content(move |body, _, _| body.min_h_0().px_0().child(content.clone()))
                .on_close(move |_, _, cx| {
                    let _ = close_owner.update(cx, |owner, cx| {
                        if let Some(dialog) = owner
                            .item_import
                            .as_mut()
                            .filter(|dialog| dialog.view == close_view)
                        {
                            dialog.open = false;
                            cx.notify();
                        }
                    });
                });
            if touch {
                dialog.margin_top(safe_top + rem * 6.4)
            } else {
                dialog.centered()
            }
        });
        cx.notify();
    }

    pub(super) fn dismiss_item_import(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(dialog) = self.item_import.as_mut().filter(|dialog| dialog.open) else {
            return false;
        };
        if !dialog.is_busy(cx) {
            dialog.close(w, cx);
            cx.notify();
        }
        true
    }
}

impl ItemImport {
    fn new(
        owner: WeakEntity<Workspace>,
        binding: Session,
        board: ImportBoard,
        key: String,
        touch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let paste = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(7, 7)
                .placeholder("Task,Category\nEmail Setup,Accounts")
        });
        let header_row = cx.new(|cx| InputState::new(w, cx).default_value("1"));
        let account_zip = cx.new(|cx| InputState::new(w, cx).placeholder("export.zip"));
        let account_details_search = cx.new(|cx| InputState::new(w, cx).placeholder("Search"));
        cx.subscribe_in(&account_details_search, w, |view, _, event, w, cx| {
            if matches!(event, InputEvent::Change) && view.account_details_target.is_some() {
                view.account_details_offset = 0;
                view.load_account_details(w, cx);
            }
        })
        .detach();
        let account_domain = cx.new(|cx| InputState::new(w, cx).placeholder("your-team"));
        let board_name = cx.new(|cx| InputState::new(w, cx).placeholder("Board name"));
        cx.subscribe_in(&board_name, w, |view, _, event, w, cx| {
            if view.new_board && matches!(event, InputEvent::Change) {
                view.retain(w, cx);
            }
        })
        .detach();
        for input in [&account_zip, &account_domain] {
            cx.subscribe(input, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.account_result = None;
                    if view.account_open {
                        view.error = None;
                    }
                    cx.notify();
                }
            })
            .detach();
        }
        cx.subscribe(&paste, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let mut view = Self {
            owner,
            binding,
            board,
            touch,
            key,
            paste,
            account_open: false,
            account_catalog: None,
            account_details_target: None,
            account_details_search,
            account_details_offset: 0,
            account_details: None,
            account_details_load: None,
            account_details_error: false,
            account_details_expanded: HashSet::new(),
            account_catalog_load: None,
            account_file: None,
            account_upload_cancel: None,
            account_upload_progress: String::new(),
            account_zip,
            account_domain,
            account_poll: None,
            account_progress: String::new(),
            cancelling_account: false,
            account_paused: false,
            changing_pause: false,
            new_board: false,
            board_name,
            skip_existing: false,
            account_result: None,
            header_row,
            layout_sheet: None,
            step: Step::Upload,
            record: None,
            preview: None,
            configuration: None,
            recent: Vec::new(),
            recent_open: false,
            recent_failed: false,
            users: Vec::new(),
            users_failed: false,
            upload: None,
            resume_retry: None,
            paste_open: false,
            layout_open: false,
            scroll: ScrollHandle::new(),
            busy: None,
            error: None,
            stored: None,
            wanted: None,
            storing: false,
            storage_failed: false,
        };
        view.load_recent(true, w, cx);
        if view
            .board
            .columns
            .iter()
            .any(|column| column.kind == ColumnKind::People)
        {
            view.load_people(w, cx);
        }
        view
    }

    pub(super) fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    fn load_recent(&mut self, restore: bool, w: &mut Window, cx: &mut Context<Self>) {
        let (binding, board, key) = (self.binding.clone(), self.board.id, self.key.clone());
        self.busy = Some("Loading imports");
        cx.spawn_in(w, async move |view, cx| {
            let retained = async {
                if restore {
                    binding.read_label_draft(key).await
                } else {
                    Ok(None)
                }
            };
            let (recent, retained) = futures::join!(binding.recent_item_imports(board), retained);
            let _ = view.update_in(cx, |view, w, cx| {
                view.busy = None;
                view.recent_failed = recent.is_err();
                match recent {
                    Ok(recent) => view.recent = recent,
                    Err(ItemImportError::Request(EditError::SessionRejected)) => {
                        view.reject(EditError::SessionRejected.into(), cx);
                    }
                    Err(_) => {}
                }
                if restore {
                    match retained {
                        Ok(raw) => {
                            let draft = raw
                                .as_deref()
                                .and_then(|raw| serde_json::from_str::<ImportDraft>(raw).ok());
                            view.stored = raw;
                            view.wanted = view.stored.clone();
                            if let Some(draft) = draft {
                                view.load_import(draft.id, Some(draft), w, cx);
                            }
                        }
                        Err(()) => view.storage_failed = true,
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_people(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let binding = self.binding.clone();
        let executor = cx.background_executor().clone();
        cx.spawn_in(w, async move |view, cx| {
            let users = crate::session::list_users(&binding, "", &executor).await;
            let _ = view.update(cx, |view, cx| {
                view.users_failed = users.is_err();
                match users {
                    Ok(users) => {
                        view.users = users.into_iter().filter(|user| user.active).collect()
                    }
                    Err(EditError::SessionRejected) => {
                        view.reject(EditError::SessionRejected.into(), cx)
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn request<T: 'static>(
        &mut self,
        label: &'static str,
        task: impl Future<Output = Result<T, ItemImportError>> + 'static,
        accept: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        self.busy = Some(label);
        self.error = None;
        cx.spawn_in(w, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.busy = None;
                let finished_account = view.account_poll.take().is_some();
                match result {
                    Ok(result) => accept(view, result, w, cx),
                    Err(error) => view.reject(error, cx),
                }
                if finished_account {
                    view.refresh_account_catalog(w, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reject(&mut self, error: ItemImportError, cx: &mut Context<Self>) {
        self.error = Some(match error {
            ItemImportError::Conflict(message) | ItemImportError::Rejected(message) => message,
            ItemImportError::Request(EditError::SessionRejected) => {
                let _ = self
                    .owner
                    .update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                "Sign in again to continue this import.".into()
            }
            ItemImportError::Request(EditError::PermissionDenied) if self.account_open => {
                "Only account owners can import an account export.".into()
            }
            ItemImportError::Request(EditError::Missing) if self.account_open => {
                "Check the ZIP filename in the server inbox and try again.".into()
            }
            ItemImportError::Request(EditError::PermissionDenied) => {
                "Only board owners can import items.".into()
            }
            ItemImportError::Request(EditError::Missing) => {
                "This import is no longer available.".into()
            }
            ItemImportError::Request(_) => "Could not finish this import. Try again.".into(),
        });
    }

    fn load_import(
        &mut self,
        id: Uuid,
        draft: Option<ImportDraft>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        let (header_row, sheet) = draft
            .as_ref()
            .and_then(|draft| draft.configuration.as_ref())
            .or_else(|| {
                self.recent
                    .iter()
                    .find(|record| record.id == id)
                    .and_then(|record| record.configuration.as_ref())
            })
            .map_or((1, None), |config| {
                (config.header_row, config.sheet.clone())
            });
        let binding = self.binding.clone();
        let board = self.board.id;
        self.resume_retry = Some(id);
        self.request(
            "Loading import",
            binding.read_item_import_sheet(board, id, header_row, sheet),
            move |view, accepted, w, cx| {
                view.resume_retry = None;
                view.accept_loaded(accepted, draft, w, cx);
            },
            w,
            cx,
        );
    }

    fn accept_loaded(
        &mut self,
        mut record: ItemImportRecord,
        draft: Option<ImportDraft>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = draft
            .as_ref()
            .and_then(|draft| draft.new_board_name.clone());
        self.new_board = name.is_some();
        let name = name.unwrap_or_else(|| {
            record
                .file_name
                .rsplit_once('.')
                .map_or(record.file_name.as_str(), |(base, _)| base)
                .to_owned()
        });
        self.board_name
            .update(cx, |input, cx| input.set_value(name, w, cx));
        if record.receipt.is_some() {
            let recovered_submission = draft.is_some_and(|draft| draft.configuration.is_some());
            self.accept_result(record, recovered_submission, w, cx);
            return;
        }
        let Some(preview) = record.preview.take() else {
            self.error = record
                .error
                .take()
                .or_else(|| Some("Could not read the spreadsheet preview.".into()));
            return;
        };
        if preview.total_rows == 0 {
            self.error = Some(
                "Import failed – your file has column headers but no data rows to import.".into(),
            );
            return;
        }
        let step = if draft
            .as_ref()
            .is_some_and(|draft| draft.step == Step::Matches)
        {
            Step::Matches
        } else {
            Step::Map
        };
        let restored = draft
            .and_then(|draft| draft.configuration)
            .or_else(|| record.configuration.clone())
            .filter(|config| {
                config.header_row == preview.header_row
                    && config.sheet == preview.sheet
                    && config.columns.len() == preview.headers.len()
            });
        self.configuration = Some(restored.unwrap_or_else(|| self.initial_mapping(&preview)));
        self.layout_sheet = preview.sheet.clone();
        self.header_row.update(cx, |input, cx| {
            input.set_value(preview.header_row.to_string(), w, cx)
        });
        self.preview = Some(preview);
        self.record = Some(record);
        self.upload = None;
        self.change_step(step);
        self.retain(w, cx);
    }

    fn pick(&mut self, selected: FilePickFuture, w: &mut Window, cx: &mut Context<Self>) {
        self.request(
            "Choosing a spreadsheet",
            async { selected.await.map_err(ItemImportError::Rejected) },
            |view, files, w, cx| {
                if let Some(file) = files.and_then(|files| files.into_iter().next()) {
                    view.select_file(file, w, cx);
                }
            },
            w,
            cx,
        );
    }

    fn select_file(&mut self, file: SelectedFile, w: &mut Window, cx: &mut Context<Self>) {
        self.upload = Some((Uuid::new_v4(), file));
        self.upload_selected(w, cx);
    }

    fn upload_selected(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((id, file)) = self.upload.clone() else {
            return;
        };
        if !file.name().rsplit_once('.').is_some_and(|(_, extension)| {
            ["csv", "xlsx", "tsv"]
                .iter()
                .any(|supported| extension.eq_ignore_ascii_case(supported))
        }) {
            self.error = Some("Choose a CSV, XLSX or TSV spreadsheet.".into());
            cx.notify();
            return;
        }
        if file.size() == 0 || file.size() > MAXIMUM_ITEM_IMPORT_BYTES {
            self.error = Some(ITEM_IMPORT_SIZE_MESSAGE.into());
            cx.notify();
            return;
        }
        let (binding, board) = (self.binding.clone(), self.board.id);
        self.request(
            "Uploading file",
            async move {
                let bytes = file
                    .read_with_limit(MAXIMUM_ITEM_IMPORT_BYTES)
                    .await
                    .map_err(ItemImportError::Rejected)?;
                let accepted = binding
                    .upload_item_import(board, id, file.name().to_owned(), bytes)
                    .await?;
                if accepted.preview.is_some() || accepted.receipt.is_some() {
                    return Ok(accepted);
                }
                binding.read_item_import_sheet(board, id, 1, None).await
            },
            |view, accepted, w, cx| view.accept_loaded(accepted, None, w, cx),
            w,
            cx,
        );
    }

    fn paste_csv(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let value = self.paste.read(cx).value();
        if value.trim().is_empty() {
            return;
        }
        let bytes = value.as_bytes().to_vec();
        let size = bytes.len() as u64;
        let bytes = Rc::new(bytes);
        self.select_file(
            SelectedFile::new("pasted-items.csv".into(), size, move || {
                let bytes = bytes.clone();
                Box::pin(async move { Ok(bytes.as_ref().clone()) })
            }),
            w,
            cx,
        );
    }

    fn initial_mapping(&self, preview: &ItemImportPreview) -> ItemImportConfig {
        let mut used = HashSet::new();
        ItemImportConfig {
            board_revision: if self.new_board {
                0
            } else {
                self.board.revision
            },
            group_id: None,
            header_row: preview.header_row,
            sheet: preview.sheet.clone(),
            item_name_index: NO_ITEM_COLUMN,
            duplicates: ItemImportDuplicates::Add,
            match_column_id: if self.new_board {
                "$name".into()
            } else {
                String::new()
            },
            columns: preview
                .headers
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let normalized = name.trim().to_lowercase();
                    let column_id = self
                        .board
                        .columns
                        .iter()
                        .find(|column| {
                            !self.new_board
                                && column.title.trim().to_lowercase() == normalized
                                && !used.contains(&column.id)
                        })
                        .map(|column| column.id);
                    if let Some(id) = column_id {
                        used.insert(id);
                    }
                    ItemImportColumn {
                        source_index: index as u32,
                        column_id,
                        create_column: self.new_board,
                        date_format: "iso".into(),
                        number_format: "dot".into(),
                        people: Vec::new(),
                    }
                })
                .collect(),
        }
    }

    fn apply_layout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(record) = &self.record else {
            return;
        };
        let Ok(header_row) = self.header_row.read(cx).value().trim().parse::<u32>() else {
            self.error = Some("Enter a valid header row.".into());
            cx.notify();
            return;
        };
        let (binding, board, id) = (self.binding.clone(), self.board.id, record.id);
        self.request(
            "Reading layout",
            binding.read_item_import_sheet(board, id, header_row, self.layout_sheet.clone()),
            |view, mut accepted, w, cx| {
                if let Some(preview) = accepted
                    .preview
                    .take()
                    .filter(|preview| preview.total_rows > 0)
                {
                    view.configuration = Some(view.initial_mapping(&preview));
                    view.layout_sheet = preview.sheet.clone();
                    view.preview = Some(preview);
                    view.record = Some(accepted);
                    view.retain(w, cx);
                } else {
                    view.error = Some(
                        "Import failed – your file has column headers but no data rows to import."
                            .into(),
                    );
                }
            },
            w,
            cx,
        );
    }

    fn change_step(&mut self, step: Step) {
        self.step = step;
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    fn change_configuration(
        &mut self,
        change: impl FnOnce(&mut ItemImportConfig),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        if let Some(config) = &mut self.configuration {
            change(config);
            self.error = None;
            self.retain(w, cx);
        }
    }

    fn advance(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.change_step(Step::Matches);
        self.retain(w, cx);
    }

    fn previous(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            Step::Matches => {
                self.change_step(Step::Map);
                self.retain(w, cx);
            }
            Step::Map => self.start_new(w, cx),
            Step::Upload => {}
        }
    }

    fn start_new(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.record = None;
        self.preview = None;
        self.configuration = None;
        self.upload = None;
        self.resume_retry = None;
        self.error = None;
        self.layout_open = false;
        self.layout_sheet = None;
        self.new_board = false;
        self.paste_open = false;
        self.paste
            .update(cx, |input, cx| input.set_value("", w, cx));
        self.change_step(Step::Upload);
        self.retain(w, cx);
    }

    fn finish(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(record), Some(mut config)) = (&self.record, self.configuration.clone()) else {
            return;
        };
        if config.item_name_index == NO_ITEM_COLUMN
            || (config.duplicates != ItemImportDuplicates::Add && config.match_column_id.is_empty())
        {
            return;
        }
        let new_board_name = self
            .new_board
            .then(|| self.board_name.read(cx).value().trim().to_owned());
        if self.new_board
            && !self
                .owner
                .upgrade()
                .is_some_and(|owner| owner.read(cx).is_owner())
        {
            self.error = Some("Only account owners can import into a new board.".into());
            cx.notify();
            return;
        }
        if !self.new_board
            && let Some(revision) = self.owner.upgrade().and_then(|owner| {
                let table = owner.read(cx).table.as_ref()?.read(cx);
                let (read, _) = table.item_import_source()?;
                Some(read.revision())
            })
        {
            config.board_revision = revision;
        }
        let (binding, board, id) = (self.binding.clone(), self.board.id, record.id);
        self.request(
            "Importing items",
            async move {
                let current = binding
                    .read_item_import_sheet(board, id, config.header_row, config.sheet.clone())
                    .await?;
                if current.state == ItemImportState::Completed {
                    return Ok(current);
                }
                let reviewed = binding
                    .validate_item_import(board, id, current.revision, config, new_board_name)
                    .await?;
                if reviewed.state != ItemImportState::Ready {
                    return Ok(reviewed);
                }
                binding
                    .apply_item_import(board, id, reviewed.revision)
                    .await
            },
            |view, accepted, w, cx| {
                if accepted.state == ItemImportState::Completed {
                    view.accept_result(accepted, true, w, cx);
                } else {
                    view.error = accepted.error.clone().or_else(|| {
                        matches!(
                            accepted.state,
                            ItemImportState::Queued | ItemImportState::Running
                        )
                        .then(|| {
                            "The import is still being processed. It will finish automatically."
                                .into()
                        })
                    });
                    view.record = Some(accepted);
                    view.change_step(Step::Map);
                    view.retain(w, cx);
                }
            },
            w,
            cx,
        );
    }

    fn accept_result(
        &mut self,
        mut record: ItemImportRecord,
        refresh_board: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let updated_item = record
            .receipt
            .as_ref()
            .and_then(|receipt| receipt.updated_item);
        record.preview = None;
        self.recent.retain(|entry| entry.id != record.id);
        self.recent.insert(0, record.clone());
        self.record = Some(record);
        self.upload = None;
        self.change_step(Step::Matches);
        self.retain(w, cx);
        if self.new_board {
            let _ = self
                .owner
                .update(cx, |owner, cx| owner.load_home(false, cx));
        } else if refresh_board {
            let _ = self.owner.update(cx, |owner, cx| {
                if owner.displayed_board() != Some(self.board.id) {
                    return;
                }
                if let Some((table, item)) = owner.table.as_ref().zip(updated_item) {
                    table.update(cx, |table, cx| table.refresh_imported_item(item, w, cx));
                } else {
                    owner.refresh(w, cx);
                }
            });
        }
    }

    fn retain(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.wanted = self.record.as_ref().and_then(|record| {
            serde_json::to_string(&ImportDraft {
                id: record.id,
                new_board_name: self
                    .new_board
                    .then(|| self.board_name.read(cx).value().to_string()),
                step: self.step,
                configuration: if record.receipt.is_some() {
                    None
                } else {
                    self.configuration.clone()
                },
            })
            .ok()
        });
        self.flush(w, cx);
        cx.notify();
    }

    fn flush(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.storing || self.storage_failed || self.wanted == self.stored {
            return;
        }
        self.storing = true;
        let (binding, key, expected, wanted) = (
            self.binding.clone(),
            self.key.clone(),
            self.stored.clone(),
            self.wanted.clone(),
        );
        let keep = cx.entity();
        cx.spawn_in(w, async move |view, cx| {
            let saved = binding
                .update_label_draft(key, expected, wanted.clone())
                .await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.storing = false;
                if saved == Ok(true) {
                    view.stored = wanted;
                    view.flush(w, cx);
                } else {
                    view.storage_failed = true;
                }
                cx.notify();
            });
            drop(keep);
        })
        .detach();
    }

    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let current = cx.entity();
        let _ = self.owner.update(cx, |owner, cx| {
            if let Some(dialog) = owner
                .item_import
                .as_mut()
                .filter(|dialog| dialog.open && dialog.view == current)
            {
                dialog.close(w, cx);
                cx.notify();
            }
        });
    }
}

impl ItemImport {
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn choices<T: Clone + PartialEq + 'static>(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        current: T,
        choices: Vec<(T, String)>,
        disabled: bool,
        change: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let label = label.into();
        let caption = choices
            .iter()
            .find(|(value, _)| value == &current)
            .map_or_else(|| label.to_string(), |(_, title)| title.clone());
        let owner = cx.weak_entity();
        let change = Rc::new(change);
        Button::new(id)
            .outline()
            .justify_start()
            .w_full()
            .label(caption)
            .accessibility_label(label)
            .icon(IconName::ChevronDown)
            .disabled(disabled || self.is_busy())
            .dropdown_menu(move |menu, _, _| {
                choices
                    .iter()
                    .fold(menu.scrollable(true), |menu, (value, title)| {
                        let selected = value == &current;
                        let value = value.clone();
                        let owner = owner.clone();
                        let change = change.clone();
                        menu.item(
                            PopupMenuItem::new(title.clone())
                                .checked(selected)
                                .on_click(move |_, w, cx| {
                                    let _ = owner
                                        .update(cx, |view, cx| change(view, value.clone(), w, cx));
                                }),
                        )
                    })
            })
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let step = STEPS
            .iter()
            .position(|(step, _)| *step == self.step)
            .unwrap_or(0);
        let steps = div()
            .id("item-import-steps")
            .role(Role::List)
            .aria_label("Import steps")
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .when(self.touch, |row| row.gap_2().text_xs())
            .when(!self.touch, |row| row.gap_5().text_sm())
            .children(STEPS.iter().enumerate().map(|(index, (_, title))| {
                let active = index == step;
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .when(self.touch, |number| number.size_5())
                            .when(!self.touch, |number| number.size_7())
                            .border_color(if active { theme.primary } else { theme.border })
                            .when(active, |number| {
                                number
                                    .bg(theme.primary)
                                    .text_color(theme.primary_foreground)
                            })
                            .child(if index < step {
                                "✓".into()
                            } else {
                                (index + 1).to_string()
                            }),
                    )
                    .child(*title)
            }));
        let back = self.step != Step::Upload && !self.complete();
        div()
            .flex()
            .flex_shrink_0()
            .px_4()
            .py_3()
            .pr_10()
            .when(self.touch, |row| row.flex_col().gap_3())
            .when(!self.touch, |row| row.items_center().gap_4())
            .child(if back {
                Button::new("item-import-back")
                    .label("Back")
                    .icon(IconName::ChevronLeft)
                    .ghost()
                    .disabled(self.is_busy())
                    .on_click(cx.listener(|view, _, w, cx| view.previous(w, cx)))
                    .into_any_element()
            } else {
                DialogTitle::new().child("Import file").into_any_element()
            })
            .child(div().flex_1().min_w_0().child(steps))
    }

    fn import_account(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        if !self
            .owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).is_owner())
        {
            self.error = Some("Only account owners can import an account export.".into());
            cx.notify();
            return;
        }
        let file = self.account_zip.read(cx).value().trim().to_owned();
        let domain = self.account_domain.read(cx).value().trim().to_owned();
        self.watch_account(false, None, w, cx);
        self.request(
            "Importing Monday account export",
            self.binding
                .import_monday_account(file, domain, self.skip_existing),
            |view, message, _, cx| {
                view.account_result = Some(message);
                let _ = view
                    .owner
                    .update(cx, |owner, cx| owner.load_home(false, cx));
            },
            w,
            cx,
        );
    }

    fn watch_account(
        &mut self,
        cancel: bool,
        paused: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if (cancel || paused.is_some()) && (self.account_poll.is_none() || self.cancelling_account)
        {
            return;
        }
        if !cancel && paused.is_none() {
            self.account_paused = false;
        }
        self.changing_pause = paused.is_some();
        self.cancelling_account = cancel;
        self.account_progress.clear();
        let binding = self.binding.clone();
        self.account_poll = Some(cx.spawn_in(w, async move |view, cx| {
            let mut send_cancel = cancel;
            let mut pause = paused;
            loop {
                if !send_cancel && pause.is_none() {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                }
                let result = binding.monday_account_progress(send_cancel, pause).await;
                if view
                    .update_in(cx, |view, _, cx| {
                        view.changing_pause = false;
                        match result {
                            Ok(message) if !message.is_empty() => {
                                view.account_paused = message.starts_with("Paused");
                                view.account_progress = message;
                            }
                            _ if pause.is_some() => {
                                view.account_progress =
                                    "Could not change import progress. Try again.".into();
                            }
                            _ if send_cancel => {
                                view.cancelling_account = false;
                                view.account_progress =
                                    "Could not confirm cancellation. Try again.".into();
                            }
                            Err(_) => {
                                view.account_progress = "Progress unavailable. Retrying…".into()
                            }
                            _ => {}
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                send_cancel = false;
                pause = None;
            }
        }));
        cx.notify();
    }

    fn apply_account_catalog(
        &mut self,
        catalog: boardcraft_client::AccountImportCatalog,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.account_zip.read(cx).value().to_string();
        if !current.is_empty() && !catalog.files.contains(&current) {
            self.account_zip
                .update(cx, |input, cx| input.set_value("", w, cx));
        }
        self.account_catalog = Some(catalog);
    }

    fn refresh_account_catalog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let task = self.binding.monday_account_catalog();
        // Supersede any read started before the upload or import finished.
        self.account_catalog_load = Some(cx.spawn_in(w, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.account_catalog_load = None;
                match result {
                    Ok(catalog) => view.apply_account_catalog(catalog, w, cx),
                    Err(error) => view.reject(error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_account_details(
        &mut self,
        id: String,
        team: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.account_details_target.as_ref() == Some(&(id.clone(), team)) {
            self.account_details_target = None;
            self.account_details_load = None;
        } else {
            self.account_details_target = Some((id, team));
            self.account_details_offset = 0;
            self.account_details_search
                .update(cx, |input, cx| input.set_value("", w, cx));
            self.load_account_details(w, cx);
        }
        cx.notify();
    }

    fn load_account_details(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((id, team)) = self.account_details_target.clone() else {
            return;
        };
        self.account_details = None;
        self.account_details_error = false;
        self.account_details_expanded.clear();
        let binding = self.binding.clone();
        let search = self.account_details_search.read(cx).value().to_string();
        let offset = self.account_details_offset;
        self.account_details_load = Some(cx.spawn_in(w, async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(180))
                .await;
            let result = binding
                .monday_account_details(id, team, search, offset)
                .await;
            let _ = view.update_in(cx, |view, _, cx| {
                view.account_details_load = None;
                match result {
                    Ok(details) => view.account_details = Some(details),
                    Err(_) => view.account_details_error = true,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn account_details_view(&self, team: bool, cx: &mut Context<Self>) -> Div {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(if team {
                "Find a member by name or email"
            } else {
                "Find an exported file"
            })
            .child(
                Input::new(&self.account_details_search)
                    .id("account-details-search")
                    .aria_label(if team {
                        "Find a member by name or email"
                    } else {
                        "Find an exported file"
                    }),
            );
        if self.account_details_error {
            body = body
                .child(
                    div()
                        .id("account-details-error")
                        .role(Role::Alert)
                        .child("Could not load the list."),
                )
                .child(
                    Button::new("account-details-retry")
                        .label(if team {
                            "Retry team list"
                        } else {
                            "Retry file list"
                        })
                        .on_click(cx.listener(|view, _, w, cx| view.load_account_details(w, cx))),
                );
        } else if let Some(details) = &self.account_details {
            if details.rows.is_empty() {
                body = body.child(if !team {
                    "No matching files."
                } else if self.account_details_search.read(cx).value().is_empty() {
                    "The export contains no team members."
                } else {
                    "No matching team members."
                });
            }
            for (index, row) in details.rows.iter().enumerate() {
                let mut entry = div().flex().flex_col().gap_1();
                if team {
                    let expanded = self.account_details_expanded.contains(&index);
                    entry = entry.child(
                        Button::new(("account-detail-member", index))
                            .label(format!("{} {}", row.title, row.subtitle))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if !view.account_details_expanded.remove(&index) {
                                    view.account_details_expanded.insert(index);
                                }
                                cx.notify();
                            })),
                    );
                    if expanded {
                        entry = entry
                            .children(row.fields.iter().cloned().map(|field| div().child(field)));
                    }
                } else {
                    let path = row.title.clone();
                    let run_id = self
                        .account_details_target
                        .as_ref()
                        .map(|(id, _)| id.clone())
                        .unwrap_or_default();
                    entry = entry
                        .child(
                            Button::new(("account-detail-file", index))
                                .label(path.clone())
                                .disabled(self.is_busy())
                                .on_click(cx.listener(move |view, _, w, cx| {
                                    view.download_account_file(run_id.clone(), path.clone(), w, cx)
                                })),
                        )
                        .child(row.subtitle.clone());
                }
                body = body.child(entry);
            }
            let more = details.more;
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("account-details-previous")
                            .label(if team {
                                "Previous members"
                            } else {
                                "Previous files"
                            })
                            .disabled(self.account_details_offset == 0)
                            .on_click(cx.listener(|view, _, w, cx| {
                                view.account_details_offset =
                                    (view.account_details_offset - 100).max(0);
                                view.load_account_details(w, cx);
                            })),
                    )
                    .child(
                        Button::new("account-details-next")
                            .label(if team { "Next members" } else { "Next files" })
                            .disabled(!more)
                            .on_click(cx.listener(|view, _, w, cx| {
                                view.account_details_offset += 100;
                                view.load_account_details(w, cx);
                            })),
                    ),
            );
        } else {
            body = body.child(
                div()
                    .id("account-details-loading")
                    .role(Role::Status)
                    .child(if team {
                        "Loading team members…"
                    } else {
                        "Loading files…"
                    }),
            );
        }
        body
    }

    fn pick_account_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let selected = self.binding.pick_account_zip(cx);
        self.request(
            "Choosing an account export",
            async { selected.await.map_err(ItemImportError::Rejected) },
            |view, files, _, cx| {
                if let Some(file) = files.and_then(|files| files.into_iter().next()) {
                    if !file.name().to_ascii_lowercase().ends_with(".zip")
                        || file.size() == 0
                        || file.size() > 128 * 1024 * 1024 * 1024
                    {
                        view.error =
                            Some("Choose a non-empty ZIP file no larger than 128 GiB.".into());
                    } else {
                        view.account_file = Some(file);
                    }
                    cx.notify();
                }
            },
            w,
            cx,
        );
    }

    fn upload_account_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.account_file.clone() else {
            return;
        };
        if self.is_busy() {
            return;
        }
        let id = Uuid::new_v4();
        let cancel = Rc::new(Cell::new(false));
        self.account_upload_cancel = Some(cancel.clone());
        self.busy = Some("Uploading ZIP");
        self.error = None;
        let binding = self.binding.clone();
        cx.spawn_in(w, async move |view, cx| {
            let total = file.size();
            let name = file.name().to_owned();
            let mut offset = 0;
            let result: Result<String, ItemImportError> = loop {
                if cancel.get() {
                    let _ = binding
                        .upload_monday_account_chunk(
                            id,
                            name.clone(),
                            offset,
                            total,
                            Vec::new(),
                            true,
                        )
                        .await;
                    break Err(ItemImportError::Rejected(
                        "Upload cancelled. Select Upload ZIP to retry.".into(),
                    ));
                }
                let len = ((total - offset).min(1024 * 1024)) as usize;
                let bytes = match file.read_range(offset, len).await {
                    Ok(bytes) if bytes.len() == len => bytes,
                    Ok(_) => {
                        break Err(ItemImportError::Rejected(
                            "Could not read the complete ZIP file.".into(),
                        ));
                    }
                    Err(error) => break Err(ItemImportError::Rejected(error)),
                };
                if cancel.get() {
                    continue;
                }
                match binding
                    .upload_monday_account_chunk(id, name.clone(), offset, total, bytes, false)
                    .await
                {
                    Ok(saved) => {
                        offset += len as u64;
                        let _ = view.update_in(cx, |view, _, cx| {
                            view.account_upload_progress =
                                format!("Uploading {}: {} / {} bytes", name, offset, total);
                            cx.notify();
                        });
                        if offset == total {
                            break if saved.is_empty() {
                                Err(ItemImportError::Rejected(
                                    "Upload did not return a filename.".into(),
                                ))
                            } else {
                                Ok(saved)
                            };
                        }
                    }
                    Err(error) => break Err(error),
                }
            };
            if result.is_err() && !cancel.get() {
                let _ = binding
                    .upload_monday_account_chunk(id, name.clone(), offset, total, Vec::new(), true)
                    .await;
            }
            let _ = view.update_in(cx, |view, w, cx| {
                view.busy = None;
                view.account_upload_cancel = None;
                view.account_upload_progress.clear();
                match result {
                    Ok(saved) => {
                        view.account_file = None;
                        view.account_zip
                            .update(cx, |input, cx| input.set_value(saved, w, cx));
                        view.refresh_account_catalog(w, cx);
                    }
                    Err(error) => view.reject(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn account_view(&self, cx: &mut Context<Self>) -> Div {
        let disabled = self.is_busy()
            || self.account_result.is_some()
            || self.account_zip.read(cx).value().trim().is_empty()
            || self.account_domain.read(cx).value().trim().is_empty();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xl().child("Import a Monday account export"))
            .child("Upload an account export ZIP from this device")
            .child(
                Button::new("account-import-choose")
                    .label(
                        self.account_file
                            .as_ref()
                            .map_or("Choose ZIP", |file| file.name()),
                    )
                    .disabled(self.is_busy())
                    .on_click(cx.listener(|view, _, w, cx| view.pick_account_file(w, cx))),
            )
            .child(
                Button::new("account-import-upload")
                    .label("Upload ZIP")
                    .disabled(self.is_busy() || self.account_file.is_none())
                    .on_click(cx.listener(|view, _, w, cx| view.upload_account_file(w, cx))),
            )
            .when(self.account_upload_cancel.is_some(), |section| {
                section
                    .child(
                        div()
                            .id("account-upload-status")
                            .role(Role::Status)
                            .child(self.account_upload_progress.clone()),
                    )
                    .child(
                        Button::new("account-upload-cancel")
                            .label("Cancel upload")
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(cancel) = &view.account_upload_cancel {
                                    cancel.set(true);
                                }
                                cx.notify();
                            })),
                    )
            })
            .child("Account export ZIP in the server inbox")
            .child({
                let files = self
                    .account_catalog
                    .as_ref()
                    .map(|catalog| catalog.files.clone())
                    .unwrap_or_default();
                let current = self.account_zip.read(cx).value().to_string();
                let owner = cx.weak_entity();
                Button::new("account-import-zip")
                    .label(if current.is_empty() {
                        "Choose an export".to_owned()
                    } else {
                        current
                    })
                    .disabled(self.is_busy() || files.is_empty())
                    .dropdown_menu(move |mut menu, _, _| {
                        for file in files.clone() {
                            let owner = owner.clone();
                            menu = menu.item(PopupMenuItem::new(file.clone()).on_click(
                                move |_, w, cx| {
                                    let file = file.clone();
                                    let _ = owner.update(cx, |view, cx| {
                                        view.account_zip
                                            .update(cx, |input, cx| input.set_value(file, w, cx))
                                    });
                                },
                            ));
                        }
                        menu
                    })
            })
            .child("Monday account subdomain")
            .child(
                Input::new(&self.account_domain)
                    .id("account-import-domain")
                    .aria_label("Monday account subdomain")
                    .disabled(self.is_busy()),
            )
            .child(
                div()
                    .text_sm()
                    .child("For your-team.monday.com, enter your-team."),
            )
            .child("If a board was already imported")
            .children(
                [
                    ("account-import-stop", "Stop for review", false),
                    (
                        "account-import-skip",
                        "Skip existing boards and keep local edits",
                        true,
                    ),
                ]
                .into_iter()
                .map(|(id, label, skip)| {
                    Radio::new(id)
                        .label(label)
                        .checked(self.skip_existing == skip)
                        .disabled(self.is_busy())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.skip_existing != skip {
                                view.skip_existing = skip;
                                view.account_result = None;
                                cx.notify();
                            }
                        }))
                }),
            )
            .child(
                Button::new("account-import-start")
                    .primary()
                    .label(if self.error.is_some() {
                        "Retry import"
                    } else {
                        "Import account export"
                    })
                    .disabled(disabled)
                    .on_click(cx.listener(|view, _, w, cx| view.import_account(w, cx))),
            )
            .when(self.account_poll.is_some(), |section| {
                section
                    .when(!self.account_progress.is_empty(), |section| {
                        section.child(
                            div()
                                .id("account-import-progress")
                                .role(Role::Status)
                                .child(self.account_progress.clone()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new("account-import-pause")
                                    .outline()
                                    .label(if self.account_paused {
                                        "Resume import"
                                    } else {
                                        "Pause import"
                                    })
                                    .disabled(self.changing_pause || self.cancelling_account)
                                    .on_click(cx.listener(|view, _, w, cx| {
                                        view.watch_account(false, Some(!view.account_paused), w, cx)
                                    })),
                            )
                            .child(
                                Button::new("account-import-cancel")
                                    .outline()
                                    .label(if self.cancelling_account {
                                        "Cancelling…"
                                    } else {
                                        "Cancel import"
                                    })
                                    .disabled(self.cancelling_account)
                                    .on_click(cx.listener(|view, _, w, cx| {
                                        view.watch_account(true, None, w, cx)
                                    })),
                            ),
                    )
            })
            .when_some(self.account_result.clone(), |section, message| {
                section.child(
                    div()
                        .id("account-import-result")
                        .role(Role::Status)
                        .child(message),
                )
            })
            .child(
                Button::new("account-import-refresh")
                    .label(if self.account_catalog_load.is_some() {
                        "Refreshing…"
                    } else {
                        "Refresh inbox and progress"
                    })
                    .disabled(self.is_busy() || self.account_catalog_load.is_some())
                    .on_click(cx.listener(|view, _, w, cx| view.refresh_account_catalog(w, cx))),
            )
            .children(
                self.account_catalog
                    .as_ref()
                    .into_iter()
                    .flat_map(|catalog| catalog.imports.iter())
                    .enumerate()
                    .map(|(index, run)| {
                        let run_id = run.id.clone();
                        let open_files =
                            self.account_details_target.as_ref() == Some(&(run_id.clone(), false));
                        let open_team =
                            self.account_details_target.as_ref() == Some(&(run_id.clone(), true));
                        let files_id = run_id.clone();
                        let team_id = run_id.clone();
                        let file = run.file_name.clone();
                        let domain = run.subdomain.clone();
                        let available = self
                            .account_catalog
                            .as_ref()
                            .is_some_and(|catalog| catalog.files.contains(&file));
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(file.clone()))
                            .child(
                                div()
                                    .id(format!("account-run-status-{index}"))
                                    .role(Role::Status)
                                    .child(format!(
                                        "{} · {} · {}",
                                        run.state, run.subdomain, run.created_at
                                    )),
                            )
                            .when(!run.message.is_empty(), |row| {
                                row.child(run.message.clone())
                            })
                            .when(run.state.eq_ignore_ascii_case("completed"), |row| {
                                row.child(
                                    Button::new(("account-run-files", index))
                                        .label(if open_files {
                                            "Hide files"
                                        } else {
                                            "Browse exported files"
                                        })
                                        .on_click(cx.listener(move |view, _, w, cx| {
                                            view.toggle_account_details(
                                                files_id.clone(),
                                                false,
                                                w,
                                                cx,
                                            )
                                        })),
                                )
                                .child(
                                    Button::new(("account-run-team", index))
                                        .label(if open_team {
                                            "Hide team roster"
                                        } else {
                                            "Browse team roster"
                                        })
                                        .on_click(cx.listener(move |view, _, w, cx| {
                                            view.toggle_account_details(
                                                team_id.clone(),
                                                true,
                                                w,
                                                cx,
                                            )
                                        })),
                                )
                                .when(open_files || open_team, |row| {
                                    row.child(self.account_details_view(open_team, cx))
                                })
                            })
                            .when(run.state.eq_ignore_ascii_case("failed"), |row| {
                                row.when(!available, |row| {
                                    row.child("Upload this ZIP again to retry.")
                                })
                                .child(
                                    Button::new(("account-import-retry", index))
                                        .label("Retry import")
                                        .disabled(self.is_busy() || !available)
                                        .on_click(cx.listener(move |view, _, w, cx| {
                                            view.account_zip.update(cx, |input, cx| {
                                                input.set_value(file.clone(), w, cx)
                                            });
                                            view.account_domain.update(cx, |input, cx| {
                                                input.set_value(domain.clone(), w, cx)
                                            });
                                            view.account_result = None;
                                            view.import_account(w, cx);
                                        })),
                                )
                            })
                    }),
            )
            .child(
                Button::new("account-import-back")
                    .ghost()
                    .label("Back to spreadsheet import")
                    .disabled(self.is_busy())
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.account_open = false;
                        view.error = None;
                        cx.notify();
                    })),
            )
    }

    fn download_account_file(
        &mut self,
        run_id: String,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let basename = path.rsplit(['/', '\\']).next().unwrap_or("");
        let name: String = basename
            .chars()
            .map(|c| {
                if c.is_control() || "<>:\"/\\|?*".contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let name = name.trim_matches(|c| c == '.' || c == ' ').to_owned();
        let name = if name.is_empty() {
            "download.bin".to_owned()
        } else {
            name
        };
        #[cfg(target_os = "windows")]
        {
            let task = self.binding.save_account_entry(cx, run_id, path, name);
            self.request("Saving export file", task, |_, _, _, _| {}, w, cx);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let task = self.binding.monday_account_file(run_id, path);
            self.request(
                "Downloading export file",
                async move {
                    let encoded = task.await?;
                    boardcraft_client::decode_account_file(&encoded)
                },
                move |view, bytes, w, cx| {
                    let save = view.binding.save_download(
                        cx,
                        FileDownload::new(name, "application/octet-stream".into(), bytes),
                    );
                    view.request(
                        "Saving export file",
                        async move { save.await.map_err(ItemImportError::Rejected) },
                        |_, _, _, _| {},
                        w,
                        cx,
                    );
                },
                w,
                cx,
            );
        }
    }

    fn export_board(&mut self, excel: bool, w: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .owner
            .upgrade()
            .and_then(|owner| owner.read(cx).board_entry(self.board.id))
            .map(|board| board.name)
            .unwrap_or_else(|| "Board".into());
        let (extension, mime) = if excel {
            (
                "xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            )
        } else {
            ("csv", "text/csv")
        };
        let export = self.binding.export_board_file(self.board.id, excel);
        self.request(
            "Exporting board",
            async move { export.await.map_err(ItemImportError::Rejected) },
            move |view, bytes, w, cx| {
                let file = FileDownload::new(format!("{name}.{extension}"), mime.into(), bytes);
                let save = view.binding.save_download(cx, file);
                view.request(
                    "Saving board export",
                    async move { save.await.map_err(ItemImportError::Rejected) },
                    |_, _, _, _| {},
                    w,
                    cx,
                );
            },
            w,
            cx,
        );
    }

    fn upload_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let account_owner = account_import_available(
            self.touch,
            self.owner
                .upgrade()
                .is_some_and(|owner| owner.read(cx).is_owner()),
        );
        if account_owner && self.account_open {
            return self.account_view(cx).into_any_element();
        }
        let accepts_drop = !self.touch && cfg!(target_os = "windows");
        let picker = Button::new("item-import-browse")
            .label("Browse")
            .primary()
            .disabled(self.is_busy())
            .on_click(cx.listener(|view, _, w, cx| {
                let selected = view.binding.pick_column_files(cx);
                view.pick(selected, w, cx);
            }));
        let drop_area = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius_lg)
            .px_3()
            .when(self.touch, |area| area.py_7())
            .when(!self.touch, |area| area.py_12())
            .child(picker)
            .when(accepts_drop, |drop_area| {
                drop_area.child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("or drag and drop your file"),
                )
            })
            .child("(.csv, .xlsx, and .tsv supported)")
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Up to 50 MB and 1,000 items per import"),
            );
        #[cfg(target_os = "windows")]
        let drop_area = drop_area.id("item-import-drop").when(accepts_drop, |area| {
            area.on_drop(cx.listener(|view, files: &gpui_kit::ExternalPaths, w, cx| {
                if view.is_busy() {
                    return;
                }
                let selected = crate::session::native_selected_files(files.paths().to_vec(), cx);
                view.pick(selected, w, cx);
            }))
        });

        div()
            .id("item-import-upload")
            .test_support()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .when(self.touch, |section| section.pt_12())
            .when(!self.touch, |section| section.pt_24())
            .child(drop_area.w_full())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_2()
                    .when(self.touch, |row| row.flex_col())
                    .children(
                        [
                            ("board-export-csv", "Export board as CSV", false),
                            ("board-export-excel", "Export board as Excel", true),
                        ]
                        .into_iter()
                        .map(|(id, label, excel)| {
                            Button::new(id)
                                .outline()
                                .label(label)
                                .disabled(self.is_busy())
                                .on_click(cx.listener(move |view, _, w, cx| {
                                    view.export_board(excel, w, cx)
                                }))
                        }),
                    ),
            )
            .when(account_owner, |section| {
                section.child(
                    Button::new("account-import-open")
                        .outline()
                        .label("Import a Monday account export")
                        .disabled(self.is_busy())
                        .on_click(cx.listener(|view, _, w, cx| {
                            view.account_open = true;
                            view.refresh_account_catalog(w, cx);
                            view.error = None;
                            cx.notify();
                        })),
                )
            })
            .children(
                self.upload
                    .as_ref()
                    .filter(|_| self.error.is_some())
                    .map(|(_, file)| {
                        Button::new("item-import-retry-upload")
                            .outline()
                            .label(format!("Retry {}", file.name()))
                            .disabled(self.is_busy())
                            .on_click(cx.listener(|view, _, w, cx| view.upload_selected(w, cx)))
                    }),
            )
            .children(
                self.resume_retry
                    .filter(|_| self.error.is_some())
                    .map(|id| {
                        Button::new("item-import-retry-load")
                            .outline()
                            .label("Retry import")
                            .disabled(self.is_busy())
                            .on_click(cx.listener(move |view, _, w, cx| {
                                let draft = view
                                    .stored
                                    .as_ref()
                                    .and_then(|raw| serde_json::from_str::<ImportDraft>(raw).ok())
                                    .filter(|draft| draft.id == id);
                                view.load_import(id, draft, w, cx);
                            }))
                    }),
            )
            .child(
                Button::new("item-import-show-paste")
                    .ghost()
                    .label(if self.paste_open {
                        "Hide pasted CSV"
                    } else {
                        "Or paste CSV text"
                    })
                    .disabled(self.is_busy())
                    .on_click(cx.listener(|view, _, w, cx| {
                        view.paste_open = !view.paste_open;
                        if view.paste_open {
                            view.paste.update(cx, |input, cx| input.focus(w, cx));
                        }
                        cx.notify();
                    })),
            )
            .when(self.paste_open, |section| {
                section.child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .gap_2()
                        .child("CSV text")
                        .child(
                            Textarea::new(&self.paste)
                                .accessibility_id("item-import-csv")
                                .aria_label("CSV text")
                                .w_full()
                                .disabled(self.is_busy()),
                        )
                        .child(
                            Button::new("item-import-use-paste")
                                .primary()
                                .w_full()
                                .label("Use CSV text")
                                .disabled(
                                    self.is_busy() || self.paste.read(cx).value().trim().is_empty(),
                                )
                                .on_click(cx.listener(|view, _, w, cx| view.paste_csv(w, cx))),
                        ),
                )
            })
            .when(!self.recent.is_empty(), |section| {
                section.child(
                    Button::new("item-import-show-recent")
                        .ghost()
                        .label("Recent imports for this board")
                        .icon(if self.recent_open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .disabled(self.is_busy())
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.recent_open = !view.recent_open;
                            cx.notify();
                        })),
                )
            })
            .when(self.recent_open, |section| {
                section.children(self.recent.iter().map(|record| {
                    let id = record.id;
                    let state = match record.state {
                        ItemImportState::Uploaded => "uploaded",
                        ItemImportState::Invalid => "invalid",
                        ItemImportState::Ready => "ready",
                        ItemImportState::Queued => "queued",
                        ItemImportState::Running => "importing",
                        ItemImportState::Completed => "completed",
                        ItemImportState::Cancelled => "cancelled",
                        ItemImportState::Failed => "failed",
                    };
                    Button::new(SharedString::from(format!("item-import-recent-{id}")))
                        .ghost()
                        .w_full()
                        .justify_start()
                        .label(format!("{} · {state}", record.file_name))
                        .disabled(self.is_busy())
                        .on_click(
                            cx.listener(move |view, _, w, cx| view.load_import(id, None, w, cx)),
                        )
                }))
            })
            .when(self.recent_failed, |section| {
                section.child(
                    Button::new("item-import-retry-recent")
                        .outline()
                        .label("Retry loading recent imports")
                        .disabled(self.is_busy())
                        .on_click(cx.listener(|view, _, w, cx| view.load_recent(false, w, cx))),
                )
            })
            .into_any_element()
    }

    fn map_view(
        &self,
        draft: &ItemImportConfig,
        preview: &ItemImportPreview,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let groups = std::iter::once((None, "New group".into()))
            .chain(
                self.board
                    .groups
                    .iter()
                    .map(|(id, title)| (Some(id.clone()), title.clone())),
            )
            .collect();
        let group = self.choices(
            "item-import-destination",
            "Add items to",
            draft.group_id.clone(),
            groups,
            false,
            |view, group, w, cx| view.change_configuration(|draft| draft.group_id = group, w, cx),
            cx,
        );
        let nonmapped = draft
            .columns
            .iter()
            .filter(|map| map.source_index != draft.item_name_index && map.column_id.is_none());
        let create_all =
            nonmapped.clone().next().is_some() && nonmapped.clone().all(|map| map.create_column);
        let default = self.choices(
            "item-import-unmapped",
            "Unmapped columns",
            create_all,
            vec![
                (false, "Don't import".into()),
                (true, "Create new column".into()),
            ],
            false,
            |view, create, w, cx| {
                view.change_configuration(
                    |draft| {
                        for map in &mut draft.columns {
                            if map.source_index != draft.item_name_index && map.column_id.is_none()
                            {
                                map.create_column = create;
                            }
                        }
                    },
                    w,
                    cx,
                )
            },
            cx,
        );
        let title_choice = self.choices(
            "item-import-item-column",
            "Choose the Item column",
            draft.item_name_index,
            std::iter::once((NO_ITEM_COLUMN, "Choose the Item column".into()))
                .chain(
                    preview
                        .headers
                        .iter()
                        .enumerate()
                        .map(|(index, title)| (index as u32, title.clone())),
                )
                .collect(),
            false,
            |view, index, w, cx| {
                let new_board = view.new_board;
                view.change_configuration(
                    |draft| {
                        if new_board
                            && let Some(previous) =
                                draft.columns.get_mut(draft.item_name_index as usize)
                        {
                            previous.create_column = true;
                        }
                        draft.item_name_index = index;
                        if let Some(map) = draft
                            .columns
                            .iter_mut()
                            .find(|map| map.source_index == index)
                        {
                            map.column_id = None;
                            map.create_column = false;
                            map.people.clear();
                        }
                    },
                    w,
                    cx,
                )
            },
            cx,
        );
        let border = cx.theme().border;
        let record = self.record.as_ref();
        let issues = record.into_iter().flat_map(|record| record.issues.iter());
        let account_owner = self
            .owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).is_owner());
        div().id("item-import-map").test_support().flex().flex_col().gap_4()
            .child(section_title("Map your imported file columns to your board"))
            .when(account_owner, |section| section.child(div().flex().flex_wrap().gap_3()
                .children([("import-existing-board", "This board", false), ("import-new-board", "New private board in this workspace", true)].into_iter()
                    .map(|(id, label, new_board)| Radio::new(id).label(label)
                        .checked(self.new_board == new_board)
                        .disabled(self.is_busy())
                        .on_click(cx.listener(move |view, _, w, cx| {
                            if view.new_board == new_board { return; }
                            view.new_board = new_board;
                            if let Some(preview) = &view.preview {
                                let mut config = view.initial_mapping(preview);
                                config.item_name_index = view.configuration.as_ref().map_or(NO_ITEM_COLUMN, |draft| draft.item_name_index);
                                if let Some(item) = config.columns.get_mut(config.item_name_index as usize) {
                                    item.create_column = false;
                                    item.column_id = None;
                                }
                                view.configuration = Some(config);
                                view.error = None;
                                view.retain(w, cx);
                            }
                        }))))))
            .child(div().flex().gap_3().when(self.touch, |row| row.flex_col())
                .when(!self.new_board, |row| row.child(labeled("Add items to", group)))
                .when(self.new_board, |row| row.child(labeled("Board name", Input::new(&self.board_name)
                    .id("item-import-board-name").aria_label("Board name").disabled(self.is_busy()))))
                .child(labeled("Unmapped columns", default)))
            .child(div().border_1().border_color(border).rounded(cx.theme().radius)
                .child(mapping_row(record.map_or("", |r| r.file_name.as_str()).to_owned(), "Board columns")
                    .bg(cx.theme().muted))
                .child(mapping_row(title_choice, "Item").border_t_1().border_color(border))
                .children(draft.columns.iter().filter(|map| map.source_index != draft.item_name_index)
                    .filter_map(|map| preview.headers.get(map.source_index as usize)
                        .map(|header| self.map_column(header, map, draft, preview, cx)))))
            .child(Button::new("item-import-preview-toggle").ghost().justify_start()
                .icon(if self.layout_open { IconName::ChevronDown } else { IconName::ChevronRight })
                .label("File layout and preview").disabled(self.is_busy())
                .on_click(cx.listener(|view, _, _, cx| {
                    view.layout_open = !view.layout_open;
                    cx.notify();
                })))
            .when(self.layout_open, |section| section.child(self.layout(preview, cx)))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("New columns preserve values as Text. People require explicit local identities. Attachments are uploaded separately through Files."))
            .children(issues.map(|issue| {
                div().text_sm().text_color(cx.theme().danger)
                    .child(format!("Row {}, {}: {}", issue.row, issue.column, issue.message))
            }))
    }

    fn map_column(
        &self,
        title: &str,
        mapping: &ItemImportColumn,
        draft: &ItemImportConfig,
        preview: &ItemImportPreview,
        cx: &mut Context<Self>,
    ) -> Div {
        let index = mapping.source_index;
        let current = (mapping.column_id, mapping.create_column);
        let choices = std::iter::once(((None, false), "Don't import column".into()))
            .chain(
                self.board
                    .columns
                    .iter()
                    .filter(|column| {
                        !self.new_board
                            && !draft.columns.iter().any(|other| {
                                other.source_index != index && other.column_id == Some(column.id)
                            })
                    })
                    .map(|column| ((Some(column.id), false), column.title.clone())),
            )
            .chain(std::iter::once(((None, true), "Create new column".into())))
            .collect();
        let kind = mapping
            .column_id
            .and_then(|id| self.board.columns.iter().find(|column| column.id == id))
            .map(|column| column.kind);
        let target = self.choices(
            ("item-import-column", index as usize),
            format!("Map {title}"),
            current,
            choices,
            false,
            move |view, (target, create), w, cx| {
                view.change_mapping(
                    index,
                    move |map| {
                        map.column_id = target;
                        map.create_column = create;
                        map.people.clear();
                    },
                    w,
                    cx,
                );
            },
            cx,
        );
        let right = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(target)
            .when(kind == Some(ColumnKind::Date), |right| {
                right.child(
                    self.choices(
                        ("item-import-date", index as usize),
                        format!("Date format for {title}"),
                        mapping.date_format.clone(),
                        [
                            ("iso", "YYYY-MM-DD"),
                            ("dmy", "Day / month / year"),
                            ("mdy", "Month / day / year"),
                        ]
                        .into_iter()
                        .map(|(key, label)| (key.into(), label.into()))
                        .collect(),
                        false,
                        move |view, format, w, cx| {
                            view.change_mapping(index, |map| map.date_format = format, w, cx)
                        },
                        cx,
                    ),
                )
            })
            .when(kind == Some(ColumnKind::Number), |right| {
                right.child(self.choices(
                    ("item-import-number", index as usize),
                    format!("Number format for {title}"),
                    mapping.number_format.clone(),
                    vec![
                        ("dot".into(), "Decimal point (1,234.56)".into()),
                        ("comma".into(), "Decimal comma (1.234,56)".into()),
                    ],
                    false,
                    move |view, format, w, cx| {
                        view.change_mapping(index, |map| map.number_format = format, w, cx)
                    },
                    cx,
                ))
            })
            .when(kind == Some(ColumnKind::People), |right| {
                right
                    .children(
                        preview
                            .distinct_values
                            .get(index as usize)
                            .into_iter()
                            .flatten()
                            .filter(|value| !value.trim().is_empty())
                            .map(|value| self.people_mapping(index, value, mapping, cx)),
                    )
                    .when(self.users_failed, |people| {
                        people.child(
                            Button::new(("item-import-retry-people", index as usize))
                                .ghost()
                                .label("Retry loading people")
                                .disabled(self.is_busy())
                                .on_click(cx.listener(|view, _, w, cx| view.load_people(w, cx))),
                        )
                    })
            });
        mapping_row(title.to_owned(), right)
            .border_t_1()
            .border_color(cx.theme().border)
    }

    fn change_mapping(
        &mut self,
        index: u32,
        change: impl FnOnce(&mut ItemImportColumn),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_configuration(
            |draft| {
                if let Some(map) = draft
                    .columns
                    .iter_mut()
                    .find(|map| map.source_index == index)
                {
                    change(map);
                }
                if draft.match_column_id != "$name"
                    && !draft.columns.iter().any(|map| {
                        map.column_id
                            .is_some_and(|id| id.to_string() == draft.match_column_id)
                            && !map.create_column
                    })
                {
                    draft.match_column_id.clear();
                }
            },
            w,
            cx,
        );
    }

    fn people_mapping(
        &self,
        index: u32,
        value: &str,
        mapping: &ItemImportColumn,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let selected = mapping
            .people
            .iter()
            .find(|entry| entry.source == value)
            .map_or(&[][..], |entry| entry.person_ids.as_slice());
        let people = self
            .users
            .iter()
            .map(|user| (user.id, user.username.clone(), selected.contains(&user.id)))
            .collect::<Vec<_>>();
        let caption = match selected.len() {
            0 => "Choose people".into(),
            1 => people
                .iter()
                .find(|person| person.2)
                .map_or_else(|| "1 person".into(), |person| person.1.clone()),
            count => format!("{count} people"),
        };
        let source = value.to_owned();
        let owner = cx.weak_entity();
        let trigger = Button::new(SharedString::from(format!(
            "item-import-person-{index}-{value}"
        )))
        .outline()
        .w_full()
        .justify_start()
        .icon(IconName::ChevronDown)
        .label(caption)
        .accessibility_label(format!("Assign {value}"))
        .disabled(self.is_busy() || people.is_empty())
        .dropdown_menu(move |menu, _, _| {
            people
                .iter()
                .fold(menu.scrollable(true), |menu, (id, name, selected)| {
                    let (id, source, owner) = (*id, source.clone(), owner.clone());
                    menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(*selected)
                            .on_click(move |_, w, cx| {
                                let _ = owner.update(cx, |view, cx| {
                                    view.change_mapping(
                                        index,
                                        |map| {
                                            if let Some(person) = map
                                                .people
                                                .iter_mut()
                                                .find(|entry| entry.source == source)
                                            {
                                                if let Some(at) = person
                                                    .person_ids
                                                    .iter()
                                                    .position(|person| *person == id)
                                                {
                                                    person.person_ids.remove(at);
                                                } else {
                                                    person.person_ids.push(id);
                                                }
                                            } else {
                                                map.people.push(ItemImportPerson {
                                                    source: source.clone(),
                                                    person_ids: vec![id],
                                                });
                                            }
                                        },
                                        w,
                                        cx,
                                    )
                                });
                            }),
                    )
                })
        });
        labeled(value.to_owned(), trigger)
    }

    fn layout(&self, preview: &ItemImportPreview, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let cell = move |value: String| {
            div()
                .border_r_1()
                .border_b_1()
                .border_color(border)
                .w_40()
                .flex_shrink_0()
                .truncate()
                .px_2()
                .py_1()
                .child(if value.is_empty() {
                    "—".into()
                } else {
                    value
                })
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when(preview.sheets.len() > 1, |section| {
                section.child(labeled(
                    "Worksheet".to_owned(),
                    self.choices(
                        "item-import-worksheet",
                        "Worksheet",
                        self.layout_sheet.clone(),
                        preview
                            .sheets
                            .iter()
                            .map(|name| (Some(name.clone()), name.clone()))
                            .collect(),
                        false,
                        |view, sheet, _, cx| {
                            view.layout_sheet = sheet;
                            cx.notify();
                        },
                        cx,
                    ),
                ))
            })
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(
                        div()
                            .w_24()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child("Header row")
                            .child(
                                Input::new(&self.header_row)
                                    .id("item-import-header-row")
                                    .aria_label("Header row")
                                    .disabled(self.is_busy()),
                            ),
                    )
                    .child(
                        Button::new("item-import-apply-layout")
                            .outline()
                            .label("Apply layout")
                            .disabled(self.is_busy())
                            .on_click(cx.listener(|view, _, w, cx| view.apply_layout(w, cx))),
                    ),
            )
            .child(
                div()
                    .id("item-import-preview")
                    .overflow_x_scroll()
                    .border_1()
                    .border_color(border)
                    .text_sm()
                    .child(
                        div()
                            .flex()
                            .font_weight(FontWeight::SEMIBOLD)
                            .children(preview.headers.iter().cloned().map(cell)),
                    )
                    .children(
                        preview
                            .rows
                            .iter()
                            .take(5)
                            .map(|row| div().flex().children(row.iter().cloned().map(cell))),
                    ),
            )
    }

    fn matches_view(
        &self,
        draft: &ItemImportConfig,
        preview: &ItemImportPreview,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let modes = [
            (
                ItemImportDuplicates::Add,
                "add",
                "Add as new items",
                "Import all rows, even if they already exist on the board",
            ),
            (
                ItemImportDuplicates::Skip,
                "skip",
                "Skip",
                "Don't import rows that already exist on the board, matched by",
            ),
            (
                ItemImportDuplicates::Update,
                "update",
                "Update",
                "Overwrite existing items with imported data, matched by",
            ),
        ];
        let group_name = draft
            .group_id
            .as_ref()
            .and_then(|id| self.board.groups.iter().find(|group| group.0 == *id))
            .map_or("a new Imported items group", |group| group.1.as_str());
        let border = cx.theme().border;
        div().id("item-import-matches").test_support().flex().flex_col().gap_4()
            .max_w(rems(29.5)).w_full().mx_auto()
            .child(section_title("Set duplicate behavior"))
            .child(div().text_center().text_color(cx.theme().muted_foreground)
                .child("Set what happens when imported rows match existing items"))
            .children(modes.into_iter().map(|(mode, key, title, help)| {
                let radio_id = SharedString::from(format!("item-import-duplicates-{key}"));
                let mut card = div().flex().flex_col().gap_2().border_1().rounded(cx.theme().radius).p_3()
                    .border_color(if mode == draft.duplicates { cx.theme().primary } else { border })
                    .child(Radio::new(radio_id).label(title).checked(mode == draft.duplicates)
                        .disabled(self.is_busy())
                        .on_click(cx.listener(move |view, _, w, cx| {
                            view.change_configuration(|draft| draft.duplicates = mode, w, cx);
                        })))
                    .child(div().text_sm().child(help));
                if mode != ItemImportDuplicates::Add {
                    let choices = std::iter::once((String::new(), "Select column".to_owned()))
                        .chain(std::iter::once(("$name".into(), "Item".into())))
                        .chain(self.board.columns.iter().filter(|column| draft.columns.iter().any(|map| {
                            map.column_id == Some(column.id) && !map.create_column
                        })).map(|column| (column.id.to_string(), column.title.clone()))).collect();
                    card = card.child(self.choices(
                        SharedString::from(format!("item-import-match-{key}")), format!("Match {key} by"),
                        draft.match_column_id.clone(), choices, draft.duplicates != mode,
                        |view, value, w, cx| view.change_configuration(|draft| draft.match_column_id = value, w, cx), cx,
                    ));
                }
                card
            }))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(
                format!("{} rows. New items go to {group_name}. New status names become labels.", preview.total_rows)
            ))
            .when(draft.duplicates == ItemImportDuplicates::Update, |section| section.child(
                div().text_sm().child("Matching items keep their group. Mapped nonempty values replace existing values. Matching values must identify one item.")
            ))
    }

    fn complete(&self) -> bool {
        self.record
            .as_ref()
            .is_some_and(|record| record.receipt.is_some())
    }

    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut footer = div()
            .border_t_1()
            .border_color(cx.theme().border)
            .px_4()
            .py_3()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_2()
            .flex_shrink_0();
        if self.complete() {
            return footer
                .child(
                    Button::new("item-import-another")
                        .ghost()
                        .label("Import another file")
                        .on_click(cx.listener(|view, _, w, cx| view.start_new(w, cx))),
                )
                .child(
                    Button::new("item-import-done")
                        .primary()
                        .label("Done")
                        .on_click(cx.listener(|view, _, w, cx| view.close(w, cx))),
                );
        }
        if self.step == Step::Map
            && let Some(draft) = &self.configuration
        {
            let mut counts = [0u32; 3];
            for mapping in &draft.columns {
                let category = if mapping.source_index == draft.item_name_index
                    || mapping.column_id.is_some()
                {
                    0
                } else if mapping.create_column {
                    1
                } else {
                    2
                };
                counts[category] += 1;
            }
            footer = footer.child(
                div()
                    .text_sm()
                    .mr_auto()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "Mapped: {} · Create new column: {} · Don't import: {}",
                        counts[0], counts[1], counts[2]
                    )),
            );
        }
        footer = footer.child(
            Button::new("item-import-cancel")
                .ghost()
                .label("Cancel")
                .disabled(self.is_busy())
                .on_click(cx.listener(|view, _, w, cx| view.close(w, cx))),
        );
        match self.step {
            Step::Upload => footer,
            Step::Map => footer.child(
                Button::new("item-import-continue")
                    .primary()
                    .label("Continue")
                    .disabled(
                        self.is_busy()
                            || (self.new_board
                                && self.board_name.read(cx).value().trim().is_empty())
                            || self
                                .configuration
                                .as_ref()
                                .is_none_or(|draft| draft.item_name_index == NO_ITEM_COLUMN),
                    )
                    .on_click(cx.listener(|view, _, w, cx| view.advance(w, cx))),
            ),
            Step::Matches => footer.child(
                Button::new("item-import-now")
                    .primary()
                    .label("Import Now")
                    .disabled(
                        self.is_busy()
                            || self.configuration.as_ref().is_none_or(|draft| {
                                draft.duplicates != ItemImportDuplicates::Add
                                    && draft.match_column_id.is_empty()
                            }),
                    )
                    .on_click(cx.listener(|view, _, w, cx| view.finish(w, cx))),
            ),
        }
    }
}

impl Render for ItemImport {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if let Some(receipt) = self
            .record
            .as_ref()
            .and_then(|record| record.receipt.as_ref())
        {
            div()
                .id("item-import-complete")
                .test_support()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .py_16()
                .child(section_title("Import complete"))
                .when(self.new_board, |section| {
                    section.child(format!(
                        "Created private board “{}” in this workspace.",
                        self.board_name.read(cx).value().trim()
                    ))
                })
                .child(
                    div()
                        .id("item-import-receipt")
                        .test_support()
                        .role(Role::Status)
                        .child(format!(
                            "{} items added, {} updated, {} skipped",
                            receipt.added, receipt.updated, receipt.skipped
                        )),
                )
                .into_any_element()
        } else {
            match (
                self.step,
                self.configuration.as_ref(),
                self.preview.as_ref(),
            ) {
                (Step::Map, Some(draft), Some(preview)) => {
                    self.map_view(draft, preview, cx).into_any_element()
                }
                (Step::Matches, Some(_), Some(preview)) if self.new_board => div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section_title("Create a private board"))
                    .child(format!(
                        "Add {} rows to “{}” in this workspace.",
                        preview.total_rows,
                        self.board_name.read(cx).value().trim()
                    ))
                    .into_any_element(),
                (Step::Matches, Some(draft), Some(preview)) => {
                    self.matches_view(draft, preview, cx).into_any_element()
                }
                _ => self.upload_view(cx).into_any_element(),
            }
        };
        div()
            .id("item-import-dialog")
            .test_support()
            .role(Role::Group)
            .aria_label("Import file")
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .child(self.header(cx))
            .child(
                div()
                    .id("item-import-scroll")
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .min_h_0()
                    .px_4()
                    .pb_3()
                    .child(
                        div()
                            .max_w(rems(42.5))
                            .w_full()
                            .mx_auto()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .pt_2()
                            .children(self.error.as_ref().map(|error| {
                                div()
                                    .id("item-import-error")
                                    .test_support()
                                    .role(Role::Alert)
                                    .text_color(cx.theme().danger)
                                    .child(error.clone())
                            }))
                            .children(self.busy.map(|busy| {
                                div()
                                    .id("item-import-busy")
                                    .role(Role::Status)
                                    .child(format!("{busy}…"))
                            }))
                            .when(self.storage_failed, |section| {
                                section.child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("This device could not retain the unsaved mapping."),
                                )
                            })
                            .child(body),
                    ),
            )
            .child(self.footer(cx))
    }
}

fn section_title(title: &'static str) -> impl IntoElement {
    div()
        .text_center()
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

fn labeled(label: impl IntoElement, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .flex_col()
        .gap_1()
        .child(label)
        .child(control)
}

fn mapping_row(left: impl IntoElement, right: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_3()
        .child(div().flex_1().min_w_0().child(left))
        .child("→")
        .child(div().flex_1().min_w_0().child(right))
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{
        Bounds, TestAppContext, WindowBounds, WindowOptions, size, test::TestWindowExt,
    };

    #[gpui_kit::test]
    fn account_import_is_desktop_owner_only(_cx: &mut TestAppContext) {
        assert!(account_import_available(false, true));
        assert!(!account_import_available(true, true));
        assert!(!account_import_available(false, false));
    }

    #[gpui_kit::test]
    fn item_import_validates_mapping_and_keeps_completed_receipt(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let notes = Uuid::from_u128(7);
        let (window, view) = cx.update(|cx| {
            cx.set_reduce_motion(true);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(850.), px(720.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |w, cx| {
                    cx.new(|cx| {
                        ItemImport::new(
                            WeakEntity::new_invalid(),
                            Session::unavailable(),
                            ImportBoard {
                                id: Uuid::from_u128(6),
                                revision: 4,
                                groups: vec![("work".into(), "Work".into())],
                                columns: vec![
                                    serde_json::from_value(serde_json::json!({
                                        "id": notes, "title": "Notes", "kind": "text",
                                        "position": 1, "width": 180, "revision": 1,
                                        "connected_boards": []
                                    }))
                                    .unwrap(),
                                ],
                            },
                            "item-import-fixture".into(),
                            false,
                            w,
                            cx,
                        )
                    })
                },
            )
            .unwrap()
        });
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            view.update(cx, |view, cx| {
                // A catalog selection is retained across a refresh, and a busy
                // upload cannot be submitted a second time.
                view.account_open = true;
                view.account_zip
                    .update(cx, |input, cx| input.set_value("second.zip", w, cx));
                view.apply_account_catalog(
                    boardcraft_client::AccountImportCatalog {
                        files: vec!["first.zip".into(), "second.zip".into()],
                        imports: vec![],
                    },
                    w,
                    cx,
                );
                assert_eq!(view.account_zip.read(cx).value().to_string(), "second.zip");
                view.apply_account_catalog(Default::default(), w, cx);
                assert!(view.account_zip.read(cx).value().is_empty());
                view.account_file = Some(SelectedFile::new("second.zip".into(), 1, || {
                    panic!("A busy upload must not read another file")
                }));
                view.busy = Some("Uploading ZIP");
                view.upload_account_file(w, cx);
                assert!(view.account_upload_cancel.is_none());
                assert_eq!(view.busy, Some("Uploading ZIP"));
                view.busy = None;
                view.account_file = None;
                view.account_open = false;
                for (name, expected) in [
                    ("legacy.xls", "Choose a CSV, XLSX or TSV spreadsheet."),
                    ("empty.XLSX", ITEM_IMPORT_SIZE_MESSAGE),
                ] {
                    let file = SelectedFile::new(name.into(), 0, || {
                        panic!("An invalid spreadsheet should not be read")
                    });
                    view.select_file(file, w, cx);
                    assert_eq!(view.error.as_deref(), Some(expected));
                }
                view.upload = None;
                view.error = None;
                view.accept_loaded(
                    ItemImportRecord {
                        id: Uuid::from_u128(8),
                        file_name: "Team items.xlsx".into(),
                        revision: 1,
                        state: ItemImportState::Uploaded,
                        preview: Some(ItemImportPreview {
                            sheets: vec!["Summary".into(), "Tasks".into()],
                            sheet: Some("Tasks".into()),
                            headers: vec!["Item".into(), "notes".into()],
                            rows: vec![vec!["Review".into(), "Ready".into()]],
                            distinct_values: vec![vec!["Review".into()], vec!["Ready".into()]],
                            total_rows: 1,
                            header_row: 1,
                        }),
                        configuration: None,
                        issues: Vec::new(),
                        error: None,
                        receipt: None,
                    },
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(w.find("item-import-continue").disabled(), Some(true));
            assert_eq!(
                view.read(cx)
                    .configuration
                    .as_ref()
                    .unwrap()
                    .sheet
                    .as_deref(),
                Some("Tasks")
            );
            w.click("item-import-preview-toggle", cx);
            w.render_frame(cx);
            assert_eq!(w.find("item-import-worksheet").label(), Some("Worksheet"));
            assert_eq!(view.read(cx).layout_sheet.as_deref(), Some("Tasks"));
            w.click("item-import-preview-toggle", cx);
            w.render_frame(cx);
            assert_eq!(
                view.read(cx).configuration.as_ref().unwrap().columns[1].column_id,
                Some(notes)
            );
            w.click("item-import-item-column", cx);
            w.press("down", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                view.read(cx)
                    .configuration
                    .as_ref()
                    .unwrap()
                    .item_name_index,
                0
            );
            assert_ne!(w.find("item-import-continue").disabled(), Some(true));
            w.click("item-import-continue", cx);
            w.render_frame(cx);
            w.click("item-import-duplicates-skip", cx);
            w.render_frame(cx);
            assert_eq!(w.find("item-import-now").disabled(), Some(true));
            w.click("item-import-match-skip", cx);
            w.press("down", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                view.read(cx)
                    .configuration
                    .as_ref()
                    .unwrap()
                    .match_column_id,
                "$name"
            );
            assert_ne!(w.find("item-import-now").disabled(), Some(true));
            w.click("item-import-back", cx);
            w.render_frame(cx);
            assert_ne!(w.find("item-import-continue").disabled(), Some(true));
            assert_eq!(
                view.read(cx).configuration.as_ref().unwrap().columns[1].column_id,
                Some(notes)
            );

            let mut accepted = view.read(cx).record.clone().unwrap();
            accepted.state = ItemImportState::Completed;
            accepted.revision += 1;
            accepted.receipt = Some(boardcraft_client::ItemImportReceipt {
                added: 1,
                updated: 0,
                skipped: 0,
                updated_item: None,
            });
            view.update(cx, |view, cx| {
                view.accept_result(accepted.clone(), true, w, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find("item-import-done").label(), Some("Done"));

            w.click("item-import-another", cx);
            w.render_frame(cx);
            w.click("item-import-show-recent", cx);
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("item-import-recent-{}", accepted.id))
                    .label(),
                Some("Team items.xlsx · completed")
            );

            view.update(cx, |view, cx| {
                view.accept_loaded(accepted.clone(), None, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find("item-import-done").label(), Some("Done"));
            assert_eq!(view.read(cx).recent, [accepted]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn reopening_completed_import_keeps_the_board_ready(cx: &mut TestAppContext) {
        let (window, visit) = super::super::tests::visit(cx);
        let (workspace, table, view) = cx
            .update_window(window, |_, w, cx| {
                let workspace = visit.read(cx).workspace.clone();
                let board = workspace.read(cx).displayed_board().unwrap();
                let table = workspace.read(cx).table.clone().unwrap();
                let view = cx.new(|cx| {
                    ItemImport::new(
                        workspace.downgrade(),
                        Session::unavailable(),
                        ImportBoard {
                            id: board,
                            revision: 1,
                            groups: vec![],
                            columns: vec![],
                        },
                        "item-import-reopen-fixture".into(),
                        false,
                        w,
                        cx,
                    )
                });
                (workspace, table, view)
            })
            .unwrap();
        cx.run_until_parked();

        cx.update_window(window, |_, w, cx| {
            assert!(!table.read(cx).is_busy(cx));
            let completed = ItemImportRecord {
                id: Uuid::from_u128(8),
                file_name: "pasted-items.csv".into(),
                revision: 3,
                state: ItemImportState::Completed,
                preview: None,
                configuration: None,
                issues: vec![],
                error: None,
                receipt: Some(boardcraft_client::ItemImportReceipt {
                    added: 1,
                    updated: 0,
                    skipped: 0,
                    updated_item: None,
                }),
            };
            view.update(cx, |view, cx| {
                view.accept_loaded(completed.clone(), None, w, cx)
            });
            assert_eq!(view.read(cx).record.as_ref(), Some(&completed));
            assert_eq!(workspace.read(cx).table.as_ref(), Some(&table));
            assert!(!table.read(cx).is_busy(cx));

            view.update(cx, |view, cx| {
                let draft = serde_json::from_str(view.wanted.as_deref().unwrap()).unwrap();
                view.accept_loaded(completed.clone(), Some(draft), w, cx);
            });
            assert_eq!(view.read(cx).record.as_ref(), Some(&completed));
            assert_eq!(workspace.read(cx).table.as_ref(), Some(&table));
            assert!(!table.read(cx).is_busy(cx));
        })
        .unwrap();
    }
}
