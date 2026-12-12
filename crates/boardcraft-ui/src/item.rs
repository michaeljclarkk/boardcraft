//! The reference mobile app's item screen: one shared presentation for the single-item
//! authorized snapshot, its four tabs, overflow sheet and retry state.
use crate::groups::files::{FilesCell, FilesEvent};
use crate::presentation::UiPresentation;
use crate::session::Session;
use boardcraft_mobile_edit_client::{
    CellValue, ColumnKind, ConnectionPreview, FileEntry, FilePage, UploadColumnFile,
};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, Role, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, TestSupportExt, Window,
    base::Disableable,
    component::{
        ActiveTheme, Placement, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        spinner::Spinner,
    },
    div,
    prelude::FluentBuilder,
    px,
};
use std::collections::HashMap;
use uuid::Uuid;

mod extraction;
mod updates;

pub(crate) const UPDATES_EMPTY_TITLE: &str = "Write the first update on this item";
pub(crate) const UPDATES_EMPTY_BODY: &str =
    "Mention someone or upload files to share with your team";
pub(crate) const FILES_EMPTY_TITLE: &str = "There are no files in this item";
pub(crate) const FILES_EMPTY_BODY: &str =
    "You can upload files to a file columns or through an update. All files will be shown in here";
pub(crate) const ITEM_CARD_MESSAGE: &str =
    "This view is currently unavailable in mobile go to desktop to view";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ItemTab {
    #[default]
    Columns,
    Updates,
    Files,
    ItemCard,
}

impl ItemTab {
    const ALL: [Self; 4] = [Self::Columns, Self::Updates, Self::Files, Self::ItemCard];

    fn label(self) -> &'static str {
        match self {
            Self::Columns => "Columns",
            Self::Updates => "Updates",
            Self::Files => "Files",
            Self::ItemCard => "Item Card",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Columns => "mobile-item-tab-columns",
            Self::Updates => "mobile-item-tab-updates",
            Self::Files => "mobile-item-tab-files",
            Self::ItemCard => "mobile-item-tab-item-card",
        }
    }
}

pub(crate) enum ItemScreenEvent {
    OpenActivity {
        board: Uuid,
        item: Uuid,
        title: String,
    },
    ExtractionSaved {
        board: Uuid,
        cell: boardcraft_mobile_edit_client::TypedCell,
    },
    Close,
    ClosePane,
}

impl EventEmitter<ItemScreenEvent> for ItemScreen {}

/// The item's attachment gallery, including files submitted without a Files column.
struct ItemFileGroup {
    title: String,
    page: Option<FilePage>,
    error: Option<SharedString>,
}

pub struct ItemScreen {
    session: Session,
    board: Uuid,
    item: Uuid,
    title: String,
    workspace: Option<String>,
    safe_top: Pixels,
    safe_bottom: Pixels,
    preview: Option<ConnectionPreview>,
    loading: bool,
    message: SharedString,
    failed: bool,
    tab: ItemTab,
    presentation: UiPresentation,
    desktop: bool,
    rich_files: bool,
    desktop_close_label: &'static str,
    files: Vec<ItemFileGroup>,
    files_loaded: bool,
    files_request: Option<Task<()>>,
    file_error: Option<SharedString>,
    file_upload: Option<Task<()>>,
    uploading: bool,
    file_previews: HashMap<Uuid, Entity<FilesCell>>,
    file_subscriptions: Vec<Subscription>,
    work_column: Option<Uuid>,
    request: Option<Task<()>>,
    time_tick: Option<Task<()>>,
    extraction: Option<extraction::Field>,
    extraction_save: Option<Task<()>>,
    extraction_confirmation: bool,
    generation: u64,
    focus: FocusHandle,
    scroll: ScrollHandle,
    updates: Entity<updates::Updates>,
    _updates_subscription: Subscription,
    _updates_events: Subscription,
}

impl ItemScreen {
    pub fn new(
        session: Session,
        board: Uuid,
        item: Uuid,
        title: String,
        safe_top: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let updates = cx.new(|cx| updates::Updates::new(session.clone(), board, item, window, cx));
        let updates_subscription = cx.observe(&updates, |_, _, cx| cx.notify());
        let updates_events =
            cx.subscribe_in(
                &updates,
                window,
                |screen, _, event, window, cx| match event {
                    updates::UpdatesEvent::OpenFile(file) => {
                        screen.open_file_preview(file, window, cx)
                    }
                    updates::UpdatesEvent::PostAccepted => {
                        screen.rich_files = false;
                        screen.select_tab(ItemTab::Updates, window, cx);
                    }
                },
            );
        let mut screen = Self {
            session,
            board,
            item,
            title,
            workspace: None,
            safe_top,
            safe_bottom: px(0.),
            preview: None,
            loading: false,
            message: SharedString::default(),
            failed: false,
            tab: ItemTab::Columns,
            presentation: UiPresentation::Mobile,
            desktop: false,
            rich_files: false,
            desktop_close_label: "Back to My Work",
            files: Vec::new(),
            files_loaded: false,
            files_request: None,
            file_error: None,
            file_upload: None,
            uploading: false,
            file_previews: HashMap::new(),
            file_subscriptions: Vec::new(),
            work_column: None,
            request: None,
            time_tick: None,
            extraction: None,
            extraction_save: None,
            extraction_confirmation: false,
            generation: 0,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            updates,
            _updates_subscription: updates_subscription,
            _updates_events: updates_events,
        };
        screen.focus.focus(window, cx);
        screen.reload(window, cx);
        screen
    }

    pub(crate) fn board(&self) -> Uuid {
        self.board
    }

    pub(crate) fn item(&self) -> Uuid {
        self.item
    }

    pub(crate) fn set_workspace(&mut self, workspace: Option<String>, cx: &mut Context<Self>) {
        self.workspace = workspace;
        cx.notify();
    }

    pub(crate) fn show_work_column(&mut self, column: Uuid, cx: &mut Context<Self>) {
        self.work_column = Some(column);
        cx.notify();
    }

    pub(crate) fn use_desktop_drawer(&mut self, cx: &mut Context<Self>) {
        self.desktop = true;
        self.presentation = UiPresentation::Desktop;
        self.tab = ItemTab::Updates;
        self.updates
            .update(cx, |updates, cx| updates.use_desktop(cx));
        cx.notify();
    }

    fn select_tab(&mut self, tab: ItemTab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        if tab == ItemTab::Files {
            self.load_files(window, cx);
        } else if tab == ItemTab::Updates {
            self.updates
                .update(cx, |updates, cx| updates.activate(window, cx));
        }
        cx.notify();
    }

    pub(crate) fn show_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select_tab(ItemTab::Updates, window, cx);
    }

    pub(crate) fn dismiss_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.updates.read(cx).rich_composing() {
            if self.rich_files {
                self.rich_files = false;
                cx.notify();
                return true;
            }
            self.rich_files = false;
            return self
                .updates
                .update(cx, |updates, cx| updates.rich_back(window, cx));
        }
        (self.tab == ItemTab::Updates || self.updates.read(cx).composing())
            && self
                .updates
                .update(cx, |updates, cx| updates.dismiss(window, cx))
    }

    pub(crate) fn prepare_close_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .updates
            .update(cx, |updates, cx| updates.close_pane(window, cx))
        {
            return false;
        }
        self.rich_files = false;
        true
    }

    fn files_columns(&self) -> Vec<(Uuid, String)> {
        let Some(preview) = &self.preview else {
            return Vec::new();
        };
        preview
            .columns
            .columns
            .iter()
            .filter(|column| column.kind == ColumnKind::Files)
            .map(|column| (column.id, column.title.clone()))
            .collect()
    }

    fn load_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files_request.is_some() {
            return;
        }
        self.files = vec![ItemFileGroup {
            title: "Files".into(),
            page: None,
            error: None,
        }];
        self.files_loaded = false;
        self.file_error = None;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.files_request = Some(cx.spawn_in(window, async move |screen, cx| {
            let result = crate::session::read_item_files(&session, board, item, 0, &executor).await;
            let _ = screen.update_in(cx, |screen, _, cx| {
                screen.files_request = None;
                if let Some(group) = screen.files.first_mut() {
                    match result {
                        Ok(page) => group.page = Some(page),
                        Err(error) => {
                            group.error = Some(crate::home::reason(&error).to_owned().into())
                        }
                    }
                }
                screen.files_loaded = true;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_file_preview(&mut self, file: &FileEntry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = &self.preview else {
            return;
        };
        let cell = if let Some(cell) = self.file_previews.get(&self.item) {
            cell.clone()
        } else {
            let actor = preview.columns.actor_id;
            let item_name = preview.item_name.clone();
            let cell = cx.new(|cx| {
                FilesCell::new_item(
                    self.session.clone(),
                    actor,
                    self.board,
                    self.item,
                    &item_name,
                    window,
                    cx,
                )
            });
            cell.update(cx, |cell, cx| {
                cell.configure(self.presentation, preview.can_edit, false, cx)
            });
            self.file_subscriptions.push(cx.subscribe_in(
                &cell,
                window,
                |screen, _, event: &FilesEvent, window, cx| match event {
                    FilesEvent::Changed => {
                        screen.load_files(window, cx);
                        screen.reload(window, cx);
                    }
                    FilesEvent::AccessLost(error) => {
                        screen.file_error = Some(crate::home::reason(error).to_owned().into());
                    }
                },
            ));
            self.file_previews.insert(self.item, cell.clone());
            cell
        };
        let id = file.id;
        cell.update(cx, |cell, cx| cell.open_file(id, window, cx));
    }

    fn upload_to_column(&mut self, column: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.uploading {
            return;
        }
        let Some(preview) = &self.preview else {
            return;
        };
        if !preview.can_edit {
            return;
        }
        let picked = self.session.pick_column_files(cx);
        self.uploading = true;
        self.file_error = None;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.file_upload = Some(cx.spawn_in(window, async move |screen, cx| {
            let picked = picked.await;
            let mut failure = None;
            match picked {
                Ok(Some(files)) => {
                    for selected in files {
                        if selected.size() > boardcraft_mobile_edit_client::MAXIMUM_FILE_BYTES {
                            failure = Some(format!(
                                "{} exceeds the 10 MiB file limit.",
                                selected.name()
                            ));
                            break;
                        }
                        let bytes = match selected.read().await {
                            Ok(bytes) if bytes.len() as u64 == selected.size() => bytes,
                            Ok(_) => {
                                failure = Some(
                                    "A selected file changed while it was read. Reselect it."
                                        .to_owned(),
                                );
                                break;
                            }
                            Err(error) => {
                                failure = Some(error);
                                break;
                            }
                        };
                        let current = match crate::session::read_files(
                            &session, board, column, item, 0, &executor,
                        )
                        .await
                        {
                            Ok(current) => current,
                            Err(error) => {
                                failure = Some(crate::home::reason(&error).to_owned());
                                break;
                            }
                        };
                        let input = UploadColumnFile::new(
                            Uuid::new_v4(),
                            selected.name().to_owned(),
                            bytes,
                            current.item_revision,
                            match current.column_revision {
                                Some(revision) => revision,
                                None => {
                                    failure = Some(
                                        crate::home::reason(
                                            &boardcraft_mobile_edit_client::EditError::Transport,
                                        )
                                        .to_owned(),
                                    );
                                    break;
                                }
                            },
                        );
                        if let Err(error) = crate::session::upload_file(
                            &session, board, column, item, input, &executor,
                        )
                        .await
                        {
                            failure = Some(crate::home::reason(&error).to_owned());
                            break;
                        }
                    }
                }
                Ok(None) => {}
                Err(error) => failure = Some(error),
            }
            let _ = screen.update_in(cx, |screen, window, cx| {
                screen.uploading = false;
                screen.file_upload = None;
                screen.file_error = failure.map(SharedString::from);
                screen.load_files(window, cx);
                screen.reload(window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn set_desktop_close_label(&mut self, label: &'static str, cx: &mut Context<Self>) {
        self.desktop_close_label = label;
        cx.notify();
    }

    pub(crate) fn set_safe_area(&mut self, top: Pixels, bottom: Pixels, cx: &mut Context<Self>) {
        self.safe_top = top;
        self.safe_bottom = bottom;
        cx.notify();
    }

    pub(crate) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.failed = false;
        self.message = "Loading item…".into();
        self.generation += 1;
        let generation = self.generation;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        self.request = Some(cx.spawn_in(window, async move |screen, cx| {
            let result = session.connection_preview(board, item).await;
            let _ = screen.update_in(cx, |screen, window, cx| {
                if screen.generation != generation {
                    return;
                }
                screen.loading = false;
                match result {
                    Ok(preview) => {
                        let actor = preview.columns.actor_id;
                        screen.updates.update(cx, |updates, cx| {
                            updates.set_actor(actor, window, cx);
                            updates.set_context(preview.item_name.clone(), preview.board_name.clone(), preview.people.clone(), cx);
                        });
                        if preview.columns.cells.iter().any(|cell| matches!(&cell.value, boardcraft_mobile_edit_client::CellValue::TimeTracking(value) if value.running_since.is_some())) {
                            screen.time_tick.get_or_insert_with(|| crate::groups::timer_tick(cx));
                        } else {
                            screen.time_tick = None;
                        }
                        screen.preview = Some(preview);
                        screen.message = SharedString::default();
                        screen.failed = false;
                        if matches!(screen.tab, ItemTab::Files) {
                            screen.load_files(window, cx);
                        } else if matches!(screen.tab, ItemTab::Updates) || !screen.desktop {
                            screen.updates.update(cx, |updates, cx| updates.refresh(window, cx));
                        }
                    }
                    Err(error) => {
                        let reason = crate::home::reason(&error);
                        screen.failed = true;
                        screen.message = if screen.preview.is_some() {
                            format!("Could not refresh this item. {reason}").into()
                        } else {
                            reason.to_owned().into()
                        };
                    }
                }
                window.refresh();
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn current_title(&self) -> String {
        self.preview
            .as_ref()
            .map_or_else(|| self.title.clone(), |preview| preview.item_name.clone())
    }

    fn breadcrumb(&self) -> Option<String> {
        let preview = self.preview.as_ref()?;
        let mut parts = Vec::new();
        if let Some(workspace) = &self.workspace {
            parts.push(workspace.clone());
        }
        if !preview.board_name.is_empty() {
            parts.push(preview.board_name.clone());
        }
        if !preview.group_name.is_empty() {
            parts.push(preview.group_name.clone());
        }
        (!parts.is_empty()).then(|| parts.join(" › "))
    }

    fn open_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.weak_entity();
        window.open_sheet_at(Placement::Bottom, cx, move |sheet, _, _| {
            let activity = owner.clone();
            let reload = owner.clone();
            sheet
                .title("Item")
                .size(px(300.))
                .rounded(px(24.))
                .overflow_hidden()
                .overlay_closable(true)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .pb(px(24.))
                        .child(
                            Button::new("mobile-item-sheet-activity")
                                .label("Activity")
                                .w_full()
                                .on_click(move |_, window, cx| {
                                    let _ = activity.update(cx, |screen, cx| {
                                        cx.emit(ItemScreenEvent::OpenActivity {
                                            board: screen.board,
                                            item: screen.item,
                                            title: screen.current_title(),
                                        });
                                    });
                                    window.close_sheet(cx);
                                }),
                        )
                        .child(
                            Button::new("mobile-item-sheet-reload")
                                .label("Reload item")
                                .w_full()
                                .on_click(move |_, window, cx| {
                                    let _ =
                                        reload.update(cx, |screen, cx| screen.reload(window, cx));
                                    window.close_sheet(cx);
                                }),
                        )
                        .child(
                            Button::new("mobile-item-sheet-close")
                                .label("Close")
                                .w_full()
                                .on_click(move |_, window, cx| window.close_sheet(cx)),
                        ),
                )
        });
    }

    fn retry(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("mobile-item-retry")
            .test_support()
            .role(Role::Button)
            .aria_label("Retry item")
            .flex()
            .items_center()
            .justify_center()
            .h(px(44.))
            .px(px(24.))
            .rounded(px(22.))
            .bg(cx.theme().selection)
            .text_size(px(15.))
            .text_color(cx.theme().primary)
            .child("Retry")
            .on_click(cx.listener(|screen, _, window, cx| screen.reload(window, cx)))
    }

    fn state_layer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut layer = div()
            .id("mobile-item-state")
            .test_support()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .p(px(24.));
        if self.loading {
            layer = layer.child(Spinner::new().color(cx.theme().primary)).child(
                div()
                    .id("mobile-item-loading")
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Loading item…")
                    .text_size(px(14.))
                    .text_color(cx.theme().muted_foreground)
                    .child("Loading item…"),
            );
        } else {
            layer = layer.child(
                div()
                    .id("mobile-item-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(self.message.clone())
                    .text_size(px(14.))
                    .text_color(cx.theme().muted_foreground)
                    .text_center()
                    .child(self.message.clone()),
            );
        }
        if self.failed {
            layer = layer.child(self.retry(cx));
        }
        layer
    }

    fn feedback(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = div()
            .id("mobile-item-feedback")
            .test_support()
            .aria_label(self.message.clone())
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(32.));
        if self.loading {
            row = row.child(Spinner::new().color(cx.theme().primary));
        }
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.))
                .text_color(cx.theme().muted_foreground)
                .child(self.message.clone()),
        );
        if self.failed {
            row = row.child(self.retry(cx));
        }
        row
    }

    fn columns_body(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(preview) = &self.preview else {
            return div().into_any_element();
        };
        if preview.columns.columns.is_empty() {
            return div()
                .text_size(px(14.))
                .text_color(cx.theme().muted_foreground)
                .child("This board has no columns to show.")
                .into_any_element();
        }
        let personal = self.session.user_presentation();
        let mut list = div().flex().flex_col().gap(px(33.));
        let selected = self.work_column;
        let columns = preview
            .columns
            .columns
            .iter()
            .filter(|column| Some(column.id) == selected)
            .chain(
                preview
                    .columns
                    .columns
                    .iter()
                    .filter(|column| Some(column.id) != selected),
            );
        for column in columns {
            let value = crate::item_value::display_value(preview, column, &personal, self.desktop);
            let shown = if value.is_empty()
                && matches!(column.kind, ColumnKind::Formula | ColumnKind::Mirror)
                && !self.desktop
            {
                "Not set".to_owned()
            } else if value.is_empty() {
                "—".to_owned()
            } else {
                value
            };
            let column_id = column.id;
            let writable_extraction =
                !self.desktop && preview.can_edit && column.kind == ColumnKind::ExtractInfo;
            let value =
                if let Some(field) = self
                    .extraction
                    .as_ref()
                    .filter(|field| field.column == column_id)
                {
                    self.extraction_field(field, &shown, cx).into_any_element()
                } else {
                    div()
                        .id(SharedString::from(format!("mobile-item-value-{column_id}")))
                        .test_support()
                        .aria_label(shown.clone())
                        .flex()
                        .items_center()
                        .justify_center()
                        .min_h(px(40.))
                        .py(px(6.))
                        .px(px(12.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().accent)
                        .text_size(px(14.))
                        .text_color(cx.theme().foreground)
                        .text_center()
                        .child(if !self.desktop && column.kind == ColumnKind::Location {
                            div()
                                .id(SharedString::from(format!(
                                    "mobile-item-location-text-{column_id}"
                                )))
                                .test_support()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .child(shown)
                                .into_any_element()
                        } else {
                            shown.into_any_element()
                        })
                        .when(writable_extraction, |field| {
                            field.role(Role::Button).on_click(cx.listener(
                                move |screen, _, w, cx| screen.edit_extraction(column_id, w, cx),
                            ))
                        })
                        .into_any_element()
                };
            list = list.child(
                div()
                    .id(SharedString::from(format!(
                        "mobile-item-field-{}",
                        column.id
                    )))
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(cx.theme().muted_foreground)
                            .child(column.title.clone()),
                    )
                    .child(value)
                    .when(
                        !self.desktop
                            && matches!(
                                column.kind,
                                ColumnKind::CreationLog
                                    | ColumnKind::LastUpdated
                                    | ColumnKind::ProgressTracking
                                    | ColumnKind::Formula
                                    | ColumnKind::Mirror
                                    | ColumnKind::TimeTracking
                                    | ColumnKind::Dependency
                            ),
                        |field| {
                            let notice = match column.kind {
                                ColumnKind::ProgressTracking => {
                                    "Change the selected Status values to update progress."
                                }
                                ColumnKind::Formula => {
                                    "Calculated from other columns; edit its inputs to change it."
                                }
                                ColumnKind::Mirror => {
                                    "Open the Mirror cell on the board to edit a linked value."
                                }
                                ColumnKind::TimeTracking => {
                                    "Open the board timer to start, pause or edit sessions."
                                }
                                ColumnKind::Dependency => {
                                    "Open the Dependency cell on the board to choose predecessors."
                                }
                                _ => "This column is read-only here.",
                            };
                            field.child(
                                div()
                                    .id(SharedString::from(format!(
                                        "mobile-item-read-only-{}",
                                        column.id
                                    )))
                                    .test_support()
                                    .aria_label(notice)
                                    .text_size(px(12.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(notice),
                            )
                        },
                    ),
            );
        }
        list.into_any_element()
    }

    fn files_body(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(preview) = &self.preview else {
            return div().into_any_element();
        };
        let can_edit = preview.can_edit;
        let total: u64 = self
            .files
            .iter()
            .filter_map(|group| group.page.as_ref().map(|page| page.total_count))
            .sum();
        if self.files_loaded && total == 0 && self.files.iter().all(|group| group.error.is_none()) {
            let first = self.files_columns().first().map(|(column, _)| *column);
            return div()
                .id("mobile-item-files-empty")
                .test_support()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .py(px(40.))
                .px(px(8.))
                .child(
                    div()
                        .id("mobile-item-files-title")
                        .test_support()
                        .aria_label(FILES_EMPTY_TITLE)
                        .text_size(px(18.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(cx.theme().foreground)
                        .text_center()
                        .child(FILES_EMPTY_TITLE),
                )
                .child(
                    div()
                        .id("mobile-item-files-body")
                        .test_support()
                        .aria_label(FILES_EMPTY_BODY)
                        .max_w(px(340.))
                        .text_size(px(14.))
                        .text_color(cx.theme().muted_foreground)
                        .text_center()
                        .child(FILES_EMPTY_BODY),
                )
                .when(can_edit && first.is_some(), |body| {
                    let column = first.unwrap();
                    body.child(
                        Button::new("mobile-item-files-add")
                            .label("Upload file")
                            .on_click(cx.listener(move |screen, _, window, cx| {
                                screen.upload_to_column(column, window, cx)
                            })),
                    )
                })
                .into_any_element();
        }
        let mut body = div()
            .id("mobile-item-files")
            .test_support()
            .flex()
            .flex_col()
            .gap(px(16.));
        if let Some(error) = &self.file_error {
            body = body.child(
                div()
                    .id("mobile-item-files-error")
                    .role(Role::Alert)
                    .test_support()
                    .text_size(px(13.))
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        let upload_column = self.files_columns().first().map(|(column, _)| *column);
        for group in &self.files {
            let column = self.item;
            let title = group.title.clone();
            let page = group.page.as_ref();
            let count = page.map_or(0, |page| page.total_count);
            let detail = if count == 1 {
                "1 file".to_owned()
            } else {
                format!("{count} files")
            };
            body = body.child(
                div()
                    .id(SharedString::from(format!("mobile-item-file-{column}")))
                    .test_support()
                    .aria_label(SharedString::from(if page.is_some() {
                        format!("{title} · {detail}")
                    } else {
                        title.clone()
                    }))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(cx.theme().muted_foreground)
                            .child(if page.is_some() {
                                format!("{title} · {detail}")
                            } else {
                                title.clone()
                            }),
                    )
                    .when(can_edit && upload_column.is_some(), |header| {
                        let column = upload_column.unwrap();
                        header.child(
                            Button::new(SharedString::from(format!(
                                "mobile-item-files-add-{column}"
                            )))
                            .small()
                            .label("Upload file")
                            .disabled(self.uploading)
                            .on_click(cx.listener(
                                move |screen, _, window, cx| {
                                    screen.upload_to_column(column, window, cx)
                                },
                            )),
                        )
                    }),
            );
            if let Some(error) = &group.error {
                body = body.child(
                    div()
                        .id(SharedString::from(format!(
                            "mobile-item-file-error-{column}"
                        )))
                        .role(Role::Alert)
                        .test_support()
                        .text_size(px(13.))
                        .text_color(cx.theme().danger)
                        .child(error.clone())
                        .child(
                            Button::new("mobile-item-files-retry")
                                .ghost()
                                .label("Retry")
                                .on_click(cx.listener(|screen, _, window, cx| {
                                    screen.load_files(window, cx)
                                })),
                        ),
                );
                continue;
            }
            let Some(page) = page else {
                body = body.child(
                    div()
                        .text_size(px(13.))
                        .text_color(cx.theme().muted_foreground)
                        .child("Loading files…"),
                );
                continue;
            };
            if page.files.is_empty() {
                body = body.child(
                    div()
                        .text_size(px(13.))
                        .text_color(cx.theme().muted_foreground)
                        .child("No files in this item."),
                );
            }
            for file in &page.files {
                let file = file.clone();
                let file_for_open = file.clone();
                let id = file.id;
                let source = if file.post_id.is_some() {
                    "Update source"
                } else {
                    "Files gallery"
                };
                body = body.child(
                    div()
                        .id(SharedString::from(format!("mobile-item-file-entry-{id}")))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .p(px(10.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "mobile-item-file-open-{id}"
                                    )))
                                    .ghost()
                                    .label(file.name.clone())
                                    .on_click(cx.listener(move |screen, _, window, cx| {
                                        screen.open_file_preview(&file_for_open, window, cx)
                                    })),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{} · {source} · V1",
                                            crate::groups::files::format_file_size(file.size)
                                        )),
                                ),
                        ),
                );
            }
        }
        body.into_any_element()
    }

    fn item_card_body(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("mobile-item-card")
            .test_support()
            .aria_label(ITEM_CARD_MESSAGE)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .p(px(24.))
            .child(
                div()
                    .max_w(px(335.))
                    .text_size(px(16.))
                    .text_color(cx.theme().muted_foreground)
                    .text_center()
                    .child(ITEM_CARD_MESSAGE),
            )
    }

    fn tab_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.tab {
            ItemTab::Columns => self.columns_body(cx).into_any_element(),
            ItemTab::Updates => self.updates.clone().into_any_element(),
            ItemTab::Files => self.files_body(cx).into_any_element(),
            ItemTab::ItemCard => self.item_card_body(cx).into_any_element(),
        }
    }

    fn item_pane(&mut self, rich_mobile: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.current_title();
        let updates_label = self.updates.read(cx).count().map_or_else(
            || "Updates".to_owned(),
            |count| format!("Updates / {count}"),
        );
        let updates_selected = if rich_mobile {
            !self.rich_files
        } else {
            self.tab == ItemTab::Updates
        };
        let body = if self.preview.is_none() {
            self.state_layer(cx).into_any_element()
        } else if rich_mobile {
            if self.rich_files {
                self.files_body(cx).into_any_element()
            } else {
                self.updates.clone().into_any_element()
            }
        } else {
            self.tab_body(cx)
        };
        let tab = |id, label, kind| {
            Button::new(id).ghost().label(label).on_click(cx.listener(
                move |view, _, window, cx| {
                    view.scroll.set_offset(Default::default());
                    if rich_mobile {
                        view.rich_files = kind == ItemTab::Files;
                        if view.rich_files {
                            view.load_files(window, cx);
                        }
                        cx.notify();
                    } else {
                        view.select_tab(kind, window, cx);
                    }
                },
            ))
        };
        div()
            .id("desktop-my-work-item")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .border_l_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(20.))
                    .pt(px(24.))
                    .px(px(18.))
                    .pb(px(12.))
                    .min_h(px(98.))
                    .child(
                        Button::new(if rich_mobile {
                            "mobile-rich-close"
                        } else {
                            "desktop-my-work-item-close"
                        })
                        .ghost()
                        .label("×")
                        .w(px(25.))
                        .h(px(34.))
                        .p_0()
                        .text_size(px(24.))
                        .accessibility_label(if rich_mobile {
                            "Close item panel"
                        } else {
                            self.desktop_close_label
                        })
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ItemScreenEvent::ClosePane))),
                    )
                    .child(
                        div()
                            .id("desktop-item-title")
                            .role(Role::Heading)
                            .aria_label(title.clone())
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(24.))
                            .line_height(gpui_kit::relative(1.4))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .id("item-pane-tabs")
                    .overflow_x_scroll()
                    .child(tab(
                        if rich_mobile {
                            "mobile-rich-updates"
                        } else {
                            "desktop-item-updates"
                        },
                        updates_label,
                        ItemTab::Updates,
                    ))
                    .child(tab(
                        if rich_mobile {
                            "mobile-rich-files"
                        } else {
                            "desktop-item-files"
                        },
                        "Files".to_owned(),
                        ItemTab::Files,
                    ))
                    .child(
                        Button::new("desktop-item-activity")
                            .ghost()
                            .label("Activity Log")
                            .on_click(cx.listener(|screen, _, _, cx| {
                                cx.emit(ItemScreenEvent::OpenActivity {
                                    board: screen.board,
                                    item: screen.item,
                                    title: screen.current_title(),
                                });
                            })),
                    ),
            )
            .children(
                (self.preview.is_some() && !self.message.is_empty()).then(|| self.feedback(cx)),
            )
            .child(
                div()
                    .id("desktop-item-scroll")
                    .flex_1()
                    .min_h_0()
                    .when(updates_selected, |body| body.flex().flex_col())
                    .pt(px(30.))
                    .px(px(16.))
                    .pb(px(60.))
                    .track_scroll(&self.scroll)
                    .when(!updates_selected, |body| body.overflow_y_scroll())
                    .child(body),
            )
    }

    fn mobile_rich_item(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.current_title();
        let pane = self.item_pane(true, cx).into_any_element();
        div()
            .id("mobile-rich-item")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .pt(self.safe_top)
            .pb(self.safe_bottom)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(64.))
                    .px_4()
                    .gap_2()
                    .child(
                        Button::new("mobile-rich-back")
                            .ghost()
                            .label("←")
                            .accessibility_label("Go back")
                            .on_click(cx.listener(|screen, _, window, cx| {
                                screen.dismiss_updates(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(20.))
                            .child(title.clone()),
                    )
                    .child(
                        Button::new("mobile-rich-options")
                            .ghost()
                            .label("⋯")
                            .accessibility_label("Item options")
                            .on_click(
                                cx.listener(|screen, _, window, cx| {
                                    screen.open_options(window, cx)
                                }),
                            ),
                    ),
            )
            .child(div().flex_1().min_h_0().child(pane))
    }
}

impl Render for ItemScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.desktop {
            return self.item_pane(false, cx).into_any_element();
        }
        if self.updates.read(cx).rich_composing() {
            return self.mobile_rich_item(cx).into_any_element();
        }
        if self.updates.read(cx).composing() {
            return div()
                .id("mobile-item-composer")
                .flex()
                .flex_col()
                .size_full()
                .min_h_0()
                .pt(self.safe_top)
                .pb(self.safe_bottom)
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .child(self.updates.clone())
                .into_any_element();
        }
        let title = self.current_title();
        let breadcrumb = self.breadcrumb();
        let state_loading = self.loading && self.preview.is_none();
        let state_error = self.failed && self.preview.is_none();
        let feedback_visible = self.preview.is_some() && !self.message.is_empty();
        let show_dock = self.preview.is_some()
            && self.extraction.is_none()
            && !(self.tab == ItemTab::Updates && self.updates.read(cx).has_thread())
            && !window.has_active_sheet(cx)
            && !window.has_active_dialog(cx);
        let can_write = self.updates.read(cx).write_permission().unwrap_or_else(|| {
            self.preview
                .as_ref()
                .is_some_and(|preview| preview.can_edit)
        });
        let dock_palette = crate::home::Palette::from_theme(cx);

        let mut header = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(16.))
            .pt(px(2.))
            .pb(px(10.))
            .child(
                div()
                    .id("mobile-item-name")
                    .test_support()
                    .aria_label(title.clone())
                    .w_full()
                    .min_w_0()
                    .text_size(px(26.))
                    .line_height(px(34.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(cx.theme().foreground)
                    .child(title),
            );
        if self.preview.is_some() {
            header = header.child(
                div()
                    .id("mobile-item-freshness")
                    .test_support()
                    .h(px(16.))
                    .text_size(px(11.))
                    .text_color(cx.theme().muted_foreground)
                    .child("Up to date"),
            );
        }
        if let Some(breadcrumb) = breadcrumb {
            header = header.child(
                div()
                    .id("mobile-item-breadcrumb")
                    .test_support()
                    .aria_label(breadcrumb.clone())
                    .flex()
                    .items_center()
                    .max_w_full()
                    .min_w_0()
                    .rounded(px(12.))
                    .bg(cx.theme().muted)
                    .px(px(12.))
                    .py(px(6.))
                    .text_size(px(13.))
                    .text_color(cx.theme().muted_foreground)
                    .child(div().truncate().child(breadcrumb)),
            );
        }
        if feedback_visible {
            header = header.child(self.feedback(cx));
        }

        let mut tabs = div()
            .id("mobile-item-tabs")
            .mx(px(16.))
            .flex()
            .gap(px(2.))
            .p(px(3.))
            .rounded(px(12.))
            .bg(cx.theme().muted)
            .overflow_x_scroll();
        for tab in ItemTab::ALL {
            let selected = self.tab == tab;
            tabs = tabs.child(
                div()
                    .id(tab.id())
                    .test_support()
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!("{} tab", tab.label())))
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(16.))
                    .py(px(10.))
                    .rounded(px(20.))
                    .bg(if selected {
                        cx.theme().selection
                    } else {
                        cx.theme().background.opacity(0.)
                    })
                    .text_size(px(15.))
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(cx.theme().foreground)
                    .child(tab.label())
                    .on_click(cx.listener(move |screen, _, window, cx| {
                        if screen.tab != tab {
                            screen.scroll.set_offset(Default::default());
                            screen.select_tab(tab, window, cx);
                        }
                    })),
            );
        }

        let body = if self.tab == ItemTab::ItemCard {
            self.item_card_body(cx).into_any_element()
        } else if state_loading || state_error {
            self.state_layer(cx).into_any_element()
        } else {
            self.tab_body(cx)
        };

        div()
            .id("mobile-item")
            .test_support()
            .relative()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .min_h_0()
            .pt(self.safe_top)
            .pb(self.safe_bottom)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(64.))
                    .pl(px(4.))
                    .pr(px(12.))
                    .child(
                        div()
                            .id("mobile-item-back")
                            .test_support()
                            .role(Role::Button)
                            .aria_label("Go back")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(48.))
                            .text_size(px(24.))
                            .text_color(cx.theme().foreground)
                            .child("←")
                            .on_click(cx.listener(|screen, _, window, cx| {
                                if !screen.dismiss_updates(window, cx) {
                                    cx.emit(ItemScreenEvent::Close);
                                }
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("mobile-item-more")
                            .test_support()
                            .role(Role::Button)
                            .aria_label("Item options")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(48.))
                            .text_size(px(24.))
                            .text_color(cx.theme().foreground)
                            .child("⋯")
                            .on_click(
                                cx.listener(|screen, _, window, cx| {
                                    screen.open_options(window, cx)
                                }),
                            ),
                    ),
            )
            .child(header)
            .child(tabs)
            .child(
                div()
                    .id("mobile-item-body")
                    .flex_1()
                    .min_h_0()
                    .when(self.tab == ItemTab::Updates, |body| body.flex().flex_col())
                    .when(self.tab != ItemTab::Updates, |body| {
                        body.overflow_y_scroll()
                    })
                    .track_scroll(&self.scroll)
                    .px(px(16.))
                    .pt(px(8.))
                    .pb(px(if show_dock { 102. } else { 24. }))
                    .child(body),
            )
            .when(show_dock, |screen| {
                screen.child(
                    div()
                        .absolute()
                        .bottom(self.safe_bottom)
                        .left_0()
                        .right_0()
                        .px(px(12.))
                        .pt(px(6.))
                        .pb(px(12.))
                        .child(
                            Button::new(if self.tab == ItemTab::Updates {
                                "updates-write"
                            } else {
                                "mobile-item-write-update"
                            })
                            .ghost()
                            .accessibility_label("Write an update")
                            .w_full()
                            .h(px(67.9))
                            .px(px(10.))
                            .pr(px(20.))
                            .gap(px(12.))
                            .rounded(px(34.))
                            .border_1()
                            .border_color(dock_palette.outline)
                            .bg(dock_palette.raised)
                            .shadow_md()
                            .opacity(if can_write { 1. } else { 0.6 })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .size(px(48.))
                                    .rounded_full()
                                    .bg(dock_palette.surface)
                                    .text_size(px(24.))
                                    .text_color(dock_palette.secondary)
                                    .child("+"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_left()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(dock_palette.secondary)
                                    .child("Write an update"),
                            )
                            .on_click(cx.listener(
                                move |screen, _, window, cx| {
                                    if !can_write {
                                        window.push_notification(
                                            "A viewer cannot write updates on this board.",
                                            cx,
                                        );
                                        return;
                                    }
                                    screen
                                        .updates
                                        .update(cx, |updates, cx| updates.write_update(window, cx));
                                },
                            )),
                        ),
                )
            })
            .into_any_element()
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use crate::automation::{AutomationFuture, AutomationTransport};
    use crate::session::{BoardFuture, ColumnSaveFuture, Session};
    use boardcraft_mobile_edit_client::{
        ArchiveRead, AutomationCatalog, AutomationHistory, AutomationRule, BoardColumn,
        ButtonOutcome, CellEdit, ColumnTable, CreateColumn, DirectoryUser, FileEntry, FilePage,
        LinkValue, MainTableRead, NameEdit, RecoveryRequest, RemoveColumnFile, ReorderColumns,
        SaveAutomationRule, SaveBoardConnections, SaveDropdownOptions, SavedItem, SavedStatusLabel,
        SetColumnState, StatusCell, StatusChoice, StatusEdit, StatusLabelEdit, StatusLabels,
        StatusTable, UploadColumnFile, UserPresentation,
    };
    use gpui_kit::{
        AnyWindowHandle, AppContext, Bounds, Entity, TestAppContext, WindowBounds, WindowOptions,
        px, size,
        test::{TestQueryExt, TestWindowExt},
    };
    use std::{
        cell::{Cell, RefCell},
        collections::VecDeque,
        rc::Rc,
    };

    type FixtureResult = Result<ConnectionPreview, boardcraft_mobile_edit_client::EditError>;

    fn unavailable<T: 'static>() -> BoardFuture<T> {
        Box::pin(async { Err(boardcraft_mobile_edit_client::EditError::Transport) })
    }

    #[derive(Clone)]
    struct Fixture {
        responses: Rc<RefCell<VecDeque<FixtureResult>>>,
        calls: Rc<Cell<usize>>,
        files: Rc<RefCell<Vec<FileEntry>>>,
        conversation: Rc<RefCell<boardcraft_mobile_edit_client::ConversationPage>>,
        fail_post: Rc<Cell<bool>>,
        posted: Rc<RefCell<Vec<boardcraft_mobile_edit_client::SavePost>>>,
        drafts: Rc<RefCell<HashMap<String, String>>>,
        draft_gate: Rc<RefCell<Option<futures::channel::oneshot::Receiver<()>>>>,
        picked_files: Rc<RefCell<Option<Vec<crate::session::SelectedFile>>>>,
    }

    impl Fixture {
        fn new(responses: impl IntoIterator<Item = FixtureResult>) -> Self {
            Self {
                responses: Rc::new(RefCell::new(responses.into_iter().collect())),
                calls: Rc::new(Cell::new(0)),
                files: Rc::new(RefCell::new(Vec::new())),
                conversation: Rc::new(RefCell::new(
                    boardcraft_mobile_edit_client::ConversationPage {
                        board_id: Uuid::from_u128(BOARD),
                        item_id: Uuid::from_u128(ITEM),
                        item_revision: 1,
                        total_count: 0,
                        offset: 0,
                        has_more: false,
                        can_write: true,
                        posts: Vec::new(),
                    },
                )),
                fail_post: Rc::new(Cell::new(false)),
                posted: Rc::new(RefCell::new(Vec::new())),
                drafts: Rc::new(RefCell::new(HashMap::new())),
                draft_gate: Rc::new(RefCell::new(None)),
                picked_files: Rc::new(RefCell::new(None)),
            }
        }
    }

    impl AutomationTransport for Fixture {
        fn catalog(&self, _: Uuid) -> AutomationFuture<AutomationCatalog> {
            unavailable()
        }
        fn rules(&self, _: Uuid, _: bool, _: i64) -> AutomationFuture<Vec<AutomationRule>> {
            unavailable()
        }
        fn history(
            &self,
            _: Uuid,
            _: Option<String>,
            _: i64,
        ) -> AutomationFuture<AutomationHistory> {
            unavailable()
        }
        fn save(&self, _: Uuid, _: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
            unavailable()
        }
        fn set_enabled(
            &self,
            _: Uuid,
            _: String,
            _: i64,
            _: bool,
        ) -> AutomationFuture<AutomationRule> {
            unavailable()
        }
        fn set_archived(
            &self,
            _: Uuid,
            _: String,
            _: i64,
            _: bool,
        ) -> AutomationFuture<AutomationRule> {
            unavailable()
        }
    }

    impl crate::session::BoardTransport for Fixture {
        fn read_conversation(
            &self,
            _: Uuid,
            _: Uuid,
            _: u32,
        ) -> BoardFuture<boardcraft_mobile_edit_client::ConversationPage> {
            let page = self.conversation.borrow().clone();
            Box::pin(async move { Ok(page) })
        }
        fn save_post(
            &self,
            _: Uuid,
            _: Uuid,
            input: boardcraft_mobile_edit_client::SavePost,
        ) -> BoardFuture<boardcraft_mobile_edit_client::ConversationPage> {
            self.posted.borrow_mut().push(input.clone());
            if self.fail_post.get() {
                return unavailable();
            }
            let mut page = self.conversation.borrow_mut();
            if page.posts.iter().any(|post| post.id == input.id)
                && input.item_revision != page.item_revision
            {
                return Box::pin(async { Err(boardcraft_mobile_edit_client::EditError::Conflict) });
            }
            if let Some(post) = page.posts.iter_mut().find(|post| post.id == input.id) {
                post.body = input.body;
                post.body_format = input.body_format;
                post.mention_ids = input.mention_ids;
                post.edited = true;
                post.files.extend(input.attachments.iter().map(|file| {
                    FileEntry::new(
                        file.id,
                        file.name.clone(),
                        file.content.len() as u64,
                        "application/octet-stream".into(),
                        Uuid::from_u128(900),
                        "2026-12-12T00:00:00Z".into(),
                        Some(input.id),
                        true,
                    )
                }));
            } else {
                page.posts
                    .push(boardcraft_mobile_edit_client::ConversationPost {
                        id: input.id,
                        parent_id: input.parent_id,
                        author_id: Uuid::from_u128(900),
                        author_name: "Review Team".into(),
                        body: input.body,
                        body_format: input.body_format,
                        mention_ids: input.mention_ids,
                        files: input
                            .attachments
                            .iter()
                            .map(|file| {
                                FileEntry::new(
                                    file.id,
                                    file.name.clone(),
                                    file.content.len() as u64,
                                    "application/octet-stream".into(),
                                    Uuid::from_u128(900),
                                    "2026-12-12T00:00:00Z".into(),
                                    Some(input.id),
                                    true,
                                )
                            })
                            .collect(),
                        created_at: "2026-12-12T00:00:00Z".into(),
                        edited: false,
                        pinned: false,
                        can_edit: true,
                        reactions: Vec::new(),
                    });
                if input.parent_id.is_none() {
                    page.total_count += 1;
                }
            }
            page.item_revision += 1;
            let page = page.clone();
            Box::pin(async move { Ok(page) })
        }
        fn connection_preview(&self, _: Uuid, _: Uuid) -> BoardFuture<ConnectionPreview> {
            self.calls.set(self.calls.get() + 1);
            let next = self
                .responses
                .borrow_mut()
                .pop_front()
                .unwrap_or(Err(boardcraft_mobile_edit_client::EditError::Transport));
            Box::pin(async move { next })
        }
        fn table(&self, _: Uuid) -> BoardFuture<MainTableRead> {
            unavailable()
        }
        fn command(
            &self,
            _: Uuid,
            _: boardcraft_mobile_edit_client::TableCommand,
        ) -> BoardFuture<()> {
            unavailable()
        }
        fn recovery(&self, _: Uuid, _: RecoveryRequest) -> BoardFuture<ArchiveRead> {
            unavailable()
        }
        fn name_for_retry(&self, _: Uuid, _: Uuid) -> BoardFuture<SavedItem> {
            unavailable()
        }
        fn rename(&self, _: Uuid, _: Uuid, _: NameEdit) -> BoardFuture<SavedItem> {
            unavailable()
        }
        fn read_status(&self, _: Uuid) -> BoardFuture<StatusTable> {
            unavailable()
        }
        fn set_status(&self, _: Uuid, _: Uuid, _: Uuid, _: StatusEdit) -> BoardFuture<StatusCell> {
            unavailable()
        }
        fn read_status_labels(&self, _: Uuid, _: Uuid) -> BoardFuture<StatusLabels> {
            unavailable()
        }
        fn save_status_label(
            &self,
            _: Uuid,
            _: Uuid,
            _: String,
            _: StatusLabelEdit,
        ) -> BoardFuture<SavedStatusLabel> {
            unavailable()
        }
        fn read_label_draft(&self, key: String) -> BoardFuture<Option<String>> {
            let value = self.drafts.borrow().get(&key).cloned();
            Box::pin(async move { Ok(value) })
        }
        fn update_label_draft(
            &self,
            key: String,
            expected: Option<String>,
            wanted: Option<String>,
        ) -> BoardFuture<bool> {
            let drafts = self.drafts.clone();
            let gate = self.draft_gate.borrow_mut().take();
            Box::pin(async move {
                if let Some(gate) = gate {
                    let _ = gate.await;
                }
                let mut drafts = drafts.borrow_mut();
                let equal = drafts.get(&key) == expected.as_ref();
                if equal {
                    if let Some(wanted) = wanted {
                        drafts.insert(key, wanted);
                    } else {
                        drafts.remove(&key);
                    }
                }
                Ok(equal)
            })
        }
        fn read_columns(&self, _: Uuid) -> BoardFuture<ColumnTable> {
            unavailable()
        }
        fn create_column(&self, _: Uuid, _: CreateColumn) -> ColumnSaveFuture {
            Box::pin(async { Err(boardcraft_mobile_edit_client::EditError::Transport.into()) })
        }
        fn reorder_columns(&self, _: Uuid, _: ReorderColumns) -> BoardFuture<ColumnTable> {
            unavailable()
        }
        fn set_column_state(
            &self,
            _: Uuid,
            _: Uuid,
            _: SetColumnState,
        ) -> BoardFuture<ColumnTable> {
            unavailable()
        }
        fn save_dropdown_options(
            &self,
            _: Uuid,
            _: Uuid,
            _: SaveDropdownOptions,
        ) -> BoardFuture<ColumnTable> {
            unavailable()
        }
        fn run_button(&self, _: Uuid, _: Uuid, _: Uuid, _: Uuid) -> BoardFuture<ButtonOutcome> {
            unavailable()
        }
        fn list_users(&self, _: String) -> BoardFuture<Vec<DirectoryUser>> {
            unavailable()
        }
        fn list_tags(&self, _: Uuid, _: String) -> BoardFuture<Vec<String>> {
            unavailable()
        }
        fn save_cell(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: CellEdit,
        ) -> BoardFuture<boardcraft_mobile_edit_client::TypedCell> {
            unavailable()
        }
        fn read_files(&self, _: Uuid, _: Uuid, _: Uuid, _: u32) -> BoardFuture<FilePage> {
            unavailable()
        }
        fn read_item_files(&self, board: Uuid, item: Uuid, offset: u32) -> BoardFuture<FilePage> {
            let files = self.files.borrow().clone();
            Box::pin(async move {
                Ok(FilePage::new_item(
                    board,
                    item,
                    1,
                    files.len() as u64,
                    files,
                    false,
                    offset,
                ))
            })
        }
        fn read_item_file(&self, _: Uuid, _: Uuid, _: Uuid) -> BoardFuture<Vec<u8>> {
            Box::pin(async { Ok(b"form attachment".to_vec()) })
        }
        fn upload_file(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: UploadColumnFile,
        ) -> BoardFuture<FileEntry> {
            unavailable()
        }
        fn remove_file(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: RemoveColumnFile,
        ) -> BoardFuture<()> {
            unavailable()
        }
        fn read_file(&self, _: Uuid, _: Uuid, _: Uuid, _: Uuid) -> BoardFuture<Vec<u8>> {
            unavailable()
        }
        fn stored_cell_drafts(
            &self,
            _: Uuid,
            _: Uuid,
        ) -> BoardFuture<Vec<crate::session::StoredCellDraft>> {
            unavailable()
        }
        fn connection_boards(
            &self,
            _: Uuid,
            _: String,
            _: u32,
        ) -> BoardFuture<boardcraft_mobile_edit_client::ConnectionBoardPage> {
            unavailable()
        }
        fn connection_items(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: String,
            _: u32,
        ) -> BoardFuture<boardcraft_mobile_edit_client::ConnectionItemPage> {
            unavailable()
        }
        fn connection_cell(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
        ) -> BoardFuture<boardcraft_mobile_edit_client::ConnectionCell> {
            unavailable()
        }
        fn save_connections(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: SaveBoardConnections,
        ) -> BoardFuture<boardcraft_mobile_edit_client::ConnectionCell> {
            unavailable()
        }
    }

    const BOARD: u128 = 201;
    const ITEM: u128 = 59;
    const STATUS: u128 = 501;
    const NOTES: u128 = 502;
    const LINKS: u128 = 503;
    const FILES: u128 = 504;

    fn snapshot() -> ConnectionPreview {
        let board = Uuid::from_u128(BOARD);
        let item = Uuid::from_u128(ITEM);
        let actor = Uuid::from_u128(900);
        let column = |id: u128, title: &str, kind, position: i64| BoardColumn {
            legacy_field: None,
            is_imported_connection: false,
            id: Uuid::from_u128(id),
            title: title.into(),
            kind,
            position,
            width: 180,
            revision: 1,
            labels: Vec::new(),
            connection_config: None,
            connected_boards: Vec::new(),
            button: None,
            auto_number: None,
            extraction: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            status_completion: Vec::new(),
        };
        let columns = ColumnTable {
            actor_id: actor,
            user_presentation: UserPresentation::new(
                1,
                boardcraft_mobile_edit_client::UserDateFormat::DayFirst,
                boardcraft_mobile_edit_client::UserTimeFormat::TwentyFourHour,
            ),
            board_revision: 1,
            can_manage: false,
            columns: vec![
                column(
                    STATUS,
                    "Status",
                    boardcraft_mobile_edit_client::ColumnKind::Status,
                    0,
                ),
                column(
                    NOTES,
                    "Notes",
                    boardcraft_mobile_edit_client::ColumnKind::Text,
                    1,
                ),
                column(
                    LINKS,
                    "Link",
                    boardcraft_mobile_edit_client::ColumnKind::Link,
                    2,
                ),
                column(
                    FILES,
                    "Files",
                    boardcraft_mobile_edit_client::ColumnKind::Files,
                    3,
                ),
            ],
            hidden_columns: Vec::new(),
            cells: vec![
                boardcraft_mobile_edit_client::TypedCell {
                    column_id: Uuid::from_u128(STATUS),
                    item_id: item,
                    revision: 1,
                    value: CellValue::Status(Some("done".into())),
                },
                boardcraft_mobile_edit_client::TypedCell {
                    column_id: Uuid::from_u128(NOTES),
                    item_id: item,
                    revision: 1,
                    value: CellValue::Text(Some("Foundation".into())),
                },
                boardcraft_mobile_edit_client::TypedCell {
                    column_id: Uuid::from_u128(LINKS),
                    item_id: item,
                    revision: 1,
                    value: CellValue::Link(Some(LinkValue::new(
                        "https://example.invalid".into(),
                        Some("Spec".into()),
                    ))),
                },
                boardcraft_mobile_edit_client::TypedCell {
                    column_id: Uuid::from_u128(FILES),
                    item_id: item,
                    revision: 1,
                    value: CellValue::Files(2),
                },
            ],
        };
        let labels = vec![StatusLabels {
            actor_id: actor,
            column_id: Uuid::from_u128(STATUS),
            can_edit: false,
            choices: vec![StatusChoice {
                key: "done".into(),
                label: "Done".into(),
                color: "#00c875".into(),
                state: 0,
            }],
        }];
        let mut preview = ConnectionPreview::new(
            board,
            item,
            "Review".into(),
            "Ink".into(),
            "work".into(),
            "Work".into(),
            "#579bfc".into(),
            columns,
            labels,
            Vec::new(),
        );
        preview.can_edit = true;
        preview
    }

    fn visit(cx: &mut TestAppContext, fixture: Fixture) -> (AnyWindowHandle, Entity<ItemScreen>) {
        cx.update(gpui_kit::init);
        let picked_files = fixture.picked_files.clone();
        let session = Session::new(Rc::new(fixture)).with_file_picker(move |_, _| {
            let picked = picked_files.borrow_mut().take();
            Box::pin(async move { Ok(picked) })
        });
        let board = Uuid::from_u128(BOARD);
        let item = Uuid::from_u128(ITEM);
        cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(390.), px(820.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    cx.new(move |cx| {
                        let mut screen = ItemScreen::new(
                            session,
                            board,
                            item,
                            "Published".into(),
                            px(24.),
                            window,
                            cx,
                        );
                        screen.set_workspace(Some("rustday".into()), cx);
                        screen
                    })
                },
            )
            .unwrap()
        })
    }

    fn field_id(id: u128) -> String {
        format!("mobile-item-value-{}", Uuid::from_u128(id))
    }

    #[gpui_kit::test]
    fn form_attachment_without_a_column_opens_the_existing_item_file_preview(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let mut read = snapshot();
        read.columns
            .columns
            .retain(|column| column.kind != ColumnKind::Files);
        read.columns
            .cells
            .retain(|cell| !matches!(cell.value, CellValue::Files(_)));
        let fixture = Fixture::new([Ok(read)]);
        let file = Uuid::from_u128(801);
        fixture.files.borrow_mut().push(FileEntry::new(
            file,
            "response.txt".into(),
            15,
            "application/octet-stream".into(),
            Uuid::from_u128(900),
            "2026-12-11T00:00:00Z".into(),
            None,
            false,
        ));
        let (window, _) = visit(cx, fixture);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("mobile-item-files-empty").is_none());
            assert_eq!(
                window
                    .find(format!("mobile-item-file-{}", Uuid::from_u128(ITEM)))
                    .label(),
                Some("Files · 1 file")
            );
            window.click(format!("mobile-item-file-open-{file}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let preview = window.find("column-file-preview-text");
            assert!(
                gpui_kit::base::test_support::texts(window)
                    .iter()
                    .any(|text| text.path().starts_with(preview.path())
                        && text.text() == "form attachment"
                        && text.visible()),
                "preview={:?}, content={:?}, painted={:?}",
                preview.bounds(),
                window.find("column-file-preview-content").bounds(),
                gpui_kit::base::test_support::texts(window)
                    .iter()
                    .filter(|text| text.path().starts_with(preview.path()))
                    .collect::<Vec<_>>()
            );
            assert!(window.find("column-file-preview-download").visible());
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("column-file-preview-text").is_none());
            assert!(
                window
                    .find(format!("mobile-item-file-open-{file}"))
                    .visible()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn mobile_item_location_wraps_its_exact_address_and_coordinates_at_phone_width(
        cx: &mut TestAppContext,
    ) {
        let mut read = snapshot();
        read.columns.columns[1].kind = ColumnKind::Location;
        read.columns.columns[1].title = "Location".into();
        read.columns.cells[1].value =
            CellValue::Location(Some(boardcraft_mobile_edit_client::LocationValue::new(
                "Brisbane North reception, 123 Long Riverside Avenue, Queensland".into(),
                "-27.45000".into(),
                "+153.024000".into(),
            )));
        let (window, _) = visit(cx, Fixture::new([Ok(read)]));
        cx.run_until_parked();
        cx.simulate_window_resize(window, size(px(360.), px(820.)));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let field = window.find(field_id(NOTES));
            assert_eq!(
                field.label(),
                Some("Brisbane North reception, 123 Long Riverside Avenue, Queensland (-27.45000, +153.024000)")
            );
            let field_bounds = field.bounds();
            let text_bounds = window
                .find(format!("mobile-item-location-text-{}", Uuid::from_u128(NOTES)))
                .bounds();
            assert!(field_bounds.size.height > px(40.));
            assert!(text_bounds.left() >= field_bounds.left());
            assert!(text_bounds.right() <= field_bounds.right());
            assert!(text_bounds.bottom() <= field_bounds.bottom());
            assert!(field_bounds.right() <= px(360.));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn mobile_item_dependency_displays_predecessors_and_board_hint(cx: &mut TestAppContext) {
        use boardcraft_mobile_edit_client::{
            ConnectionBoardChoice, ConnectionCell, ConnectionConfig, ConnectionLink,
        };

        let mut read = snapshot();
        let board = Uuid::from_u128(BOARD);
        let column = &mut read.columns.columns[1];
        column.kind = ColumnKind::Dependency;
        column.title = "Dependency".into();
        column.connection_config = Some(ConnectionConfig::new(vec![board], true));
        column.connected_boards = vec![ConnectionBoardChoice::new(
            board,
            "Demo Tasks".into(),
            "Workspace".into(),
        )];
        read.columns.cells[1].value = CellValue::Dependency(ConnectionCell::new(
            1,
            1,
            vec![ConnectionLink::new(
                Uuid::from_u128(61),
                board,
                "Draft project brief".into(),
                true,
            )],
            1,
            false,
        ));
        let (window, _) = visit(cx, Fixture::new([Ok(read)]));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(field_id(NOTES)).label(),
                Some("Draft project brief")
            );
            assert_eq!(
                window
                    .find(format!("mobile-item-read-only-{}", Uuid::from_u128(NOTES)))
                    .label(),
                Some("Open the Dependency cell on the board to choose predecessors.")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn mobile_item_time_tracking_shows_the_running_state_and_board_hint(cx: &mut TestAppContext) {
        use boardcraft_mobile_edit_client::TimeTrackingValue;

        let mut read = snapshot();
        read.columns.columns[1].kind = ColumnKind::TimeTracking;
        read.columns.columns[1].title = "Time tracking".into();
        read.columns.cells[1].value = CellValue::TimeTracking(TimeTrackingValue {
            completed_seconds: 14,
            running_since: Some("2099-01-01T00:00:00Z".into()),
            running_id: Some(Uuid::from_u128(999)),
        });
        let (window, _) = visit(cx, Fixture::new([Ok(read)]));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(field_id(NOTES)).label(),
                Some("00:00:14 (running)")
            );
            assert_eq!(
                window
                    .find(format!("mobile-item-read-only-{}", Uuid::from_u128(NOTES)))
                    .label(),
                Some("Open the board timer to start, pause or edit sessions.")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn mobile_item_mirror_uses_the_exact_result_and_board_edit_hint(cx: &mut TestAppContext) {
        use boardcraft_mobile_edit_client::MirrorValue;

        let mut read = snapshot();
        read.columns.columns[1].kind = ColumnKind::Mirror;
        read.columns.columns[1].title = "Mirror".into();
        read.columns.cells[1].value = CellValue::Mirror(MirrorValue {
            kind: Some(ColumnKind::Number),
            values: Vec::new(),
            number_result: Some("6.00".into()),
            done_only: false,
            issue: None,
        });
        let (window, _) = visit(cx, Fixture::new([Ok(read)]));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(field_id(NOTES)).label(), Some("6.00"));
            assert_eq!(
                window
                    .find(format!("mobile-item-read-only-{}", Uuid::from_u128(NOTES)))
                    .label(),
                Some("Open the Mirror cell on the board to edit a linked value.")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn mobile_item_formula_distinguishes_exact_text_errors_and_scope(cx: &mut TestAppContext) {
        use boardcraft_mobile_edit_client::FormulaValue;

        for (value, caption) in [
            (
                FormulaValue {
                    applicable: true,
                    number_text: Some("2.00".into()),
                    error: None,
                },
                "2.00",
            ),
            (
                FormulaValue {
                    applicable: true,
                    number_text: None,
                    error: Some("Date has no value.".into()),
                },
                "Error: Date has no value.",
            ),
            (
                FormulaValue {
                    applicable: false,
                    number_text: None,
                    error: None,
                },
                "Not applicable",
            ),
        ] {
            let mut read = snapshot();
            read.columns.columns[1].kind = ColumnKind::Formula;
            read.columns.columns[1].title = "Formula".into();
            read.columns.cells[1].value = CellValue::Formula(value);
            let (window, _) = visit(cx, Fixture::new([Ok(read)]));
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(window.find(field_id(NOTES)).label(), Some(caption));
                assert_eq!(
                    window
                        .find(format!("mobile-item-read-only-{}", Uuid::from_u128(NOTES)))
                        .label(),
                    Some("Calculated from other columns; edit its inputs to change it.")
                );
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn mobile_item_progress_tracking_keeps_exact_percentage_and_read_only_reason(
        cx: &mut TestAppContext,
    ) {
        let mut read = snapshot();
        read.columns.columns[1].kind = ColumnKind::ProgressTracking;
        read.columns.columns[1].title = "Progress tracking".into();
        read.columns.cells[1].value = CellValue::ProgressTracking(6250);
        let (window, _) = visit(cx, Fixture::new([Ok(read)]));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(field_id(NOTES)).label(), Some("62.5%"));
            assert_eq!(
                window
                    .find(format!("mobile-item-read-only-{}", Uuid::from_u128(NOTES)))
                    .label(),
                Some("Change the selected Status values to update progress.")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn mobile_item_audit_field_uses_the_accepted_clock_without_the_actor(cx: &mut TestAppContext) {
        let mut read = snapshot();
        read.columns.user_presentation = UserPresentation::new(
            2,
            boardcraft_mobile_edit_client::UserDateFormat::MonthFirst,
            boardcraft_mobile_edit_client::UserTimeFormat::TwelveHour,
        );
        read.columns.columns[1].kind = boardcraft_mobile_edit_client::ColumnKind::LastUpdated;
        read.columns.columns[1].title = "Last updated".into();
        read.columns.cells[1].value =
            CellValue::LastUpdated(boardcraft_mobile_edit_client::ItemAuditStamp {
                actor_id: Some(read.columns.actor_id),
                actor_name: "Review Team".into(),
                at: "2026-12-02T15:05:00.000000Z".into(),
                local_date: "2026-12-03".into(),
                local_time: "01:05".into(),
            });
        let (window, _) = visit(cx, Fixture::new([Ok(read)]));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(field_id(NOTES)).label(),
                Some("December 3, 2026 at 1:05 AM")
            );
            assert_eq!(
                window
                    .find(format!("mobile-item-read-only-{}", Uuid::from_u128(NOTES)))
                    .label(),
                Some("This column is read-only here.")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_screen_renders_the_reference_fields_and_all_four_tabs(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let (window, _screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("mobile-item-name").label(), Some("Ink"));
            assert_eq!(
                window.find("mobile-item-breadcrumb").label(),
                Some("rustday › Review › Work")
            );
            assert!(window.find("mobile-item-freshness").visible());
            for id in [
                "mobile-item-tab-columns",
                "mobile-item-tab-updates",
                "mobile-item-tab-files",
                "mobile-item-tab-item-card",
            ] {
                assert!(window.try_find(id).is_some(), "{id}");
            }
            assert_eq!(window.find(field_id(STATUS)).label(), Some("Done"));
            assert_eq!(window.find(field_id(NOTES)).label(), Some("Foundation"));
            assert_eq!(
                window.find(field_id(LINKS)).label(),
                Some("—"),
                "display-only values keep the reference blank rule as an empty chip"
            );
            assert_eq!(window.find(field_id(FILES)).label(), Some("2 files"));
            window.click("mobile-item-tab-updates", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("mobile-item-updates-title").label(),
                Some(UPDATES_EMPTY_TITLE)
            );
            assert_eq!(
                window.find("mobile-item-updates-body").label(),
                Some(UPDATES_EMPTY_BODY)
            );
            window.click("mobile-item-tab-files", cx);
            assert_eq!(
                window
                    .find(format!("mobile-item-file-{}", Uuid::from_u128(ITEM)))
                    .label(),
                Some("Files")
            );
            window.click("mobile-item-tab-item-card", cx);
            assert_eq!(
                window.find("mobile-item-card").label(),
                Some(ITEM_CARD_MESSAGE)
            );
        })
        .unwrap();
        assert_eq!(fixture.calls.get(), 1);
    }

    #[gpui_kit::test]
    fn item_updates_submit_attachment_only_atomically_and_retain_the_same_file_on_retry(
        cx: &mut TestAppContext,
    ) {
        let fixture = Fixture::new([Ok(snapshot())]);
        fixture.fail_post.set(true);
        let reads = Rc::new(Cell::new(0));
        let observed = reads.clone();
        *fixture.picked_files.borrow_mut() = Some(vec![crate::session::SelectedFile::new(
            "notes.txt".into(),
            3,
            move || {
                observed.set(observed.get() + 1);
                Box::pin(async { Ok(vec![1, 2, 3]) })
            },
        )]);
        let (window, _) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-updates", cx);
            window.click("updates-write", cx);
            window.click("updates-attach", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            reads.get(),
            0,
            "the picker retains lazy selection, never file bytes"
        );
        assert!(
            fixture
                .drafts
                .borrow()
                .values()
                .any(|draft| draft.contains("notes.txt")),
            "attachment-only drafts belong to the same journal"
        );
        cx.update_window(window, |_, window, cx| {
            assert_eq!(window.find("input-state").value(), Some(""));
            window.click("updates-submit", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(reads.get(), 1);
        assert_eq!(fixture.posted.borrow().len(), 1);
        let first = fixture.posted.borrow()[0].clone();
        assert_eq!(first.body, "");
        assert_eq!(first.attachments.len(), 1);
        assert_eq!(first.attachments[0].content, vec![1, 2, 3]);
        assert!(
            fixture.conversation.borrow().posts.is_empty(),
            "a failed atomic save must not leave an attachment-only partial update"
        );
        fixture.fail_post.set(false);
        cx.update_window(window, |_, window, cx| window.click("updates-submit", cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(reads.get(), 2);
        assert_eq!(fixture.posted.borrow()[1].id, first.id);
        assert_eq!(
            fixture.posted.borrow()[1].attachments[0].id,
            first.attachments[0].id
        );
        assert_eq!(
            fixture.conversation.borrow().posts[0].files[0].post_id,
            Some(first.id)
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find(format!(
                        "update-file-{}-{}",
                        first.id, first.attachments[0].id
                    ))
                    .visible()
            );
        })
        .unwrap();
        assert!(fixture.drafts.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn item_updates_failed_file_read_requires_reselection_without_changing_attachment_identity(
        cx: &mut TestAppContext,
    ) {
        let fixture = Fixture::new([Ok(snapshot())]);
        *fixture.picked_files.borrow_mut() = Some(vec![crate::session::SelectedFile::new(
            "notes.txt".into(),
            3,
            || Box::pin(async { Err("File moved".into()) }),
        )]);
        let (window, _) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-updates", cx);
            window.click("updates-write", cx);
            window.click("updates-attach", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let journal = fixture.drafts.borrow().values().next().cloned().unwrap();
        let before: serde_json::Value = serde_json::from_str(&journal).unwrap();
        let file_id = before["new"]["attachments"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        cx.update_window(window, |_, window, cx| window.click("updates-submit", cx))
            .unwrap();
        cx.run_until_parked();
        assert!(
            fixture.posted.borrow().is_empty(),
            "unreadable attachment must prevent the whole update from reaching transport"
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find("updates-error")
                    .label()
                    .unwrap()
                    .contains("Reselect")
            );
            assert_eq!(window.find("updates-submit").disabled(), Some(true));
        })
        .unwrap();
        *fixture.picked_files.borrow_mut() = Some(vec![crate::session::SelectedFile::new(
            "notes.txt".into(),
            3,
            || Box::pin(async { Ok(vec![1, 2, 3]) }),
        )]);
        cx.update_window(window, |_, window, cx| window.click("updates-attach", cx))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.click("updates-submit", cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.posted.borrow().len(), 1);
        assert_eq!(fixture.posted.borrow()[0].attachments.len(), 1);
        assert_eq!(
            fixture.posted.borrow()[0].attachments[0].id.to_string(),
            file_id
        );
        assert!(fixture.drafts.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn item_updates_dock_preserves_cancel_origin_opens_accepted_updates_and_hides_in_threads(
        cx: &mut TestAppContext,
    ) {
        let fixture = Fixture::new([Ok(snapshot())]);
        let root = Uuid::from_u128(889);
        fixture.conversation.borrow_mut().posts.push(
            boardcraft_mobile_edit_client::ConversationPost {
                id: root,
                parent_id: None,
                author_id: Uuid::from_u128(900),
                author_name: "Review Team".into(),
                body: "A thread".into(),
                body_format: "markdown".into(),
                mention_ids: Vec::new(),
                files: Vec::new(),
                created_at: "2026-12-12T00:00:00Z".into(),
                edited: false,
                pinned: false,
                can_edit: true,
                reactions: Vec::new(),
            },
        );
        fixture.conversation.borrow_mut().total_count = 1;
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-files", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-write-update", cx);
            assert!(window.find("updates-composer").visible());
            assert_eq!(screen.read(cx).tab, ItemTab::Files);
            assert!(window.try_find("mobile-item-tab-files").is_none());
            window.click("updates-cancel", cx);
            assert_eq!(screen.read(cx).tab, ItemTab::Files);
            assert!(window.find("mobile-item-tab-files").visible());
            window.click("mobile-item-tab-columns", cx);
            window.click("mobile-item-write-update", cx);
            window.click("input-state", cx);
            window.input("Retained through native Back", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            // Android's system Back calls this exact shared OS entry point.
            assert!(screen.update(cx, |screen, cx| screen.dismiss_updates(window, cx)));
            window.render_frame(cx);
            assert_eq!(screen.read(cx).tab, ItemTab::Columns);
            assert!(window.try_find("updates-composer").is_none());
            assert!(window.find("mobile-item-tab-columns").visible());
            window.click("mobile-item-tab-files", cx);
            window.click("mobile-item-write-update", cx);
            assert_eq!(
                window.find("input-state").value(),
                Some("Retained through native Back")
            );
            window.click("updates-submit", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.posted.borrow().len(), 1);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                screen.read(cx).tab,
                ItemTab::Updates,
                "accepted save shows the saved message in Updates"
            );
            assert!(window.find("mobile-item-tab-updates").visible());
            assert!(
                window
                    .find(format!("update-{}", fixture.posted.borrow()[0].id))
                    .visible()
            );
            window.click(format!("update-reply-{root}"), cx);
            window.click("updates-cancel", cx);
            assert!(window.find("updates-thread-back").visible());
            assert!(
                window.try_find("updates-write").is_none(),
                "the item dock is hidden while the actual thread is shown"
            );
            window.click("updates-thread-back", cx);
            assert!(window.find("updates-write").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_mobile_rich_context_returns_to_origin_and_retains_native_draft(
        cx: &mut TestAppContext,
    ) {
        let fixture = Fixture::new([Ok(snapshot())]);
        let (window, screen) = visit(cx, fixture);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-files", cx);
            window.click("mobile-item-write-update", cx);
            window.click("input-state", cx);
            window.input("Native draft", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(window.find("input-state").value(), Some("Native draft"));
            window.click("updates-formatting", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("updates-rich-keep-writing", cx);
            assert!(!screen.read(cx).updates.read(cx).rich_composing());
            assert!(window.find("input-state").visible());
            assert_eq!(window.find("input-state").value(), Some("Native draft"));
            window.click("updates-formatting", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("updates-rich-open", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("mobile-rich-item").visible());
            assert_eq!(screen.read(cx).tab, ItemTab::Files);
            window.click("mobile-rich-files", cx);
            assert!(window.find("mobile-rich-item").visible());
            assert!(screen.read(cx).rich_files);
            window.click("mobile-rich-back", cx);
            assert!(window.find("mobile-rich-item").visible());
            assert!(!screen.read(cx).rich_files);
            window.click("mobile-rich-files", cx);
            window.click("mobile-rich-updates", cx);
            assert!(!screen.read(cx).rich_files);
            window.click("mobile-rich-back", cx);
            assert_eq!(screen.read(cx).tab, ItemTab::Files);
            assert!(window.find("mobile-item-tab-files").visible());
            window.click("mobile-item-write-update", cx);
            assert_eq!(window.find("input-state").value(), Some("Native draft"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_item_close_exits_the_item_while_back_only_leaves_the_rich_files_tab(
        cx: &mut TestAppContext,
    ) {
        let (window, screen) = visit(cx, Fixture::new([Ok(snapshot())]));
        let closed = Rc::new(Cell::new(0));
        let _subscription = cx.update(|cx| {
            let closed = closed.clone();
            cx.subscribe(&screen, move |_, event: &ItemScreenEvent, _| {
                if matches!(event, ItemScreenEvent::ClosePane) {
                    closed.set(closed.get() + 1);
                }
            })
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-files", cx);
            window.click("mobile-item-write-update", cx);
            window.click("updates-formatting", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-rich-files", cx);
            window.click("mobile-rich-back", cx);
            assert!(window.find("mobile-rich-item").visible());
            assert!(!screen.read(cx).rich_files);
            window.click("mobile-rich-files", cx);
            window.click("mobile-rich-close", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(closed.get(), 1);
    }

    #[gpui_kit::test]
    fn item_updates_keep_failed_draft_across_tabs_and_retry_the_same_post(cx: &mut TestAppContext) {
        let fixture = Fixture::new([Ok(snapshot())]);
        fixture.fail_post.set(true);
        let (window, _screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-updates", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("updates-write", cx);
            window.click("input-state", cx);
            window.input("Rust update **retained**", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.click("updates-submit", cx))
            .unwrap();
        cx.run_until_parked();
        let id = fixture.posted.borrow()[0].id;
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("input-state").value(),
                Some("Rust update **retained**")
            );
            assert!(window.find("updates-error").visible());
            window.click("updates-cancel", cx);
            window.click("mobile-item-tab-columns", cx);
            window.click("mobile-item-tab-updates", cx);
            window.click("updates-write", cx);
            assert_eq!(
                window.find("input-state").value(),
                Some("Rust update **retained**")
            );
        })
        .unwrap();
        fixture.fail_post.set(false);
        cx.update_window(window, |_, window, cx| window.click("updates-submit", cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.posted.borrow().len(), 2);
        assert_eq!(fixture.posted.borrow()[1].id, id);
        assert_eq!(fixture.conversation.borrow().posts.len(), 1);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(format!("update-{id}")).visible());
            assert!(window.try_find("updates-error").is_none());
            window.click("updates-write", cx);
            assert_eq!(window.find("input-state").value(), Some(""));
        })
        .unwrap();
        assert!(
            fixture.drafts.borrow().is_empty(),
            "accepted draft is removed from the existing device journal"
        );
    }

    #[gpui_kit::test]
    fn item_updates_phone_reply_thread_edit_cancel_and_device_recovery(cx: &mut TestAppContext) {
        let fixture = Fixture::new([Ok(snapshot())]);
        let root = Uuid::from_u128(880);
        fixture.conversation.borrow_mut().posts.push(
            boardcraft_mobile_edit_client::ConversationPost {
                id: root,
                parent_id: None,
                author_id: Uuid::from_u128(900),
                author_name: "Review Team".into(),
                body: "Original update".into(),
                body_format: "markdown".into(),
                mention_ids: Vec::new(),
                files: Vec::new(),
                created_at: "2026-12-12T00:00:00Z".into(),
                edited: false,
                pinned: false,
                can_edit: true,
                reactions: Vec::new(),
            },
        );
        fixture.conversation.borrow_mut().total_count = 1;
        let (window, _) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-updates", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(format!("update-reply-{root}"), cx);
            assert!(window.find("updates-composer").visible());
            window.click("input-state", cx);
            window.input("Reply from Rust", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.click("updates-submit", cx))
            .unwrap();
        cx.run_until_parked();
        let reply = fixture.posted.borrow()[0].clone();
        assert_eq!(reply.parent_id, Some(root));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(format!("update-{}", reply.id)).visible());
            window.click("updates-thread-back", cx);
            assert!(
                window.try_find(format!("update-{}", reply.id)).is_none(),
                "phone feed keeps replies in their thread"
            );
            window.click(format!("update-options-{root}"), cx);
            let edit = window.find_by_label("Edit");
            window.click(edit.path().last().unwrap().clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(window.find("input-state").value(), Some("Original update"));
            window.click("input-state", cx);
            window.press("secondary-a", cx);
            window.input("Retained edit", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("updates-cancel", cx);
            assert_eq!(
                window.find(format!("update-body-{root}")).label(),
                Some("Original update")
            );
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            fixture.posted.borrow().len(),
            1,
            "Cancel does not write an edit"
        );
        assert!(
            fixture
                .drafts
                .borrow()
                .values()
                .any(|value| value.contains("Retained edit"))
        );
        fixture.responses.borrow_mut().push_back(Ok(snapshot()));
        let (reopened, _) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(reopened, |_, window, cx| {
            window.click("mobile-item-tab-updates", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(reopened, |_, window, cx| {
            window.click(format!("update-options-{root}"), cx);
            let edit = window.find_by_label("Edit");
            window.click(edit.path().last().unwrap().clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(reopened, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("input-state").value(), Some("Retained edit"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_updates_latest_journal_write_survives_closing_during_older_write(
        cx: &mut TestAppContext,
    ) {
        let fixture = Fixture::new([Ok(snapshot())]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-updates", cx)
        })
        .unwrap();
        cx.run_until_parked();
        let (release, wait) = futures::channel::oneshot::channel();
        *fixture.draft_gate.borrow_mut() = Some(wait);
        cx.update_window(window, |_, window, cx| {
            window.click("updates-write", cx);
            window.click("input-state", cx);
            window.input("First draft", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            fixture.draft_gate.borrow().is_none(),
            "older journal write is in flight"
        );
        assert!(fixture.drafts.borrow().is_empty());
        cx.update_window(window, |_, window, cx| window.input(" and latest text", cx))
            .unwrap();
        cx.run_until_parked();
        let weak = screen.downgrade();
        drop(screen);
        cx.update_window(window, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert!(
            weak.upgrade().is_none(),
            "the item screen really closed before persistence completed"
        );
        release.send(()).unwrap();
        cx.run_until_parked();
        let drafts = fixture.drafts.borrow();
        assert_eq!(drafts.len(), 1);
        let saved: serde_json::Value =
            serde_json::from_str(drafts.values().next().unwrap()).unwrap();
        assert_eq!(saved["new"]["body"], "First draft and latest text");
    }

    #[gpui_kit::test]
    fn item_updates_stale_edit_requires_review_and_explicit_replace(cx: &mut TestAppContext) {
        let fixture = Fixture::new([Ok(snapshot())]);
        let root = Uuid::from_u128(881);
        fixture.conversation.borrow_mut().posts.push(
            boardcraft_mobile_edit_client::ConversationPost {
                id: root,
                parent_id: None,
                author_id: Uuid::from_u128(900),
                author_name: "Review Team".into(),
                body: "First accepted text".into(),
                body_format: "markdown".into(),
                mention_ids: Vec::new(),
                files: Vec::new(),
                created_at: "2026-12-12T00:00:00Z".into(),
                edited: false,
                pinned: false,
                can_edit: true,
                reactions: Vec::new(),
            },
        );
        fixture.conversation.borrow_mut().total_count = 1;
        let (window, _) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-updates", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(format!("update-options-{root}"), cx);
            let edit = window.find_by_label("Edit");
            window.click(edit.path().last().unwrap().clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("input-state", cx);
            window.press("secondary-a", cx);
            window.input("My retained change", cx);
        })
        .unwrap();
        {
            let mut page = fixture.conversation.borrow_mut();
            page.item_revision = 2;
            page.posts[0].body = "Peer accepted change".into();
        }
        cx.update_window(window, |_, window, cx| window.click("updates-submit", cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.posted.borrow()[0].item_revision, 1);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("input-state").value(),
                Some("My retained change")
            );
            assert_eq!(window.find("updates-submit").disabled(), Some(true));
            window.click("updates-retry", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                window.find("input-state").value(),
                Some("My retained change")
            );
            assert_eq!(window.find("updates-submit").disabled(), Some(true));
            window.click("updates-replace", cx);
            window.click("updates-submit", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.posted.borrow()[1].item_revision, 2);
        assert_eq!(
            fixture.conversation.borrow().posts[0].body,
            "My retained change"
        );
        assert!(fixture.conversation.borrow().posts[0].edited);
    }

    #[gpui_kit::test]
    fn item_updates_mobile_back_cancels_composer_then_thread_then_item(cx: &mut TestAppContext) {
        let fixture = Fixture::new([Ok(snapshot())]);
        let root = Uuid::from_u128(882);
        fixture.conversation.borrow_mut().posts.push(
            boardcraft_mobile_edit_client::ConversationPost {
                id: root,
                parent_id: None,
                author_id: Uuid::from_u128(900),
                author_name: "Review Team".into(),
                body: "Open a reply".into(),
                body_format: "markdown".into(),
                mention_ids: Vec::new(),
                files: Vec::new(),
                created_at: "2026-12-12T00:00:00Z".into(),
                edited: false,
                pinned: false,
                can_edit: true,
                reactions: Vec::new(),
            },
        );
        fixture.conversation.borrow_mut().total_count = 1;
        let (window, screen) = visit(cx, fixture.clone());
        let closes = Rc::new(Cell::new(0));
        let observed = closes.clone();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&screen, move |_, event: &ItemScreenEvent, _| {
                if matches!(event, ItemScreenEvent::Close) {
                    observed.set(observed.get() + 1);
                }
            })
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-updates", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(format!("update-reply-{root}"), cx);
            window.click("input-state", cx);
            window.input("Keep this reply draft", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("updates-cancel", cx);
            assert!(window.try_find("input-state").is_none());
            assert!(window.find("updates-thread-back").visible());
            assert_eq!(closes.get(), 0);
            window.click("mobile-item-back", cx);
            assert!(window.try_find("updates-thread-back").is_none());
            assert_eq!(closes.get(), 0);
            window.click("mobile-item-back", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(closes.get(), 1);
        let key = format!(
            "conversation:{}:{}:{}",
            Uuid::from_u128(900),
            Uuid::from_u128(BOARD),
            Uuid::from_u128(ITEM)
        );
        let saved = fixture
            .drafts
            .borrow()
            .get(&key)
            .cloned()
            .expect("actor-scoped reply draft");
        assert!(saved.contains("Keep this reply draft"));
        assert!(fixture.posted.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn item_updates_sequential_escape_restores_focus_and_leaves_thread(cx: &mut TestAppContext) {
        let fixture = Fixture::new([Ok(snapshot())]);
        let root = Uuid::from_u128(883);
        fixture.conversation.borrow_mut().posts.push(
            boardcraft_mobile_edit_client::ConversationPost {
                id: root,
                parent_id: None,
                author_id: Uuid::from_u128(900),
                author_name: "Review Team".into(),
                body: "Keyboard reply thread".into(),
                body_format: "markdown".into(),
                mention_ids: Vec::new(),
                files: Vec::new(),
                created_at: "2026-12-12T00:00:00Z".into(),
                edited: false,
                pinned: false,
                can_edit: true,
                reactions: Vec::new(),
            },
        );
        fixture.conversation.borrow_mut().total_count = 1;
        let (window, _) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-updates", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(format!("update-reply-{root}"), cx);
            window.click("input-state", cx);
            window.input("Retain keyboard reply", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("escape", cx);
            assert!(window.try_find("input-state").is_none());
            assert!(window.find("updates-thread-back").visible());
            assert_eq!(window.find("item-updates").focused(), Some(true));
            window.press("escape", cx);
            assert!(window.try_find("updates-thread-back").is_none());
            assert!(window.find(format!("update-{root}")).visible());
            assert_eq!(window.find("item-updates").focused(), Some(true));
        })
        .unwrap();
        cx.run_until_parked();
        let key = format!(
            "conversation:{}:{}:{}",
            Uuid::from_u128(900),
            Uuid::from_u128(BOARD),
            Uuid::from_u128(ITEM)
        );
        let saved = fixture
            .drafts
            .borrow()
            .get(&key)
            .cloned()
            .expect("retained reply after keyboard dismissal");
        assert!(saved.contains("Retain keyboard reply"));
        assert!(fixture.posted.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn item_updates_readonly_shows_threads_without_write_commands(cx: &mut TestAppContext) {
        let fixture = Fixture::new([Ok(snapshot())]);
        fixture.conversation.borrow_mut().can_write = false;
        let (window, _) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-updates", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("mobile-item-updates-title").visible());
            assert!(
                window.find("updates-write").visible(),
                "the reference keeps its explanatory viewer dock"
            );
            window.click("updates-write", cx);
            assert!(
                window.try_find("updates-composer").is_none(),
                "viewer dock cannot open authoring"
            );
            assert!(window.try_find("updates-submit").is_none());
        })
        .unwrap();
        assert!(fixture.posted.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn item_screen_failure_keeps_the_published_name_and_retry_repeats_the_read(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([
            Err(boardcraft_mobile_edit_client::EditError::Transport),
            Ok(snapshot()),
        ]);
        let (window, _screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("mobile-item-name").label(), Some("Published"));
            assert_eq!(
                window.find("mobile-item-error").label(),
                Some("Check your connection and try again.")
            );
            assert!(window.try_find("mobile-item-retry").is_some());
            window.click("mobile-item-retry", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("mobile-item-name").label(), Some("Ink"));
            assert_eq!(fixture.calls.get(), 2);
            assert_eq!(window.find(field_id(NOTES)).label(), Some("Foundation"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_screen_refresh_failure_keeps_the_loaded_preview_mounted(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([
            Ok(snapshot()),
            Err(boardcraft_mobile_edit_client::EditError::Transport),
        ]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("mobile-item-name").label(), Some("Ink"));
            screen.update(cx, |screen, cx| screen.reload(window, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("mobile-item-name").label(), Some("Ink"));
            assert_eq!(window.find(field_id(NOTES)).label(), Some("Foundation"));
            assert_eq!(
                window.find("mobile-item-feedback").label(),
                Some("Could not refresh this item. Check your connection and try again.")
            );
            assert!(window.try_find("mobile-item-retry").is_some());
            assert_eq!(fixture.calls.get(), 2);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_screen_overflow_sheet_activity_and_reload_are_real(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot()), Ok(snapshot())]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        let events = Rc::new(RefCell::new(Vec::new()));
        let observed = events.clone();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&screen, move |_, event: &ItemScreenEvent, _| {
                let label = match event {
                    ItemScreenEvent::OpenActivity { .. } => "activity",
                    ItemScreenEvent::ExtractionSaved { .. } => "extraction-saved",
                    ItemScreenEvent::Close | ItemScreenEvent::ClosePane => "close",
                };
                observed.borrow_mut().push(label);
            })
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("mobile-item-more", cx);
            assert!(window.find_by_label("Activity").visible());
            assert!(window.find_by_label("Reload item").visible());
            window.click("mobile-item-sheet-activity", cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(&events.borrow()[..], ["activity"]);
            assert!(!window.has_active_sheet(cx));
            window.click("mobile-item-more", cx);
            window.click("mobile-item-sheet-reload", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(&events.borrow()[..], ["activity"]);
            assert!(!window.has_active_sheet(cx));
            assert_eq!(fixture.calls.get(), 2);
        })
        .unwrap();
    }
}
