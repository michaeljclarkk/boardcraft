//! The mobile application's item screen: one shared presentation for the single-item
//! authorized snapshot, its four tabs, overflow sheet and retry state.
use crate::groups::files::{FilesCell, FilesEvent};
use crate::presentation::UiPresentation;
use crate::session::Session;
use crate::workspace::{ItemPanelFocus, ItemPanelTab};
use boardcraft_client::{
    CellValue, ColumnKind, ConnectionPreview, FileEntry, FilePage, NameEdit, SavedItem,
    UploadItemFile,
};
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    FontWeight, InteractiveElement, IntoElement, ListSizingBehavior, ParentElement, Pixels, Render,
    Role, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, Task,
    TestSupportExt, Window,
    base::{Disableable, ElementExt as _},
    component::{
        ActiveTheme, Icon, Placement, Sizable, VirtualListScrollHandle, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        spinner::Spinner,
        v_virtual_list,
    },
    div,
    prelude::FluentBuilder,
    px, size,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use uuid::Uuid;

mod activity;
mod extraction;
mod scheduled;
pub(crate) mod updates;
// File previews use the same embedded interface faces, including when opened
// from a Files column before an item editor has been mounted.
pub(crate) use updates::composer::{
    fonts_ready as rich_text_fonts_ready, register_fonts as prepare_rich_text_fonts,
};

pub(crate) const UPDATES_EMPTY_TITLE: &str = "Write the first update on this item";
pub(crate) const UPDATES_EMPTY_BODY: &str =
    "Mention someone or upload files to share with your team";
pub(crate) const FILES_EMPTY_TITLE: &str = "There are no files in this item";
pub(crate) const FILES_EMPTY_BODY: &str =
    "You can upload files to a file columns or through an update. All files will be shown in here";
const FILES_EMPTY_ILLUSTRATION: &str = include_str!("../assets/files_empty.svg");

fn native_file_kind(name: &str) -> &'static str {
    match name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "bmp" | "svg" | "tif" | "tiff") => {
            "Image"
        }
        Some("mp4" | "mov" | "webm" | "mkv" | "avi") => "Video",
        Some("mp3" | "wav" | "m4a" | "ogg" | "aac") => "Audio",
        Some("pdf") => "PDF",
        Some("doc" | "docx" | "txt" | "rtf" | "odt") => "Document",
        Some("xls" | "xlsx" | "csv") => "Spreadsheet",
        _ => "File",
    }
}

fn native_file_detail(file: &FileEntry) -> String {
    let size = if file.size >= 1024 * 1024 {
        format!("{:.1}MB", file.size as f64 / (1024. * 1024.))
    } else if file.size >= 1024 {
        format!("{:.0}KB", file.size as f64 / 1024.)
    } else {
        format!("{}B", file.size)
    };
    format!("{} • {size}", native_file_kind(&file.name))
}

fn native_file_is_image(file: &FileEntry) -> bool {
    matches!(
        file.content_type.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" | "image/avif"
    ) || file.content_type == "application/octet-stream"
        && file.name.rsplit_once('.').is_some_and(|(_, extension)| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "avif"
            )
        })
}
pub(crate) const ITEM_CARD_MESSAGE: &str =
    "This view is currently unavailable in mobile go to desktop to view";

fn rich_back_icon() -> AnyElement {
    gpui_kit::canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let unit = bounds.size.width / 20.;
            let at = |x, y| bounds.origin + gpui_kit::point(unit * x, unit * y);
            let mut path = gpui_kit::PathBuilder::stroke(unit * 1.6);
            path.move_to(at(11.5, 4.));
            path.line_to(at(5.5, 10.));
            path.line_to(at(11.5, 16.));
            path.move_to(at(6., 10.));
            path.line_to(at(18., 10.));
            if let Ok(path) = path.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .size(px(24.))
    .into_any_element()
}

fn rich_search_icon() -> AnyElement {
    gpui_kit::canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let unit = bounds.size.width / 20.;
            let at = |x, y| bounds.origin + gpui_kit::point(unit * x, unit * y);
            let mut path = gpui_kit::PathBuilder::stroke(unit * 1.6);
            path.move_to(at(14.5, 14.5));
            path.line_to(at(19., 19.));
            path.move_to(at(16., 9.5));
            path.cubic_bezier_to(at(9.5, 16.), at(16., 13.08985), at(13.08985, 16.));
            path.cubic_bezier_to(at(3., 9.5), at(5.91015, 16.), at(3., 13.08985));
            path.cubic_bezier_to(at(9.5, 3.), at(3., 5.91015), at(5.91015, 3.));
            path.cubic_bezier_to(at(16., 9.5), at(13.08985, 3.), at(16., 5.91015));
            if let Ok(path) = path.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .size(px(24.))
    .into_any_element()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ItemTab {
    #[default]
    Columns,
    Updates,
    Files,
    ItemCard,
    Activity,
    Scheduled,
}

impl ItemTab {
    const ALL: [Self; 4] = [Self::Columns, Self::Updates, Self::Files, Self::ItemCard];

    fn label(self) -> &'static str {
        match self {
            Self::Columns => "Columns",
            Self::Updates => "Updates",
            Self::Files => "Files",
            Self::ItemCard => "Item Card",
            Self::Activity => "Activity log",
            Self::Scheduled => "Scheduled",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Columns => "mobile-item-tab-columns",
            Self::Updates => "mobile-item-tab-updates",
            Self::Files => "mobile-item-tab-files",
            Self::ItemCard => "mobile-item-tab-item-card",
            Self::Activity => "item-pane-activity",
            Self::Scheduled => "item-pane-scheduled",
        }
    }
}

pub(crate) enum ItemScreenEvent {
    PaneResized,
    OpenSearch,
    LocationChanged(ItemPanelFocus),
    CellSaved {
        board: Uuid,
        cell: boardcraft_client::TypedCell,
    },
    Close,
    ClosePane,
}

impl EventEmitter<ItemScreenEvent> for ItemScreen {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShareTarget {
    Board,
    CurrentView,
    Item,
    Chat,
    Search,
    RelatedItems,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShareCopy {
    Idle,
    Writing(ShareTarget),
    Copied(ShareTarget),
    Failed(ShareTarget),
}

type BoardOpenHandler = Rc<dyn Fn(&mut gpui_kit::App)>;

/// Shared read-only link, clipboard feedback and manual copy fallback.
pub(crate) struct ShareLink {
    target: ShareTarget,
    open_board: Option<BoardOpenHandler>,
    session: Session,
    title: String,
    address: String,
    input: Entity<InputState>,
    feedback: Entity<ShareCopy>,
    copy_focus: FocusHandle,
    open_focus: FocusHandle,
    _feedback_subscription: Subscription,
    copy_request: Option<Task<()>>,
    _input_subscription: Subscription,
}

impl ShareLink {
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    pub(crate) fn board(
        session: Session,
        label: String,
        address: String,
        current_view: bool,
        feedback: Entity<ShareCopy>,
        open: Option<BoardOpenHandler>,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) -> Entity<Self> {
        let target = if current_view {
            ShareTarget::CurrentView
        } else {
            ShareTarget::Board
        };
        cx.new(|cx| {
            let mut link = Self::new(session, label, address, target, Some(feedback), window, cx);
            link.open_board = open;
            link
        })
    }

    pub(crate) fn select_address(&self, window: &mut Window, cx: &mut gpui_kit::App) {
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    pub(crate) fn related_items(
        session: Session,
        address: String,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            Self::new(
                session,
                String::new(),
                address,
                ShareTarget::RelatedItems,
                None,
                window,
                cx,
            )
        })
    }

    pub(crate) fn search(
        session: Session,
        title: String,
        address: String,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) {
        Self::show(session, title, address, ShareTarget::Search, window, cx);
    }

    pub(crate) fn workspace_chat(
        session: Session,
        id: Uuid,
        title: String,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) {
        let address = session.workspace_chat_link(id);
        Self::show(session, title, address, ShareTarget::Chat, window, cx);
    }

    fn show(
        session: Session,
        title: String,
        address: String,
        target: ShareTarget,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) {
        let share = cx.new(|cx| Self::new(session, title, address, target, None, window, cx));
        let width = (window.viewport_size().width - px(24.)).clamp(px(0.), px(620.));
        let input = share.read(cx).input.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title(if target == ShareTarget::Search {
                    "Share search"
                } else {
                    "Share workspace chat"
                })
                .w(width)
                .child(share.clone())
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    fn new(
        session: Session,
        title: String,
        address: String,
        target: ShareTarget,
        feedback: Option<Entity<ShareCopy>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(address.clone()));
        let subscription = cx.subscribe_in(&input, window, |_, input, event, window, cx| {
            if matches!(event, InputEvent::Focus) {
                input.update(cx, |input, cx| input.select_all(window, cx));
            }
        });
        let feedback = feedback.unwrap_or_else(|| cx.new(|_| ShareCopy::Idle));
        let feedback_subscription = cx.observe(&feedback, |_, _, cx| cx.notify());
        Self {
            session,
            title,
            address,
            target,
            open_board: None,
            input,
            feedback,
            _feedback_subscription: feedback_subscription,
            copy_focus: cx.focus_handle().tab_stop(true),
            open_focus: cx.focus_handle().tab_stop(true),
            copy_request: None,
            _input_subscription: subscription,
        }
    }

    // The dialog consumes Enter before GPUI dispatches the button's keyboard click.
    pub(crate) fn confirm_board_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.copy_focus.is_focused(window) {
            self.copy(window, cx);
        } else if self.open_focus.is_focused(window) {
            if let Some(open) = &self.open_board {
                open(cx);
            }
        } else {
            return false;
        }
        true
    }

    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.feedback.read(cx), ShareCopy::Writing(_)) {
            return;
        }
        self.feedback.update(cx, |state, cx| {
            *state = ShareCopy::Writing(self.target);
            cx.notify();
        });
        let written = self
            .session
            .copy_text_to_clipboard(self.address.clone(), cx);
        self.copy_request = Some(cx.spawn_in(window, async move |owner, cx| {
            let written = written.await;
            let _ = owner.update_in(cx, |view, window, cx| {
                view.copy_request = None;
                view.feedback.update(cx, |state, cx| {
                    *state = if written {
                        ShareCopy::Copied(view.target)
                    } else {
                        ShareCopy::Failed(view.target)
                    };
                    cx.notify();
                });
                if !written {
                    view.select_address(window, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for ShareLink {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let feedback = *self.feedback.read(cx);
        let busy = matches!(feedback, ShareCopy::Writing(_));
        let copying = feedback == ShareCopy::Writing(self.target);
        let copied = feedback == ShareCopy::Copied(self.target);
        let failed = feedback == ShareCopy::Failed(self.target);
        let board = matches!(self.target, ShareTarget::Board | ShareTarget::CurrentView);
        let (label, input_id, copy_id, open_id) = match self.target {
            ShareTarget::Board => ("Board", "board-share-url", "copy-link", "new-window"),
            ShareTarget::CurrentView => (
                self.title.as_str(),
                "current-view-url",
                "copy-current-view",
                "open-current-view",
            ),
            ShareTarget::Item => (
                "Item",
                "item-share-url",
                "item-share-copy",
                "item-share-open",
            ),
            ShareTarget::Chat => (
                "Workspace chat",
                "chat-share-url",
                "chat-copy",
                "chat-share-open",
            ),
            ShareTarget::Search => (
                "Search",
                "search-share-url",
                "search-share-copy",
                "search-share-open",
            ),
            ShareTarget::RelatedItems => {
                return div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        Button::new("copy-related-items-link")
                            .label(if copying {
                                "Copying…"
                            } else {
                                "Copy related items link"
                            })
                            .disabled(busy)
                            .on_click(cx.listener(|view, _, window, cx| view.copy(window, cx))),
                    )
                    .children(copied.then(|| {
                        div()
                            .id("related-link-status")
                            .role(Role::Status)
                            .child("Link copied. It does not grant access.")
                    }))
                    .children(failed.then(|| {
                        div()
                        .id("related-link-error")
                        .role(Role::Alert)
                        .child("The link could not be copied. Select the address below to copy it.")
                        .child(
                            Input::new(&self.input)
                                .readonly(true)
                                .aria_label("Related items link")
                                .w_full(),
                        )
                    }));
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(8.))
            .line_height(gpui_kit::relative(1.5))
            .when(!board, |body| body.child(div().font_weight(FontWeight::SEMIBOLD).child(self.title.clone()))
            .child(if self.target == ShareTarget::Chat {
                "This conversation is shared with people who can access this workspace in Boardcraft. The link does not grant access."
            } else {
                "Recipients need access to this resource in Boardcraft to open the link."
            }))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(label.to_owned()))
            .child(
                div().w_full().on_mouse_up(gpui_kit::MouseButton::Left, cx.listener(|view, _, window, cx| {
                    view.input.update(cx, |input, cx| input.select_all(window, cx));
                })).child(Input::new(&self.input)
                    .id(input_id)
                    .when(board, |input| input.large())
                    .aria_label(format!("{label} URL"))
                    .readonly(true)
                    .w_full()),
            )
            .child(
                div()
                    .flex()
                    .gap(px(16.))
                    .items_center()
                    .flex_wrap()
                    .child(
                        Button::new(copy_id)
                            .when(board, |button| button.h(px(37.)).track_focus(&self.copy_focus))
                            .label(if copying { "Copying…" } else { "Copy link" })
                            .disabled(busy)
                            .accessibility_label(format!("Copy {} link", label.to_lowercase()))
                            .on_click(cx.listener(|view, _, window, cx| view.copy(window, cx))),
                    )
                    .when(!board || self.open_board.is_some(), |row| row.child(
                        Button::new(open_id)
                            .when(board, |button| button.track_focus(&self.open_focus))
                            .link()
                            .label(if board && !cfg!(target_arch = "wasm32") { "Open in new window" } else { "Open in new tab" })
                            .on_click(cx.listener(|view, _, window, cx| {
                                if let Some(open) = &view.open_board {
                                    open(cx);
                                } else if view.target != ShareTarget::Item && view.session.has_external_url_launcher() {
                                    let launch = view.session.launch_external_url(view.address.clone());
                                    window.close_dialog(cx);
                                    cx.spawn(async move |_, _| { let _ = launch.await; }).detach();
                                } else {
                                    view.session.open_external_url(&view.address, crate::session::ExternalUrlTarget::NewWindow, cx);
                                }
                            })),
                    )),
            )
            .children(copied.then(|| {
                div()
                    .id(if board { format!("{copy_id}-status") } else { "item-share-status".into() })
                    .test_support()
                    .role(Role::Status)
                    .text_size(px(13.))
                    .text_color(cx.theme().muted_foreground)
                    .aria_label("Link copied.")
                    .child("Link copied.")
            }))
            .children(failed.then(|| {
                div().id(if board { format!("{copy_id}-error") } else { "item-share-error".into() }).test_support().role(Role::Alert)
                    .text_size(px(13.)).text_color(cx.theme().danger)
                    .child("The link could not be copied automatically. Select the address above and copy it manually.")
            }))
    }
}

struct ItemUpdateEmail {
    session: Session,
    board: Uuid,
    item: Uuid,
    address: Option<String>,
    input: Entity<InputState>,
    error: Option<String>,
    copy_status: Option<&'static str>,
    request: Option<Task<()>>,
}

impl ItemUpdateEmail {
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        self.request = Some(cx.spawn_in(window, async move |owner, cx| {
            let result = session.item_update_email(board, item).await;
            let _ = owner.update_in(cx, |view, window, cx| {
                view.request = None;
                match result {
                    Ok(address) => {
                        view.input
                            .update(cx, |input, cx| input.set_value(address.clone(), window, cx));
                        view.address = Some(address);
                    }
                    Err(boardcraft_client::EditError::IncomingItemEmailNotConfigured) => {
                        view.error = Some("Incoming item email is not configured.".into());
                    }
                    Err(error) => {
                        view.error = Some(format!(
                            "Could not get the email address. {}",
                            crate::home::reason(&error)
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for ItemUpdateEmail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap_3();
        if let Some(address) = &self.address {
            let address = address.clone();
            let email = address.clone();
            let receiver = address
                .rsplit_once("@[")
                .and_then(|(_, host)| host.strip_suffix(']'))
                .and_then(|host| {
                    host.strip_prefix("ipv6:")
                        .unwrap_or(host)
                        .parse::<std::net::IpAddr>()
                        .ok()
                });
            body = body
                .child("Item email address")
                .child(
                    Input::new(&self.input)
                        .id("item-update-email-address")
                        .aria_label("Item email address")
                        .readonly(true),
                )
                .when_some(receiver, |body, ip| body.child(format!("Receiving IP address  {ip}")))
                .child("Anyone with this address can post an update. Share it privately.")
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("item-update-email-copy")
                                .label("Copy address")
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.copy_status = Some(
                                        if view.session.write_text_to_clipboard(address.clone(), cx)
                                        {
                                            "Email address copied."
                                        } else {
                                            view.input.update(cx, |input, cx| {
                                                input.focus(window, cx);
                                                input.set_selected_range(0..address.len(), cx);
                                            });
                                            "Copy the selected address manually."
                                        },
                                    );
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("item-update-email-open")
                                .ghost()
                                .label("Open email")
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    let session = view.session.clone();
                                    let url = format!("mailto:{email}");
                                    cx.spawn_in(window, async move |owner, cx| {
                                        let result = session.launch_external_url(url.clone()).await;
                                        let _ = owner.update_in(cx, |view, _, cx| {
                                            match result {
                                                Ok(false) => cx.open_url(&url),
                                                Ok(true) => {},
                                                Err(()) => view.error = Some("Could not open email. Copy the address and try again.".into()),
                                            }
                                            cx.notify();
                                        });
                                    }).detach();
                                })),
                        ),
                )
                .children(
                    self.copy_status
                        .map(|status| div().id("item-update-email-copy-status").role(Role::Status).child(status)),
                )
                .children(
                    self.error.as_ref().map(|error| div().id("item-update-email-open-error").role(Role::Alert).child(error.clone())),
                );
        } else if let Some(error) = &self.error {
            body = body
                .child(
                    div()
                        .id("item-update-email-error")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .child(error.clone()),
                )
                .child(
                    Button::new("item-update-email-retry")
                        .label("Retry")
                        .on_click(cx.listener(|view, _, window, cx| view.load(window, cx))),
                );
        } else {
            body = body.child(
                div()
                    .id("item-update-email-loading")
                    .role(Role::Status)
                    .child("Getting the email address..."),
            );
        }
        body
    }
}

/// The item's attachment gallery, including files submitted without a Files column.
struct ItemFileGroup {
    title: String,
    page: Option<FilePage>,
    error: Option<SharedString>,
}

#[derive(Clone, Serialize, Deserialize)]
struct PendingItemFile {
    id: Uuid,
    name: String,
    #[serde(skip)]
    selected: Option<crate::session::SelectedFile>,
    #[serde(skip)]
    content: Option<Vec<u8>>,
}

#[derive(Default)]
struct FileDraftJournal {
    loaded: bool,
    stored: Option<String>,
    wanted: Option<String>,
    writing: bool,
    failed: bool,
}

pub struct ItemScreen {
    pub(crate) dont_miss_root: Option<Uuid>,
    session: Session,
    board: Uuid,
    item: Uuid,
    title: String,
    title_input: Entity<TextareaState>,
    title_focus: FocusHandle,
    title_editing: bool,
    title_baseline: Option<SavedItem>,
    title_saving: bool,
    title_error: Option<String>,
    title_conflict: bool,
    title_request: Option<Task<()>>,
    _title_subscription: Subscription,
    workspace: Option<String>,
    safe_top: Pixels,
    safe_bottom: Pixels,
    keyboard_occlusion: Pixels,
    preview: Option<ConnectionPreview>,
    loading: bool,
    message: SharedString,
    failed: bool,
    tab: ItemTab,
    presentation: UiPresentation,
    desktop: bool,
    pane_width: Pixels,
    pane_available: Rc<Cell<Pixels>>,
    pane_resize_focus: FocusHandle,
    pane_resize_drag: Option<(Pixels, Pixels)>,
    rich_tab: ItemTab,
    rich_entry_tab: ItemTab,
    panel_focus: ItemPanelFocus,
    pending_target: Option<ItemPanelFocus>,
    linked_return_tab: Option<ItemTab>,
    files_empty_image: Option<std::sync::Arc<gpui_kit::RenderImage>>,
    desktop_close_label: &'static str,
    files: Vec<ItemFileGroup>,
    files_loaded: bool,
    files_request: Option<Task<()>>,
    files_failed_offset: Option<u32>,
    file_error: Option<SharedString>,
    file_upload: Option<Task<()>>,
    uploading: bool,
    pending_files: Vec<PendingItemFile>,
    file_draft_key: Option<String>,
    file_journal: Rc<RefCell<FileDraftJournal>>,
    file_previews: HashMap<Uuid, Entity<FilesCell>>,
    file_thumbnails: HashMap<Uuid, Option<gpui_kit::ImageSource>>,
    file_thumbnail_tasks: HashMap<Uuid, Task<()>>,
    file_subscriptions: Vec<Subscription>,
    work_column: Option<Uuid>,
    request: Option<Task<()>>,
    time_tick: Option<Task<()>>,
    extraction: Option<extraction::Field>,
    extraction_save: Option<Task<()>>,
    extraction_confirmation: bool,
    approval_save: Option<Task<()>>,
    approval_error: Option<String>,
    generation: u64,
    focus: FocusHandle,
    scroll: ScrollHandle,
    columns_scroll: VirtualListScrollHandle,
    columns_row_heights: Rc<RefCell<HashMap<u64, f32>>>,
    files_scroll: VirtualListScrollHandle,
    files_row_heights: Rc<RefCell<HashMap<u64, f32>>>,
    native_files_scroll: VirtualListScrollHandle,
    native_files_row_heights: Rc<RefCell<HashMap<u64, f32>>>,
    updates: Entity<updates::Updates>,
    activity: Entity<activity::Activity>,
    scheduled: Entity<scheduled::Scheduled>,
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
        let title_input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 4));
        let title_subscription = cx.subscribe_in(
            &title_input,
            window,
            |screen, _, event, window, cx| match event {
                InputEvent::Blur => screen.save_title(false, window, cx),
                InputEvent::Change if !screen.title_conflict => {
                    screen.title_error = None;
                    cx.notify();
                }
                _ => {}
            },
        );
        let updates = cx.new(|cx| updates::Updates::new(session.clone(), board, item, window, cx));
        let activity =
            cx.new(|cx| activity::Activity::new(session.clone(), board, item, window, cx));
        let scheduled = cx.new(|cx| {
            scheduled::Scheduled::new(session.clone(), board, item, updates.clone(), window, cx)
        });
        let updates_subscription = cx.observe(&updates, |_, _, cx| cx.notify());
        let updates_events =
            cx.subscribe_in(
                &updates,
                window,
                |screen, _, event, window, cx| match event {
                    updates::UpdatesEvent::OpenFile(file) => {
                        screen.open_file_preview(file, window, cx)
                    }
                    updates::UpdatesEvent::OpenPost(post) => {
                        let focus = ItemPanelFocus {
                            post_id: Some(*post),
                            tab: None,
                        };
                        screen.focus.focus(window, cx);
                        screen.open_target(focus, window, cx);
                        cx.emit(ItemScreenEvent::LocationChanged(focus));
                    }
                    updates::UpdatesEvent::PostAccepted => {
                        if screen.dont_miss_root.is_some() {
                            return;
                        }
                        screen.rich_tab = ItemTab::Updates;
                        screen.select_tab(ItemTab::Updates, window, cx);
                    }
                    updates::UpdatesEvent::PostScheduled
                    | updates::UpdatesEvent::DocumentChanged => {}
                    updates::UpdatesEvent::OpenScheduled => {
                        screen.choose_panel_tab(ItemTab::Scheduled, window, cx);
                    }
                    updates::UpdatesEvent::CloseLinked => screen.close_linked_update(window, cx),
                },
            );
        let mut screen = Self {
            dont_miss_root: None,
            session,
            board,
            item,
            title,
            title_input,
            title_focus: cx.focus_handle().tab_stop(true),
            title_editing: false,
            title_baseline: None,
            title_saving: false,
            title_error: None,
            title_conflict: false,
            title_request: None,
            _title_subscription: title_subscription,
            workspace: None,
            safe_top,
            safe_bottom: px(0.),
            keyboard_occlusion: px(0.),
            preview: None,
            loading: false,
            message: SharedString::default(),
            failed: false,
            tab: ItemTab::Columns,
            presentation: UiPresentation::Mobile,
            desktop: false,
            pane_width: px(700.),
            pane_available: Rc::new(Cell::new(px(700.))),
            pane_resize_focus: cx.focus_handle().tab_stop(true),
            pane_resize_drag: None,
            rich_tab: ItemTab::Updates,
            rich_entry_tab: ItemTab::Updates,
            panel_focus: ItemPanelFocus::default(),
            pending_target: None,
            linked_return_tab: None,
            files_empty_image: cx
                .svg_renderer()
                .parse_svg(FILES_EMPTY_ILLUSTRATION.as_bytes())
                .ok()
                .and_then(|svg| {
                    cx.svg_renderer()
                        .render_parsed(&svg, gpui_kit::SvgSize::ScaleFactor(1.))
                        .ok()
                }),
            desktop_close_label: "Back to My Work",
            files: Vec::new(),
            files_loaded: false,
            files_request: None,
            files_failed_offset: None,
            file_error: None,
            file_upload: None,
            uploading: false,
            pending_files: Vec::new(),
            file_draft_key: None,
            file_journal: Rc::new(RefCell::new(FileDraftJournal::default())),
            file_previews: HashMap::new(),
            file_thumbnails: HashMap::new(),
            file_thumbnail_tasks: HashMap::new(),
            file_subscriptions: Vec::new(),
            work_column: None,
            request: None,
            time_tick: None,
            extraction: None,
            extraction_save: None,
            extraction_confirmation: false,
            approval_save: None,
            approval_error: None,
            generation: 0,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            columns_scroll: VirtualListScrollHandle::new(),
            columns_row_heights: Rc::new(RefCell::new(HashMap::new())),
            files_scroll: VirtualListScrollHandle::new(),
            files_row_heights: Rc::new(RefCell::new(HashMap::new())),
            native_files_scroll: VirtualListScrollHandle::new(),
            native_files_row_heights: Rc::new(RefCell::new(HashMap::new())),
            updates,
            activity,
            scheduled,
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

    pub(crate) fn pane_available(&self) -> Rc<Cell<Pixels>> {
        self.pane_available.clone()
    }

    pub(crate) fn pane_width(&self, window: &Window) -> Pixels {
        if window.viewport_size().width > px(1000.) {
            self.pane_width.max(px(570.)).min(self.pane_max_width())
        } else {
            px(700.)
        }
    }

    fn pane_max_width(&self) -> Pixels {
        self.pane_available.get().max(px(570.))
    }

    fn resize_pane(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let width = width.max(px(570.)).min(self.pane_max_width());
        if self.pane_width != width {
            self.pane_width = width;
            cx.emit(ItemScreenEvent::PaneResized);
            cx.notify();
        }
    }

    fn pane_resize_handle(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let active = self.pane_resize_drag.is_some() || self.pane_resize_focus.is_focused(window);
        div()
            .id("item-pane-resize")
            .test_support()
            .role(Role::Splitter)
            .aria_label("Resize item panel")
            .aria_orientation(gpui_kit::accesskit::Orientation::Vertical)
            .aria_min_numeric_value(570.)
            .aria_max_numeric_value(f32::from(self.pane_max_width()).floor() as f64)
            .aria_numeric_value(f32::from(self.pane_width(window)).round() as f64)
            .aria_value(format!(
                "{} pixels",
                f32::from(self.pane_width(window)).round()
            ))
            .track_focus(&self.pane_resize_focus)
            .group("item-pane-resize")
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(14.))
            .cursor_col_resize()
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(|view, event: &gpui_kit::MouseDownEvent, window, cx| {
                    view.pane_resize_drag = Some((event.position.x, view.pane_width(window)));
                    view.pane_resize_focus.focus(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_key_down(
                cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                    let current = view.pane_width(window);
                    let width = match event.keystroke.key.as_str() {
                        "left" => current + px(20.),
                        "right" => current - px(20.),
                        "home" => px(570.),
                        "end" => view.pane_max_width(),
                        _ => return,
                    };
                    view.resize_pane(width, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .w(px(3.))
                    .h_full()
                    .bg(cx.theme().primary)
                    .opacity(if active { 1. } else { 0. })
                    .group_hover("item-pane-resize", |style| style.opacity(1.)),
            )
            .into_any_element()
    }

    fn select_tab(&mut self, tab: ItemTab, window: &mut Window, cx: &mut Context<Self>) {
        let entering = self.tab != tab;
        self.tab = tab;
        if tab == ItemTab::Files {
            self.load_files(window, cx);
        } else if tab == ItemTab::Updates {
            self.updates
                .update(cx, |updates, cx| updates.activate(window, cx));
        } else if tab == ItemTab::Activity && entering {
            self.activity
                .update(cx, |activity, cx| activity.activate(window, cx));
        } else if tab == ItemTab::Scheduled && entering {
            self.updates
                .update(cx, |updates, cx| updates.activate(window, cx));
            self.scheduled
                .update(cx, |scheduled, cx| scheduled.activate(window, cx));
        }
        cx.notify();
    }

    pub(crate) fn item_id(&self) -> Uuid {
        self.item
    }

    pub(crate) fn use_dont_miss_thread(
        &mut self,
        root: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dont_miss_root = Some(root);
        self.updates.update(cx, |updates, cx| {
            updates.use_dont_miss_thread(root, window, cx)
        });
        cx.notify();
    }

    pub(crate) fn open_target(
        &mut self,
        focus: ItemPanelFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel_focus = focus;
        self.linked_return_tab = None;
        if self.preview.is_none() {
            self.pending_target = Some(focus);
            return;
        }
        self.apply_target(focus, window, cx);
    }

    fn apply_target(&mut self, focus: ItemPanelFocus, window: &mut Window, cx: &mut Context<Self>) {
        let tab = if focus.post_id.is_some() {
            ItemTab::Updates
        } else {
            match focus.tab.unwrap_or_default() {
                ItemPanelTab::Updates => ItemTab::Updates,
                ItemPanelTab::Files => ItemTab::Files,
                ItemPanelTab::Activity => ItemTab::Activity,
                ItemPanelTab::Scheduled => ItemTab::Scheduled,
            }
        };
        self.select_panel_tab(tab, window, cx);
        self.updates.update(cx, |updates, cx| {
            if let Some(post) = focus.post_id {
                if !self.desktop {
                    updates.open_rich_panel(window, cx);
                }
                updates.open_linked_update(post, window, cx);
            } else {
                updates.clear_linked_update(cx);
            }
        });
    }

    fn choose_panel_tab(&mut self, tab: ItemTab, window: &mut Window, cx: &mut Context<Self>) {
        self.linked_return_tab = None;
        self.panel_focus = ItemPanelFocus {
            post_id: None,
            tab: match tab {
                ItemTab::Files => Some(ItemPanelTab::Files),
                ItemTab::Updates => Some(ItemPanelTab::Updates),
                ItemTab::Activity => Some(ItemPanelTab::Activity),
                ItemTab::Scheduled => Some(ItemPanelTab::Scheduled),
                _ => None,
            },
        };
        self.updates
            .update(cx, |updates, cx| updates.clear_linked_update(cx));
        self.focus.focus(window, cx);
        self.select_panel_tab(tab, window, cx);
        cx.emit(ItemScreenEvent::LocationChanged(self.panel_focus));
    }

    fn select_panel_tab(&mut self, tab: ItemTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.desktop && self.updates.read(cx).rich_composing() {
            let entering = self.rich_tab != tab;
            self.rich_tab = tab;
            if tab == ItemTab::Files {
                self.load_files(window, cx);
            } else if tab == ItemTab::Activity && entering {
                self.activity
                    .update(cx, |activity, cx| activity.activate(window, cx));
            } else if tab == ItemTab::Scheduled && entering {
                self.updates
                    .update(cx, |updates, cx| updates.activate(window, cx));
                self.scheduled
                    .update(cx, |scheduled, cx| scheduled.activate(window, cx));
            } else if tab == ItemTab::Updates {
                self.updates
                    .update(cx, |updates, cx| updates.activate(window, cx));
            }
            cx.notify();
        } else {
            self.select_tab(tab, window, cx);
        }
    }

    fn go_to_file_update(&mut self, post: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.linked_return_tab = Some(ItemTab::Files);
        self.panel_focus = ItemPanelFocus {
            post_id: Some(post),
            tab: None,
        };
        self.focus.focus(window, cx);
        self.apply_target(self.panel_focus, window, cx);
        cx.emit(ItemScreenEvent::LocationChanged(self.panel_focus));
    }

    fn close_linked_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.updates
            .update(cx, |updates, cx| updates.clear_linked_update(cx));
        let tab = self.linked_return_tab.take().unwrap_or(ItemTab::Updates);
        self.focus.focus(window, cx);
        self.select_panel_tab(tab, window, cx);
        self.panel_focus = ItemPanelFocus {
            post_id: None,
            tab: (tab == ItemTab::Files).then_some(ItemPanelTab::Files),
        };
        cx.emit(ItemScreenEvent::LocationChanged(ItemPanelFocus::default()));
    }

    pub(crate) fn show_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select_tab(ItemTab::Updates, window, cx);
    }

    pub(crate) fn open_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.desktop {
            self.select_tab(ItemTab::Activity, window, cx);
        } else if self
            .updates
            .update(cx, |updates, cx| updates.open_rich_panel(window, cx))
        {
            self.rich_tab = ItemTab::Activity;
            self.rich_entry_tab = ItemTab::Activity;
            self.activity
                .update(cx, |activity, cx| activity.activate(window, cx));
            cx.notify();
        }
    }

    pub(crate) fn resume_from_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.reload(window, cx);
    }

    pub(crate) fn dismiss_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(cell) = self
            .file_previews
            .values()
            .find(|cell| cell.read(cx).native_preview_open())
            .cloned()
        {
            cell.update(cx, |cell, cx| cell.close_preview(window, cx));
            self.focus.focus(window, cx);
            return true;
        }
        if self.updates.read(cx).rich_composing() {
            if self.rich_tab != self.rich_entry_tab {
                self.rich_tab = self.rich_entry_tab;
                cx.notify();
                return true;
            }
            let from_activity = self.rich_entry_tab == ItemTab::Activity;
            self.rich_tab = ItemTab::Updates;
            self.rich_entry_tab = ItemTab::Updates;
            let handled = self
                .updates
                .update(cx, |updates, cx| updates.rich_back(window, cx));
            // Activity can open from Columns, where the updates editor has no
            // mounted focus handle. Restore keyboard Back to the item itself.
            if from_activity
                && !self.updates.read(cx).rich_composing()
                && self.tab != ItemTab::Updates
            {
                self.focus.focus(window, cx);
            }
            return handled;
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
        self.rich_tab = ItemTab::Updates;
        self.rich_entry_tab = ItemTab::Updates;
        true
    }

    fn load_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_files_page(0, window, cx);
    }

    fn load_files_page(&mut self, offset: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.files_request.is_some() {
            return;
        }
        if offset == 0 {
            self.files = vec![ItemFileGroup {
                title: "Files".into(),
                page: None,
                error: None,
            }];
            self.files_loaded = false;
        } else if let Some(group) = self.files.first_mut() {
            group.error = None;
        }
        self.files_failed_offset = None;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.files_request = Some(cx.spawn_in(window, async move |screen, cx| {
            let result =
                crate::session::read_item_files(&session, board, item, offset, &executor).await;
            let _ = screen.update_in(cx, |screen, window, cx| {
                screen.files_request = None;
                if let Some(group) = screen.files.first_mut() {
                    match result {
                        Ok(mut page) => {
                            if offset > 0
                                && let Some(previous) = &group.page
                            {
                                let mut files = previous.files.clone();
                                for file in page.files {
                                    if let Some(accepted) =
                                        files.iter_mut().find(|accepted| accepted.id == file.id)
                                    {
                                        *accepted = file;
                                    } else {
                                        files.push(file);
                                    }
                                }
                                page.files = files;
                            }
                            group.page = Some(page);
                        }
                        Err(error) => {
                            group.error = Some(crate::home::reason(&error).to_owned().into());
                            screen.files_failed_offset = Some(offset);
                        }
                    }
                }
                screen.files_loaded = true;
                screen.load_file_thumbnails(window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load_file_thumbnails(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.desktop || self.updates.read(cx).rich_composing() {
            return;
        }
        let files = self
            .files
            .iter()
            .filter_map(|group| group.page.as_ref())
            .flat_map(|page| page.files.iter())
            .cloned()
            .collect::<Vec<_>>();
        self.file_thumbnails
            .retain(|id, _| files.iter().any(|file| file.id == *id));
        self.file_thumbnail_tasks
            .retain(|id, _| files.iter().any(|file| file.id == *id));
        for file in files {
            if !native_file_is_image(&file) || self.file_thumbnails.contains_key(&file.id) {
                continue;
            }
            let id = file.id;
            self.file_thumbnails.insert(id, None);
            let (session, board, item) = (self.session.clone(), self.board, self.item);
            let executor = cx.background_executor().clone();
            let svg = cx.svg_renderer().clone();
            self.file_thumbnail_tasks.insert(
                id,
                cx.spawn_in(window, async move |owner, cx| {
                    let image =
                        match crate::session::read_item_file(&session, board, item, id, &executor)
                            .await
                        {
                            Ok(bytes) => crate::groups::files::attachment_image(
                                &session,
                                if file.content_type == "application/octet-stream" {
                                    ""
                                } else {
                                    &file.content_type
                                },
                                bytes,
                                svg,
                                &executor,
                            )
                            .await
                            .map(|(image, _)| image),
                            Err(_) => None,
                        };
                    let _ = owner.update_in(cx, |screen, _, cx| {
                        if screen.file_thumbnails.contains_key(&id) {
                            screen.file_thumbnails.insert(id, image);
                        }
                        screen.file_thumbnail_tasks.remove(&id);
                        cx.notify();
                    });
                }),
            );
        }
    }

    fn file_preview_cell(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FilesCell>> {
        let Some(preview) = &self.preview else {
            return None;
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
                cell.configure(self.presentation, preview.can_edit, false, cx);
                cell.set_preview_safe_area(self.safe_top, self.safe_bottom, cx);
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
                    FilesEvent::RemoveFailed(error) => {
                        screen.file_error = Some(crate::home::reason(error).to_owned().into());
                        cx.notify();
                    }
                    FilesEvent::PreviewClosed => {
                        screen.focus.focus(window, cx);
                        cx.notify();
                    }
                },
            ));
            self.file_subscriptions
                .push(cx.observe(&cell, |_, _, cx| cx.notify()));
            self.file_previews.insert(self.item, cell.clone());
            cell
        };
        cell.update(cx, |cell, cx| {
            cell.configure(self.presentation, preview.can_edit, false, cx);
            cell.set_preview_safe_area(self.safe_top, self.safe_bottom, cx);
        });
        Some(cell)
    }

    fn open_file_preview(&mut self, file: &FileEntry, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cell) = self.file_preview_cell(window, cx) {
            cell.update(cx, |cell, cx| cell.open_file(file, window, cx));
            cx.notify();
        }
    }

    fn open_file_options(&mut self, file: FileEntry, window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.weak_entity();
        let can_delete = file.post_id.is_none()
            && file.can_remove
            && self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.can_edit);
        window.open_sheet_at(Placement::Bottom, cx, move |sheet, _, _| {
            let open = owner.clone();
            let remove = owner.clone();
            let file_open = file.clone();
            let file_remove = file.clone();
            sheet.title(file.name.clone()).size(px(if can_delete || file.post_id.is_some() { 280. } else { 220. }))
                .rounded(px(24.)).overlay_closable(true)
                .child(div().flex().flex_col().gap(px(8.)).pb(px(24.))
                    .child(Button::new(SharedString::from(format!("mobile-item-file-menu-open-{}", file.id)))
                        .label("Open").h(px(44.)).w_full().on_click(move |_, window, cx| {
                            window.close_sheet(cx);
                            let _ = open.update(cx, |screen, cx| screen.open_file_preview(&file_open, window, cx));
                        }))
                    .when(file.post_id.is_some(), |actions| actions.child(
                        Button::new(SharedString::from(format!("mobile-item-file-menu-readonly-{}", file.id)))
                            .label("Why this file is read-only").h(px(44.)).w_full().on_click(|_, window, cx| {
                                window.close_sheet(cx);
                                window.open_alert_dialog(cx, |alert, _, _| alert.title("File is read-only")
                                    .child(div().id("mobile-item-file-readonly-reason").test_support()
                                        .aria_label("This attachment belongs to an update. Delete its source update to remove it.")
                                        .child("This attachment belongs to an update. Delete its source update to remove it.")));
                            })))
                    .when(can_delete, |actions| actions.child(
                        Button::new(SharedString::from(format!("mobile-item-file-menu-delete-{}", file.id)))
                            .danger().label("Delete file").h(px(44.)).w_full().on_click(move |_, window, cx| {
                                window.close_sheet(cx);
                                let _ = remove.update(cx, |screen, cx| screen.confirm_remove_file(file_remove.clone(), window, cx));
                            })))
                    .child(Button::new(SharedString::from(format!("mobile-item-file-menu-cancel-{}", file.id)))
                        .label("Cancel").h(px(44.)).w_full().on_click(|_, window, cx| window.close_sheet(cx))))
        });
    }

    fn confirm_remove_file(
        &mut self,
        file: FileEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if file.post_id.is_some()
            || !file.can_remove
            || !self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.can_edit)
        {
            return;
        }
        let owner = cx.weak_entity();
        let native = !self.desktop && !self.updates.read(cx).rich_composing();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let owner = owner.clone();
            let id = file.id;
            let title = if native { "Delete file?" } else { "Delete this file?" };
            alert.title(div().id("item-file-delete-confirmation").test_support().aria_label(title).child(title)).confirm().ok_text("Delete").cancel_text("Cancel")
                .when(native, |alert| alert.child(format!("Delete “{}”? The server will remove it and queue its stored content for cleanup.", file.name)))
                .on_ok(move |_, window, cx| {
                    let _ = owner.update(cx, |screen, cx| {
                        if !screen.preview.as_ref().is_some_and(|preview| preview.can_edit) { return; }
                        let page = screen.files.iter().filter_map(|group| group.page.as_ref())
                            .find(|page| page.files.iter().any(|file| file.id == id && file.post_id.is_none() && file.can_remove)).cloned();
                        if let Some(page) = page {
                            screen.file_error = None;
                            if let Some(cell) = screen.file_preview_cell(window, cx) {
                                cell.update(cx, |cell, cx| cell.remove_from_item(page, id, window, cx));
                            }
                        }
                    });
                    true
                })
        });
    }

    fn load_file_draft(&mut self, actor: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let key = format!("item-files:{actor}:{}:{}", self.board, self.item);
        if self.file_draft_key.as_ref() == Some(&key) {
            return;
        }
        self.pending_files.clear();
        self.file_upload = None;
        self.uploading = false;
        self.file_draft_key = Some(key.clone());
        self.file_journal = Rc::new(RefCell::new(FileDraftJournal::default()));
        self.file_thumbnails.clear();
        self.file_thumbnail_tasks.clear();
        let session = self.session.clone();
        cx.spawn_in(window, async move |owner, cx| {
            let loaded = session.read_cell_draft(key.clone()).await;
            let _ = owner.update_in(cx, |screen, _, cx| {
                if screen.file_draft_key.as_ref() != Some(&key) {
                    return;
                }
                screen.file_journal.borrow_mut().loaded = true;
                match loaded {
                    Ok(saved) => {
                        if let Some(saved) = &saved
                            && let Ok(files) = serde_json::from_str::<Vec<PendingItemFile>>(saved)
                        {
                            screen.pending_files = files
                                .into_iter()
                                .filter(|file| !file.id.is_nil() && !file.name.is_empty())
                                .collect();
                        }
                        screen.file_journal.borrow_mut().stored = saved;
                        screen.persist_file_draft(cx);
                    }
                    Err(()) => screen.file_journal.borrow_mut().failed = true,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn persist_file_draft(&self, cx: &mut Context<Self>) {
        let Some(key) = self.file_draft_key.clone() else {
            return;
        };
        let wanted = (!self.pending_files.is_empty())
            .then(|| serde_json::to_string(&self.pending_files).ok())
            .flatten();
        {
            let mut journal = self.file_journal.borrow_mut();
            journal.wanted = wanted;
            if !journal.loaded
                || journal.writing
                || journal.failed
                || journal.wanted == journal.stored
            {
                return;
            }
            journal.writing = true;
        }
        let (session, journal) = (self.session.clone(), self.file_journal.clone());
        // Complete metadata writes even if the item pane closes meanwhile.
        cx.spawn(async move |owner, cx| {
            loop {
                let (expected, wanted) = {
                    let mut journal = journal.borrow_mut();
                    if journal.wanted == journal.stored {
                        journal.writing = false;
                        break;
                    }
                    (journal.stored.clone(), journal.wanted.clone())
                };
                let result = session
                    .update_cell_draft(key.clone(), expected, wanted.clone())
                    .await;
                let mut journal = journal.borrow_mut();
                if result == Ok(true) {
                    journal.stored = wanted;
                } else {
                    journal.failed = true;
                    journal.writing = false;
                    break;
                }
            }
            let _ = owner.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn upload_to_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.uploading
            || !self.file_journal.borrow().loaded
            || !self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.can_edit)
        {
            return;
        }
        let picked = self.session.pick_item_file(cx);
        self.uploading = true;
        self.file_error = None;
        self.file_upload = Some(
            cx.spawn_in(window, async move |screen, cx| match picked.await {
                Ok(Some(files)) if !files.is_empty() => {
                    let _ = screen.update_in(cx, |screen, window, cx| {
                        screen.file_upload = None;
                        screen.uploading = false;
                        let mut previous = std::mem::take(&mut screen.pending_files);
                        screen.pending_files = files
                            .into_iter()
                            .map(|selected| {
                                let id = previous
                                    .iter()
                                    .position(|file| file.name == selected.name())
                                    .map(|index| previous.remove(index).id)
                                    .unwrap_or_else(Uuid::new_v4);
                                PendingItemFile {
                                    id,
                                    name: selected.name().to_owned(),
                                    selected: Some(selected),
                                    content: None,
                                }
                            })
                            .collect();
                        screen.persist_file_draft(cx);
                        screen.retry_item_upload(window, cx);
                    });
                }
                result => {
                    let _ = screen.update_in(cx, |screen, _, cx| {
                        screen.uploading = false;
                        screen.file_upload = None;
                        screen.file_error = result.err().map(SharedString::from);
                        cx.notify();
                    });
                }
            }),
        );
        cx.notify();
    }

    fn retry_item_upload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.uploading
            || self.pending_files.is_empty()
            || !self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.can_edit)
        {
            return;
        }
        self.uploading = true;
        self.file_error = None;
        let pending = self.pending_files.clone();
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.file_upload = Some(cx.spawn_in(window, async move |screen, cx| {
            let mut failure = None;
            for pending in pending {
                let Some(selected) = pending.selected else {
                    failure = Some("Select the file again to resume this upload.".to_owned());
                    break;
                };
                if selected.size() > boardcraft_client::MAXIMUM_FILE_BYTES {
                    failure = Some(format!(
                        "{} exceeds the 10 MiB file limit.",
                        selected.name()
                    ));
                    break;
                }
                let bytes = match pending.content {
                    Some(bytes) => bytes,
                    None => match selected.read().await {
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
                    },
                };
                // Keep the exact bytes and operation ID for an explicit retry.
                let retained = bytes.clone();
                let _ = screen.update_in(cx, |screen, _, cx| {
                    if let Some(file) = screen
                        .pending_files
                        .iter_mut()
                        .find(|file| file.id == pending.id)
                    {
                        file.content = Some(retained);
                    }
                    cx.notify();
                });
                let current = match crate::session::read_item_files(
                    &session, board, item, 0, &executor,
                )
                .await
                {
                    Ok(current) => current,
                    Err(error) => {
                        failure = Some(crate::home::reason(&error).to_owned());
                        break;
                    }
                };
                let input = UploadItemFile::new(
                    pending.id,
                    selected.name().to_owned(),
                    bytes,
                    current.item_revision,
                );
                if let Err(error) =
                    crate::session::upload_item_file(&session, board, item, input, &executor).await
                {
                    failure = Some(crate::home::reason(&error).to_owned());
                    break;
                }
                let _ = screen.update_in(cx, |screen, _, cx| {
                    screen.pending_files.retain(|file| file.id != pending.id);
                    screen.persist_file_draft(cx);
                    cx.notify();
                });
            }
            let _ = screen.update_in(cx, |screen, window, cx| {
                screen.uploading = false;
                screen.file_upload = None;
                screen.load_files(window, cx);
                screen.file_error = failure.map(SharedString::from);
                screen.reload(window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn pending_file_controls(&self, can_edit: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.desktop && !self.updates.read(cx).rich_composing() {
            return None;
        }
        let file = self.pending_files.first()?;
        let reselect = file.selected.is_none();
        Some(
            div()
                .id("item-files-pending")
                .test_support()
                .aria_label(SharedString::from(file.name.clone()))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(file.name.clone())
                .when(reselect, |row| {
                    row.child("Select the file again to resume this upload.")
                })
                .when(self.file_journal.borrow().failed, |row| {
                    row.child("Keep this item open; upload recovery could not be saved.")
                })
                .child(
                    Button::new("item-files-retry-upload")
                        .small()
                        .ghost()
                        .label(if reselect {
                            "Select file"
                        } else {
                            "Retry upload"
                        })
                        .disabled(self.uploading || !can_edit)
                        .on_click(cx.listener(move |screen, _, window, cx| {
                            if reselect {
                                screen.upload_to_item(window, cx)
                            } else {
                                screen.retry_item_upload(window, cx)
                            }
                        })),
                )
                .child(
                    Button::new("item-files-cancel-upload")
                        .small()
                        .ghost()
                        .label("Cancel")
                        .disabled(self.uploading)
                        .on_click(cx.listener(|screen, _, _, cx| {
                            screen.pending_files.clear();
                            screen.file_error = None;
                            screen.persist_file_draft(cx);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn set_desktop_close_label(&mut self, label: &'static str, cx: &mut Context<Self>) {
        self.desktop_close_label = label;
        cx.notify();
    }

    pub(crate) fn set_safe_area(&mut self, top: Pixels, bottom: Pixels, cx: &mut Context<Self>) {
        self.safe_top = top;
        self.safe_bottom = bottom;
        for cell in self.file_previews.values() {
            cell.update(cx, |cell, cx| cell.set_preview_safe_area(top, bottom, cx));
        }
        cx.notify();
    }

    pub(crate) fn set_keyboard_occlusion(&mut self, bottom: Pixels, cx: &mut Context<Self>) {
        if self.keyboard_occlusion != bottom {
            self.keyboard_occlusion = bottom;
            self.updates
                .update(cx, |updates, cx| updates.reveal_input(cx));
            cx.notify();
        }
    }

    pub(crate) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activity
            .update(cx, |activity, cx| activity.refresh(window, cx));
        self.scheduled
            .update(cx, |scheduled, cx| scheduled.refresh(window, cx));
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
                        if screen.dont_miss_root.is_none() {screen.load_file_draft(actor, window, cx);}
                        screen.updates.update(cx, |updates, cx| {
                            updates.set_actor(actor, window, cx);
                            updates.set_context(preview.item_name.clone(), preview.board_name.clone(), preview.people.clone(), cx);
                        });
                        if preview.columns.cells.iter().any(|cell| matches!(&cell.value, boardcraft_client::CellValue::TimeTracking(value) if value.running_since.is_some())) {
                            screen.time_tick.get_or_insert_with(|| crate::groups::timer_tick(cx));
                        } else {
                            screen.time_tick = None;
                        }
                        screen.preview = Some(preview);
                        screen.message = SharedString::default();
                        screen.failed = false;
                        if let Some(root)=screen.dont_miss_root {
                            screen.updates.update(cx, |updates,cx|updates.open_linked_update(root,window,cx));
                            cx.notify();
                            return;
                        }
                        if let Some(target) = screen.pending_target.take() {
                            screen.apply_target(target, window, cx);
                        }
                        if matches!(screen.tab, ItemTab::Files) {
                            screen.load_files(window, cx);
                        } else if matches!(screen.tab, ItemTab::Scheduled) {
                            screen
                                .updates
                                .update(cx, |updates, cx| updates.activate(window, cx));
                            screen
                                .scheduled
                                .update(cx, |scheduled, cx| scheduled.activate(window, cx));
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

    fn begin_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.title_editing
            || !self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.can_edit)
        {
            return;
        }
        self.title_editing = true;
        self.title_error = None;
        self.title_conflict = false;
        let title = self.current_title();
        self.title_input.update(cx, |input, cx| {
            input.set_value(title, window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.title_request = Some(cx.spawn_in(window, async move |screen, cx| {
            let result = crate::session::name_for_retry(&session, board, item, &executor).await;
            let _ = screen.update_in(cx, |screen, _, cx| {
                if !screen.title_editing {
                    return;
                }
                match result {
                    Ok(accepted) => screen.title_baseline = Some(accepted),
                    Err(error) => screen.title_error = Some(crate::home::reason(&error).into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn finish_title(&mut self, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.title_editing = false;
        self.title_baseline = None;
        self.title_error = None;
        self.title_conflict = false;
        self.title_request = None;
        if focus {
            self.title_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn save_title(&mut self, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.title_editing || self.title_saving || (!focus && self.title_error.is_some()) {
            return;
        }
        let Some(baseline) = self.title_baseline.clone() else {
            return;
        };
        let title = self.title_input.read(cx).value().trim().to_owned();
        if title.is_empty() {
            self.title_error = Some("Enter an item name.".into());
            cx.notify();
            return;
        }
        if title == baseline.title && !self.title_conflict {
            self.finish_title(focus, window, cx);
            return;
        }
        self.title_saving = true;
        self.title_error = None;
        let (session, board, item, conflict) = (
            self.session.clone(),
            self.board,
            self.item,
            self.title_conflict,
        );
        let executor = cx.background_executor().clone();
        self.title_request = Some(cx.spawn_in(window, async move |screen, cx| {
            let result = async {
                let revision = if conflict {
                    crate::session::name_for_retry(&session, board, item, &executor)
                        .await?
                        .revision
                } else {
                    baseline.revision
                };
                crate::session::rename(
                    &session,
                    board,
                    item,
                    &NameEdit { title, revision },
                    &executor,
                )
                .await
            }
            .await;
            let _ = screen.update_in(cx, |screen, window, cx| {
                screen.title_saving = false;
                match result {
                    Ok(saved) => {
                        screen.title = saved.title.clone();
                        if let Some(preview) = &mut screen.preview {
                            preview.item_name = saved.title;
                        }
                        screen.finish_title(focus, window, cx);
                        screen.reload(window, cx);
                    }
                    Err(error) => {
                        screen.title_conflict = error == boardcraft_client::EditError::Conflict;
                        screen.title_error = Some(if screen.title_conflict {
                            "The item changed. Press Enter to save your name over the latest value."
                                .into()
                        } else {
                            crate::home::reason(&error).into()
                        });
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    fn pane_title(&self, font_size: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let title = self.current_title();
        div()
            .id("desktop-item-title")
            .role(Role::Heading)
            .aria_label(title.clone())
            .test_support()
            .flex_1()
            .min_w_0()
            .text_size(font_size)
            .line_height(gpui_kit::relative(1.4))
            .font_weight(FontWeight::SEMIBOLD)
            .on_mouse_down_out(
                cx.listener(|view, event: &gpui_kit::MouseDownEvent, window, cx| {
                    if event.button == gpui_kit::MouseButton::Left {
                        view.save_title(false, window, cx);
                    }
                }),
            )
            .child(if self.title_editing {
                div()
                    .capture_action(cx.listener(
                        |view, _: &gpui_kit::component::input::Enter, window, cx| {
                            if view.title_input.update(cx, |input, cx| {
                                input.marked_text_range(window, cx).is_some()
                            }) {
                                cx.propagate();
                                return;
                            }
                            view.save_title(true, window, cx);
                            cx.stop_propagation();
                        },
                    ))
                    .capture_action(cx.listener(
                        |view, _: &gpui_kit::component::input::Escape, window, cx| {
                            if view.title_input.update(cx, |input, cx| {
                                input.marked_text_range(window, cx).is_some()
                            }) {
                                cx.propagate();
                                return;
                            }
                            if !view.title_saving {
                                view.finish_title(true, window, cx);
                            }
                            cx.stop_propagation();
                        },
                    ))
                    .child(
                        Textarea::new(&self.title_input)
                            .accessibility_id("item-title-input")
                            .aria_label("Item name")
                            .readonly(self.title_saving || self.title_baseline.is_none())
                            .text_size(font_size)
                            .font_weight(FontWeight::SEMIBOLD)
                            .w_full(),
                    )
                    .into_any_element()
            } else if self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.can_edit)
            {
                Button::new("item-title-rename")
                    .ghost()
                    .p_0()
                    .h_auto()
                    .text_size(font_size)
                    .font_weight(FontWeight::SEMIBOLD)
                    .w_full()
                    .track_focus(&self.title_focus)
                    .accessibility_label(format!("Rename item: {title}"))
                    .child(
                        div()
                            .w_full()
                            .text_left()
                            .text_size(font_size)
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_normal()
                            .child(title),
                    )
                    .on_click(cx.listener(|view, _, window, cx| view.begin_title(window, cx)))
                    .into_any_element()
            } else {
                div().child(title).into_any_element()
            })
            .children(self.title_error.as_ref().map(|error| {
                div()
                    .id("item-title-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .text_size(px(14.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(cx.theme().danger)
                    .child(error.clone())
            }))
            .into_any_element()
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

    fn share_item(&self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.session.item_link(self.board, None, self.item);
        let title = self.current_title();
        let share = cx.new(|cx| {
            ShareLink::new(
                self.session.clone(),
                title,
                address,
                ShareTarget::Item,
                None,
                window,
                cx,
            )
        });
        let width = (window.viewport_size().width - px(24.))
            .min(px(620.))
            .max(px(0.));
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title("Share item").w(width).child(share.clone())
        });
    }

    fn update_via_email(&self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| {
            let mut dialog = ItemUpdateEmail {
                session: self.session.clone(),
                board: self.board,
                item: self.item,
                address: None,
                input: cx.new(|cx| InputState::new(window, cx)),
                error: None,
                copy_status: None,
                request: None,
            };
            dialog.load(window, cx);
            dialog
        });
        window.open_dialog(cx, move |builder, _, _| {
            builder.title("Update via email").child(dialog.clone())
        });
    }

    fn pane_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let actor_name = self
            .preview
            .as_ref()
            .and_then(|preview| {
                preview
                    .people
                    .iter()
                    .find(|person| person.id == preview.columns.actor_id)
            })
            .map(|person| person.username.as_str())
            .unwrap_or("");
        let initials: String = actor_name
            .split_whitespace()
            .take(2)
            .filter_map(|word| word.chars().next())
            .flat_map(char::to_uppercase)
            .collect();
        let weak = cx.weak_entity();
        div()
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .child(
                div()
                    .id("item-pane-avatar")
                    .test_support()
                    .aria_label(actor_name.to_owned())
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(cx.theme().accent)
                    .text_color(cx.theme().accent_foreground)
                    .text_size(px(12.))
                    .child(initials),
            )
            .child(
                Button::new("item-pane-share")
                    .outline()
                    .label("Share")
                    .accessibility_label("Share item")
                    .on_click(cx.listener(|view, _, window, cx| view.share_item(window, cx))),
            )
            .child(
                Button::new("item-pane-options")
                    .ghost()
                    .icon(gpui_kit::assets::IconName::Ellipsis)
                    .accessibility_label("Item options")
                    .dropdown_menu(move |menu, _, _| {
                        let reload = weak.clone();
                        let copy = weak.clone();
                        let open = weak.clone();
                        menu.item(PopupMenuItem::new("Reload item").on_click(
                            move |_, window, cx| {
                                let _ = reload.update(cx, |view, cx| view.reload(window, cx));
                            },
                        ))
                        .item(
                            PopupMenuItem::new("Copy link to item").on_click(move |_, _, cx| {
                                let _ = copy.update(cx, |view, cx| {
                                    view.session.write_text_to_clipboard(
                                        view.session.item_link(view.board, None, view.item),
                                        cx,
                                    );
                                });
                            }),
                        )
                        .item(
                            PopupMenuItem::new("Open item in new tab").on_click(move |_, _, cx| {
                                let _ = open.update(cx, |view, cx| {
                                    cx.open_url(
                                        &view.session.item_link(view.board, None, view.item),
                                    )
                                });
                            }),
                        )
                    }),
            )
            .into_any_element()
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
                                    let _ = activity
                                        .update(cx, |screen, cx| screen.open_activity(window, cx));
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

    fn save_approval(
        &mut self,
        column: Uuid,
        checked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(preview) = &self.preview else { return };
        if self.approval_save.is_some()
            || !preview.can_edit
            || !preview.can_approve
            || !preview
                .columns
                .columns
                .iter()
                .any(|c| c.id == column && c.legacy_field.as_deref() == Some("approved"))
        {
            return;
        }
        let Some(cell) = preview.columns.cells.iter().find(|c| c.column_id == column) else {
            return;
        };
        let edit = boardcraft_client::CellEdit {
            revision: cell.revision,
            value: CellValue::Checkbox(Some(checked)),
        };
        self.approval_error = None;
        let (binding, board, item, executor) = (
            self.session.clone(),
            self.board,
            self.item,
            cx.background_executor().clone(),
        );
        self.approval_save = Some(cx.spawn_in(w, async move |screen, cx| {
            let saved =
                crate::session::save_cell(&binding, board, column, item, &edit, &executor).await;
            _ = screen.update_in(cx, |screen, w, cx| {
                screen.approval_save = None;
                match saved {
                    Ok(cell) => {
                        if let Some(preview) = &mut screen.preview
                            && let Some(current) = preview
                                .columns
                                .cells
                                .iter_mut()
                                .find(|c| c.column_id == column)
                            && cell.revision >= current.revision
                        {
                            *current = cell.clone();
                        }
                        cx.emit(ItemScreenEvent::CellSaved { board, cell });
                    }
                    Err(error) => screen.approval_error = Some(crate::home::reason(&error).into()),
                }
                screen.reload(w, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn columns_body(&self, cx: &mut Context<Self>) -> AnyElement {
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
        let selected = self.work_column;
        let mut order: Vec<usize> = Vec::with_capacity(preview.columns.columns.len());
        if let Some(position) = preview
            .columns
            .columns
            .iter()
            .position(|column| Some(column.id) == selected)
        {
            order.push(position);
        }
        for (index, column) in preview.columns.columns.iter().enumerate() {
            if Some(column.id) != selected {
                order.push(index);
            }
        }
        let cache = self.columns_row_heights.clone();
        let heights: Vec<f32> = order
            .iter()
            .map(|index| {
                let key = column_row_key(preview.columns.columns[*index].id);
                cache.borrow().get(&key).copied().unwrap_or(40.) + 33.
            })
            .collect();
        let sizes: Rc<Vec<gpui_kit::Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let order = Rc::new(order);
        let cache_in = cache.clone();
        let list = v_virtual_list(
            cx.entity(),
            "item-columns-list",
            sizes,
            move |this, visible, _window, cx| {
                let Some(preview) = &this.preview else {
                    return Vec::new();
                };
                let personal = this.session.user_presentation();
                visible
                    .filter_map(|index| {
                        let column_index = *order.get(index)?;
                        let column = preview.columns.columns.get(column_index)?;
                        let value =
                            crate::item_value::display_value(preview, column, &personal, this.desktop);
                        let shown = if value.is_empty()
                            && matches!(column.kind, ColumnKind::Formula | ColumnKind::Mirror)
                            && !this.desktop
                        {
                            "Not set".to_owned()
                        } else if value.is_empty() {
                            "—".to_owned()
                        } else {
                            value
                        };
                        let column_id = column.id;
                        let writable_extraction = !this.desktop
                            && preview.can_edit
                            && column.kind == ColumnKind::ExtractInfo;
                        let value =
                            if column.legacy_field.as_deref() == Some("approved")
                                && column.kind == ColumnKind::Checkbox
                            {
                                let current = preview
                                    .columns
                                    .cells
                                    .iter()
                                    .find(|c| c.column_id == column_id);
                                let checked = current.is_some_and(|c| {
                                    matches!(c.value, CellValue::Checkbox(Some(true)))
                                });
                                div().flex().flex_col().child(
                                    gpui_kit::component::checkbox::Checkbox::new("item-approval")
                                        .checked(checked)
                                        .accessibility_label(format!(
                                            "Approve {}",
                                            preview.item_name
                                        ))
                                        .min_h(px(44.))
                                        .disabled(
                                            !preview.can_edit
                                                || !preview.can_approve
                                                || current.is_none()
                                                || this.approval_save.is_some(),
                                        )
                                        .on_change(cx.listener(
                                            move |screen, checked, w, cx| {
                                                screen.save_approval(column_id, *checked, w, cx)
                                            },
                                        )),
                                ).children(this.approval_error.as_ref().map(|error| div().id("approval-error").role(Role::Alert).text_color(cx.theme().danger).child(error.clone()))).into_any_element()
                            } else if let Some(field) = this
                                .extraction
                                .as_ref()
                                .filter(|field| field.column == column_id)
                            {
                                this.extraction_field(field, &shown, cx).into_any_element()
                            } else {
                                div()
                                    .id(SharedString::from(format!(
                                        "mobile-item-value-{column_id}"
                                    )))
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
                                    .child(if !this.desktop && column.kind == ColumnKind::Location {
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
                                            move |screen, _, w, cx| {
                                                screen.edit_extraction(column_id, w, cx)
                                            },
                                        ))
                                    })
                                    .into_any_element()
                            };
                        let field = div()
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
                                !this.desktop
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
                            );
                        let key = column_row_key(column_id);
                        let weak = cx.weak_entity();
                        let cache = cache_in.clone();
                        let field = field.on_prepaint(move |bounds, _, cx| {
                            let measured = f32::from(bounds.size.height);
                            let changed = {
                                let mut map = cache.borrow_mut();
                                match map.get(&key) {
                                    Some(old) if (*old - measured).abs() <= 0.5 => false,
                                    _ => {
                                        map.insert(key, measured);
                                        true
                                    }
                                }
                            };
                            if changed {
                                let _ = weak.update(cx, |_, cx| cx.notify());
                            }
                        });
                        Some(
                            div()
                                .w_full()
                                .h(row_sizes.get(index)?.height)
                                .child(field)
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.columns_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full();
        list.into_any_element()
    }

    fn native_file_tile(&self, file: &FileEntry, cx: &mut Context<Self>) -> AnyElement {
        let id = file.id;
        let thumbnail_file = file.clone();
        let name_file = file.clone();
        let options_file = file.clone();
        let image = self
            .file_thumbnails
            .get(&id)
            .and_then(|image| image.as_ref())
            .cloned();
        let preview = div()
            .id(SharedString::from(format!("mobile-item-file-open-{id}")))
            .test_support()
            .role(Role::Button)
            .aria_label(file.name.clone())
            .w(px(166.))
            .h(px(112.))
            .overflow_hidden()
            .on_click(cx.listener(move |screen, _, window, cx| {
                screen.open_file_preview(&thumbnail_file, window, cx)
            }))
            .child(if native_file_is_image(file) {
                div()
                    .size_full()
                    .children(image.map(|image| {
                        use gpui_kit::StyledImage;
                        gpui_kit::img(image)
                            .w(px(166.))
                            .h(px(112.))
                            .object_fit(gpui_kit::ObjectFit::Cover)
                    }))
                    .into_any_element()
            } else {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(24.))
                    .text_color(cx.theme().muted_foreground)
                    .bg(cx.theme().muted)
                    .child(native_file_kind(&file.name))
                    .into_any_element()
            });
        div()
            .id(SharedString::from(format!("mobile-item-file-entry-{id}")))
            .test_support()
            .aria_label(file.name.clone())
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(168.))
            .h(px(168.))
            .mr(px(8.))
            .mb(px(16.))
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(16.))
            .bg(cx.theme().background)
            .overflow_hidden()
            .child(preview)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(54.))
                    .pl(px(9.))
                    .pr(px(4.))
                    .pb(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id(SharedString::from(format!("mobile-item-file-name-{id}")))
                                    .test_support()
                                    .role(Role::Button)
                                    .aria_label(file.name.clone())
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_size(px(13.))
                                    .text_color(cx.theme().foreground)
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_ellipsis_middle()
                                            .child(file.name.clone()),
                                    )
                                    .on_click(cx.listener(move |screen, _, window, cx| {
                                        screen.open_file_preview(&name_file, window, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("mobile-item-file-detail-{id}")))
                                    .test_support()
                                    .aria_label(native_file_detail(file))
                                    .h(px(20.))
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(native_file_detail(file)),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("mobile-item-file-options-{id}")))
                            .ghost()
                            .icon(gpui_kit::assets::IconName::Ellipsis)
                            .accessibility_label(format!("Options for {}", file.name))
                            .w(px(44.))
                            .h(px(44.))
                            .p_0()
                            .text_size(px(18.))
                            .text_color(cx.theme().muted_foreground)
                            .on_click(cx.listener(move |screen, _, window, cx| {
                                screen.open_file_options(options_file.clone(), window, cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn native_files_direct(&self, cx: &App) -> bool {
        if self.preview.is_none() || self.desktop || self.updates.read(cx).rich_composing() {
            return false;
        }
        let total: u64 = self
            .files
            .iter()
            .filter_map(|group| group.page.as_ref().map(|page| page.total_count))
            .sum();
        !(self.files_loaded && total == 0 && self.files.iter().all(|group| group.error.is_none()))
    }

    fn native_files_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let files: Vec<&FileEntry> = self
            .files
            .iter()
            .filter_map(|group| group.page.as_ref())
            .flat_map(|page| &page.files)
            .collect();
        let bounds_width = f32::from(self.native_files_scroll.bounds().size.width);
        let columns = if bounds_width > 0. {
            ((bounds_width / 176.).floor() as usize).max(1)
        } else {
            cx.notify();
            2
        };
        let mut rows: Vec<NativeFilesRow> = Vec::new();
        let mut start = 0;
        while start < files.len() {
            rows.push(NativeFilesRow::Tiles(start));
            start += columns;
        }
        for (index, group) in self.files.iter().enumerate() {
            if group.error.is_some() {
                rows.push(NativeFilesRow::GroupError(index));
            }
        }
        if self.files_request.is_some() {
            rows.push(NativeFilesRow::Loading);
        }
        if self.file_error.is_some() {
            rows.push(NativeFilesRow::FileError);
        }
        let cache = self.native_files_row_heights.clone();
        let heights: Vec<f32> = rows
            .iter()
            .map(|row| {
                let measured = cache
                    .borrow()
                    .get(&row.code())
                    .copied()
                    .unwrap_or_else(|| row.fallback());
                measured
                    + if matches!(row, NativeFilesRow::Tiles(_)) {
                        0.
                    } else {
                        4.
                    }
            })
            .collect();
        let sizes: Rc<Vec<gpui_kit::Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let rows = Rc::new(rows);
        let cache_in = cache.clone();
        let list = v_virtual_list(
            cx.entity(),
            "mobile-item-file-tiles-list",
            sizes,
            move |this, visible, _window, cx| {
                visible
                    .filter_map(|index| {
                        let row = *rows.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content: AnyElement = match row {
                            NativeFilesRow::Tiles(start) => {
                                let files: Vec<&FileEntry> = this
                                    .files
                                    .iter()
                                    .filter_map(|group| group.page.as_ref())
                                    .flat_map(|page| &page.files)
                                    .collect();
                                let end = (start + columns).min(files.len());
                                div()
                                    .flex()
                                    .items_start()
                                    .children(
                                        files[start..end]
                                            .iter()
                                            .map(|file| this.native_file_tile(file, cx)),
                                    )
                                    .into_any_element()
                            }
                            NativeFilesRow::GroupError(group_index) => {
                                let group = this.files.get(group_index)?;
                                let error = group.error.as_ref()?;
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .id("mobile-item-file-error")
                                            .test_support()
                                            .role(Role::Alert)
                                            .text_size(px(13.))
                                            .my(px(6.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(error.clone()),
                                    )
                                    .child(
                                        Button::new("mobile-item-files-retry")
                                            .label(format!("Retry — {}", group.title))
                                            .h(px(44.))
                                            .w_full()
                                            .my(px(4.))
                                            .rounded(px(20.))
                                            .on_click(cx.listener(|screen, _, window, cx| {
                                                screen.load_files(window, cx)
                                            })),
                                    )
                                    .into_any_element()
                            }
                            NativeFilesRow::Loading => div()
                                .id("mobile-item-files-loading")
                                .test_support()
                                .role(Role::Status)
                                .text_size(px(13.))
                                .my(px(6.))
                                .text_color(cx.theme().muted_foreground)
                                .child("Loading files…")
                                .into_any_element(),
                            NativeFilesRow::FileError => {
                                let error = this.file_error.as_ref()?;
                                div()
                                    .id("mobile-item-files-error")
                                    .test_support()
                                    .role(Role::Alert)
                                    .aria_label(error.clone())
                                    .text_size(px(13.))
                                    .my(px(6.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(error.clone())
                                    .into_any_element()
                            }
                        };
                        let key = row.code();
                        let weak = cx.weak_entity();
                        let cache = cache_in.clone();
                        let content =
                            div()
                                .w_full()
                                .child(content)
                                .on_prepaint(move |bounds, _, cx| {
                                    let measured = f32::from(bounds.size.height);
                                    let changed = {
                                        let mut map = cache.borrow_mut();
                                        match map.get(&key) {
                                            Some(old) if (*old - measured).abs() <= 0.5 => false,
                                            _ => {
                                                map.insert(key, measured);
                                                true
                                            }
                                        }
                                    };
                                    if changed {
                                        let _ = weak.update(cx, |_, cx| cx.notify());
                                    }
                                });
                        Some(div().w_full().h(height).child(content).into_any_element())
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.native_files_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .flex_1()
        .min_h_0()
        .w_full();
        div()
            .id("mobile-item-files")
            .test_support()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .id("mobile-item-file-tiles")
                    .test_support()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(list),
            )
            .into_any_element()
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
            if self.desktop || self.updates.read(cx).rich_composing() {
                let disabled = !can_edit || self.uploading;
                let limit = boardcraft_client::MAXIMUM_FILE_BYTES / 1024 / 1024;
                let description: SharedString =
                    format!("Upload files from your computer · up to {limit} MiB").into();
                return div()
                    .id("mobile-item-files-empty")
                    .test_support()
                    .flex()
                    .flex_col()
                    .children(self.file_error.as_ref().map(|error| {
                        div()
                            .id("mobile-item-files-error")
                            .role(Role::Alert)
                            .aria_label(error.clone())
                            .test_support()
                            .text_size(px(13.))
                            .text_color(cx.theme().danger)
                            .child(error.clone())
                    }))
                    .children(self.pending_file_controls(can_edit, cx))
                    .child(
                        div().flex().mt(px(10.)).mb(px(16.)).child(
                            Button::new("item-files-upload")
                                .primary()
                                .small()
                                .h(px(32.))
                                .icon(gpui_kit::assets::IconName::Paperclip)
                                .label("Upload file")
                                .disabled(disabled)
                                .on_click(cx.listener(move |screen, _, window, cx| {
                                    screen.upload_to_item(window, cx);
                                })),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .py(px(65.))
                            .px(px(20.))
                            .text_color(cx.theme().foreground)
                            .child(
                                div().flex().justify_center().w(px(130.)).h(px(100.)).child(
                                    Icon::new(gpui_kit::assets::IconName::File).size(px(32.)),
                                ),
                            )
                            .child(
                                div()
                                    .id("mobile-item-files-title")
                                    .test_support()
                                    .aria_label("No files yet")
                                    .mt(px(30.))
                                    .text_size(px(18.))
                                    .line_height(px(27.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_center()
                                    .child("No files yet"),
                            )
                            .child(
                                div()
                                    .id("mobile-item-files-body")
                                    .test_support()
                                    .aria_label(description.clone())
                                    .my(px(14.))
                                    .text_size(px(14.))
                                    .line_height(px(21.))
                                    .text_center()
                                    .child(description),
                            )
                            .child(
                                Button::new("mobile-item-files-add")
                                    .ghost()
                                    .h(px(21.))
                                    .px(px(6.))
                                    .py_0()
                                    .label("Add file")
                                    .disabled(disabled)
                                    .on_click(cx.listener(move |screen, _, window, cx| {
                                        screen.upload_to_item(window, cx);
                                    })),
                            ),
                    )
                    .into_any_element();
            }
            return div()
                .id("mobile-item-files-empty")
                .test_support()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .pt(px(24.))
                .pb(px(40.))
                .px(px(8.))
                .children(self.file_error.as_ref().map(|error| {
                    div()
                        .id("mobile-item-files-error")
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .test_support()
                        .text_size(px(13.))
                        .text_color(cx.theme().danger)
                        .child(error.clone())
                }))
                .children(self.pending_file_controls(can_edit, cx))
                .children(
                    (!self.desktop && !self.updates.read(cx).rich_composing())
                        .then_some(self.files_empty_image.as_ref())
                        .flatten()
                        .map(|image| {
                            use gpui_kit::StyledImage;
                            gpui_kit::img(image.clone())
                                .w_full()
                                .max_w(px(332.))
                                .h(px(200.))
                                .object_fit(gpui_kit::ObjectFit::Contain)
                        }),
                )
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
                .into_any_element();
        }
        if !self.desktop && !self.updates.read(cx).rich_composing() {
            return self.native_files_body(cx);
        }
        self.files_virtual_body(cx)
    }

    fn files_list_direct(&self, cx: &App) -> bool {
        if self.preview.is_none() {
            return false;
        }
        let total: u64 = self
            .files
            .iter()
            .filter_map(|group| group.page.as_ref().map(|page| page.total_count))
            .sum();
        if self.files_loaded && total == 0 && self.files.iter().all(|group| group.error.is_none()) {
            return false;
        }
        self.desktop || self.updates.read(cx).rich_composing()
    }

    fn files_virtual_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(_preview) = &self.preview else {
            return div().into_any_element();
        };
        let mut rows: Vec<ItemFilesRow> = vec![ItemFilesRow::Header];
        for (group_index, group) in self.files.iter().enumerate() {
            if group.error.is_some() {
                rows.push(ItemFilesRow::GroupError(group_index));
            }
            let Some(page) = group.page.as_ref() else {
                if group.error.is_none() {
                    rows.push(ItemFilesRow::GroupLoading(group_index));
                }
                continue;
            };
            for file_index in 0..page.files.len() {
                rows.push(ItemFilesRow::File {
                    group: group_index,
                    file: file_index,
                });
            }
            if page.has_more && group.error.is_none() {
                rows.push(ItemFilesRow::LoadMore(group_index));
            }
        }
        let cache = self.files_row_heights.clone();
        let heights: Vec<f32> = rows
            .iter()
            .map(|row| {
                cache
                    .borrow()
                    .get(&row.code())
                    .copied()
                    .unwrap_or_else(|| row.fallback())
            })
            .collect();
        let sizes: Rc<Vec<gpui_kit::Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let rows = Rc::new(rows);
        let cache_in = cache.clone();
        let list = v_virtual_list(
            cx.entity(),
            "item-files-virtual-list",
            sizes,
            move |this, visible, _window, cx| {
                let can_edit = this
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.can_edit);
                visible
                    .filter_map(|index| {
                        let row = *rows.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content: AnyElement = match row {
                            ItemFilesRow::Header => {
                                let mut header = div()
                                    .flex()
                                    .flex_col()
                                    .children(this.pending_file_controls(can_edit, cx))
                                    .child(
                                        div().flex().mt(px(10.)).mb(px(16.)).child(
                                            Button::new("item-files-upload")
                                                .primary()
                                                .small()
                                                .h(px(32.))
                                                .icon(gpui_kit::assets::IconName::Paperclip)
                                                .label("Upload file")
                                                .disabled(!can_edit || this.uploading)
                                                .on_click(cx.listener(|screen, _, window, cx| {
                                                    screen.upload_to_item(window, cx)
                                                })),
                                        ),
                                    );
                                if let Some(error) = &this.file_error {
                                    header = header.child(
                                        div()
                                            .id("mobile-item-files-error")
                                            .role(Role::Alert)
                                            .test_support()
                                            .aria_label(error.clone())
                                            .text_size(px(13.))
                                            .text_color(cx.theme().danger)
                                            .child(error.clone()),
                                    );
                                }
                                header.into_any_element()
                            }
                            ItemFilesRow::GroupError(group_index) => {
                                let group = this.files.get(group_index)?;
                                let error = group.error.as_ref()?;
                                div()
                                    .id("item-files-page-error")
                                    .role(Role::Alert)
                                    .test_support()
                                    .aria_label(error.clone())
                                    .text_size(px(13.))
                                    .text_color(cx.theme().danger)
                                    .child(error.clone())
                                    .child(
                                        Button::new("mobile-item-files-retry")
                                            .text()
                                            .label("Retry")
                                            .disabled(this.files_request.is_some())
                                            .on_click(cx.listener(|screen, _, window, cx| {
                                                screen.load_files_page(
                                                    screen.files_failed_offset.unwrap_or(0),
                                                    window,
                                                    cx,
                                                )
                                            })),
                                    )
                                    .into_any_element()
                            }
                            ItemFilesRow::GroupLoading(group_index) => {
                                let group = this.files.get(group_index)?;
                                if group.page.is_some() || group.error.is_some() {
                                    return None;
                                }
                                div()
                                    .text_size(px(13.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Loading files…")
                                    .into_any_element()
                            }
                            ItemFilesRow::File { group, file } => {
                                let group = this.files.get(group)?;
                                let page = group.page.as_ref()?;
                                let file = page.files.get(file)?;
                                let id = file.id;
                                let file_for_open = file.clone();
                                let file_for_remove = file.clone();
                                let name = file.name.clone();
                                let source = if file.post_id.is_some() {
                                    "Update source"
                                } else {
                                    "Files gallery"
                                };
                                div()
                                    .id(SharedString::from(format!("mobile-item-file-entry-{id}")))
                                    .test_support()
                                    .flex()
                                    .items_center()
                                    .gap(px(16.))
                                    .p(px(14.))
                                    .my(px(10.))
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .rounded(px(6.))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("item-file-icon-{id}")))
                                            .test_support()
                                            .size(px(28.))
                                            .flex_shrink_0()
                                            .text_color(cx.theme().link)
                                            .child(
                                                Icon::new(gpui_kit::assets::IconName::File)
                                                    .size(px(28.)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "mobile-item-file-open-{id}"
                                                )))
                                                .text()
                                                .h_auto()
                                                .min_h_0()
                                                .min_w_0()
                                                .p_0()
                                                .justify_start()
                                                .text_size(px(14.))
                                                .line_height(px(20.))
                                                .text_color(gpui_kit::rgb(0x1565c0))
                                                .accessibility_label(name.clone())
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .whitespace_normal()
                                                        .text_left()
                                                        .child(name),
                                                )
                                                .on_click(cx.listener(
                                                    move |screen, _, window, cx| {
                                                        screen.open_file_preview(
                                                            &file_for_open,
                                                            window,
                                                            cx,
                                                        )
                                                    },
                                                )),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "item-file-detail-{id}"
                                                    )))
                                                    .test_support()
                                                    .mt(px(6.))
                                                    .text_size(px(12.))
                                                    .line_height(px(12.))
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(format!(
                                                        "{} · {source} · V1",
                                                        crate::groups::files::format_file_size(
                                                            file.size
                                                        )
                                                    )),
                                            ),
                                    )
                                    .when_some(file.post_id, |row, post| {
                                        row.child(
                                            Button::new(SharedString::from(format!(
                                                "item-file-go-update-{id}"
                                            )))
                                            .text()
                                            .h_auto()
                                            .min_h_0()
                                            .p_0()
                                            .text_color(gpui_kit::rgb(0x1565c0))
                                            .label("Go to update")
                                            .on_click(cx.listener(move |screen, _, window, cx| {
                                                screen.go_to_file_update(post, window, cx)
                                            })),
                                        )
                                    })
                                    .when(
                                        file.post_id.is_none() && file.can_remove && can_edit,
                                        |row| {
                                            row.child(
                                                Button::new(SharedString::from(format!(
                                                    "item-file-delete-{id}"
                                                )))
                                                .text()
                                                .size(px(18.))
                                                .p_0()
                                                .text_color(gpui_kit::rgb(0x1565c0))
                                                .icon(gpui_kit::assets::IconName::Close)
                                                .accessibility_label(format!(
                                                    "Delete {}",
                                                    file.name
                                                ))
                                                .tooltip(format!("Delete {}", file.name))
                                                .on_click(cx.listener(
                                                    move |screen, _, window, cx| {
                                                        screen.confirm_remove_file(
                                                            file_for_remove.clone(),
                                                            window,
                                                            cx,
                                                        )
                                                    },
                                                )),
                                            )
                                        },
                                    )
                                    .into_any_element()
                            }
                            ItemFilesRow::LoadMore(group_index) => {
                                let group = this.files.get(group_index)?;
                                let page = group.page.as_ref()?;
                                if !page.has_more || group.error.is_some() {
                                    return None;
                                }
                                let offset = page.offset + boardcraft_client::FILE_PAGE_SIZE;
                                Button::new("item-files-more")
                                    .text()
                                    .label("Load more files")
                                    .disabled(this.files_request.is_some())
                                    .on_click(cx.listener(move |screen, _, window, cx| {
                                        screen.load_files_page(offset, window, cx)
                                    }))
                                    .into_any_element()
                            }
                        };
                        let key = row.code();
                        let weak = cx.weak_entity();
                        let cache = cache_in.clone();
                        let content =
                            div()
                                .w_full()
                                .child(content)
                                .on_prepaint(move |bounds, _, cx| {
                                    let measured = f32::from(bounds.size.height);
                                    let changed = {
                                        let mut map = cache.borrow_mut();
                                        match map.get(&key) {
                                            Some(old) if (*old - measured).abs() <= 0.5 => false,
                                            _ => {
                                                map.insert(key, measured);
                                                true
                                            }
                                        }
                                    };
                                    if changed {
                                        let _ = weak.update(cx, |_, cx| cx.notify());
                                    }
                                });
                        Some(div().w_full().h(height).child(content).into_any_element())
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.files_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .flex_1()
        .min_h_0()
        .w_full();
        div()
            .id("mobile-item-files")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list)
            .into_any_element()
    }

    fn has_item_panels(&self) -> bool {
        self.preview.as_ref().is_some_and(|preview| {
            preview
                .extensions
                .iter()
                .any(|app| app.ui.item_panel.is_some())
        })
    }

    fn item_card_body(&self, cx: &mut Context<Self>) -> AnyElement {
        use boardcraft_client::plugins::ui::{Component, Source};
        if let Some(preview) = self.preview.as_ref().filter(|_| self.has_item_panels()) {
            let mut card = div()
                .id("mobile-item-card")
                .flex()
                .flex_col()
                .gap_3()
                .py_3();
            for app in &preview.extensions {
                let Some(panel) = &app.ui.item_panel else {
                    continue;
                };
                let mut section = div()
                    .id(SharedString::from(format!("item-panel-{}", app.id)))
                    .test_support()
                    .aria_label(panel.title.clone())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("Plugin · {}", app.id)),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(panel.title.clone()),
                    );
                for component in &panel.components {
                    section = section.child(match component {
                        Component::Text { text } => div().child(text.clone()),
                        Component::Field { label, source } => {
                            let value = match source {
                                Source::ItemTitle => &preview.item_name,
                                Source::BoardName => &preview.board_name,
                                Source::GroupName => &preview.group_name,
                            };
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(label.clone()),
                                )
                                .child(value.clone())
                        }
                    });
                }
                card = card.child(section);
            }
            return card.into_any_element();
        }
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
            .into_any_element()
    }

    fn tab_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.tab {
            ItemTab::Columns => self.columns_body(cx),
            ItemTab::Updates => self.updates.clone().into_any_element(),
            ItemTab::Files => self.files_body(cx).into_any_element(),
            ItemTab::ItemCard => self.item_card_body(cx),
            ItemTab::Activity => self.activity.clone().into_any_element(),
            ItemTab::Scheduled => self.scheduled.clone().into_any_element(),
        }
    }

    fn item_pane(
        &mut self,
        rich_mobile: bool,
        compact: bool,
        title_size: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let updates_label = self.updates.read(cx).count().map_or_else(
            || "Updates".to_owned(),
            |count| format!("Updates / {count}"),
        );
        let active_tab = if rich_mobile { self.rich_tab } else { self.tab };
        let updates_selected = active_tab == ItemTab::Updates;
        let columns_direct = !rich_mobile && self.tab == ItemTab::Columns;
        let files_selected = active_tab == ItemTab::Files;
        let files_direct = files_selected && self.files_list_direct(cx);
        let list_direct = columns_direct || files_direct;
        let body = if self.preview.is_none() {
            self.state_layer(cx).into_any_element()
        } else if rich_mobile {
            match self.rich_tab {
                ItemTab::ItemCard => self.item_card_body(cx),
                ItemTab::Files => self.files_body(cx).into_any_element(),
                ItemTab::Activity => self.activity.clone().into_any_element(),
                ItemTab::Scheduled => self.scheduled.clone().into_any_element(),
                _ => self.updates.clone().into_any_element(),
            }
        } else {
            self.tab_body(cx)
        };
        let body =
            if updates_selected
                && self
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.can_edit)
            {
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(
                        div().flex().justify_start().mb(px(4.)).child(
                            Button::new("item-update-email")
                                .ghost()
                                .min_h(px(28.))
                                .h(px(28.))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .icon(gpui_kit::assets::IconName::Mail)
                                .label("Update via email")
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.update_via_email(window, cx)
                                })),
                        ),
                    )
                    .child(div().flex_1().min_h_0().child(body))
                    .into_any_element()
            } else {
                body
            };
        let pane_title = self.pane_title(title_size, cx);
        let pane_actions = self.pane_actions(cx);
        let selected_color = cx.theme().primary;
        let tab = |id, label, kind| {
            let selected = active_tab == kind;
            let button = Button::new(id)
                .ghost()
                .label(label)
                .h(px(42.))
                .px(px(14.))
                .when(kind == ItemTab::Updates, |button| {
                    button.icon(gpui_kit::assets::IconName::House)
                })
                .rounded_none()
                .when(selected, |button| {
                    button
                        .text_color(selected_color)
                        .border_b_2()
                        .border_color(selected_color)
                })
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.scroll.set_offset(Default::default());
                    view.columns_scroll.set_offset(Default::default());
                    view.files_scroll.set_offset(Default::default());
                    view.choose_panel_tab(kind, window, cx);
                }));
            div()
                .relative()
                .flex_shrink_0()
                .child(button)
                .when(kind != ItemTab::Updates, |tab| {
                    tab.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(13.5))
                            .w(px(1.))
                            .h(px(15.))
                            .bg(cx.theme().border),
                    )
                })
        };
        div()
            .id("desktop-my-work-item")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .font_family("Figtree")
            .text_color(cx.theme().foreground)
            .border_l_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .pt(px(20.))
                    .px(px(20.))
                    .pb(px(8.))
                    .when(compact, |header| {
                        header
                            .flex_wrap()
                            .gap_y(px(8.))
                            .pt(px(24.))
                            .px(px(18.))
                            .pb(px(12.))
                            .min_h(px(98.))
                    })
                    .child(
                        Button::new(if rich_mobile {
                            "mobile-rich-close"
                        } else {
                            "desktop-my-work-item-close"
                        })
                        .ghost()
                        .child(div().text_size(px(24.)).line_height(px(24.)).child("×"))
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
                    .child(pane_title)
                    .child(
                        div()
                            .flex()
                            .when(compact, |actions| actions.w_full().justify_end())
                            .child(pane_actions),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_0()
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
                    .child(tab(
                        "desktop-item-activity",
                        "Activity log".to_owned(),
                        ItemTab::Activity,
                    ))
                    .child(tab(
                        if rich_mobile {
                            "mobile-rich-scheduled"
                        } else {
                            "desktop-item-scheduled"
                        },
                        "Scheduled".to_owned(),
                        ItemTab::Scheduled,
                    ))
                    .when(
                        self.has_item_panels() || active_tab == ItemTab::ItemCard,
                        |tabs| {
                            tabs.child(tab(
                                "item-plugin-panels",
                                "Item Card".to_owned(),
                                ItemTab::ItemCard,
                            ))
                        },
                    ),
            )
            .children(
                (self.preview.is_some() && !self.message.is_empty()).then(|| self.feedback(cx)),
            )
            .child(
                div()
                    .id("desktop-item-scroll")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .when(updates_selected, |body| body.flex().flex_col())
                    .when(list_direct, |body| body.flex().flex_col())
                    .pt(px(6.))
                    .px(px(16.))
                    .pb(px(60.))
                    .when(!list_direct, |body| body.track_scroll(&self.scroll))
                    .when(!updates_selected && !list_direct, |body| {
                        body.overflow_y_scroll()
                    })
                    .child(body),
            )
    }

    fn mobile_rich_item(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.current_title();
        let pane = self.item_pane(true, true, px(24.), cx).into_any_element();
        div()
            .id("mobile-rich-item")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .pt(self.safe_top)
            .pb(self.safe_bottom.max(self.keyboard_occlusion))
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
                            .child(rich_back_icon())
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
                        Button::new("mobile-rich-search")
                            .ghost()
                            .child(rich_search_icon())
                            .accessibility_label("Search")
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(ItemScreenEvent::OpenSearch)),
                            ),
                    )
                    .child(
                        Button::new("mobile-rich-options")
                            .ghost()
                            .icon(gpui_kit::assets::IconName::Ellipsis)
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
        if self.dont_miss_root.is_some() {
            let mut content = div().flex().flex_col().flex_1().min_h_0().min_w_0();
            if self.failed {
                content = content.child(self.message.clone()).child(
                    Button::new("dont-miss-retry-item")
                        .label("Retry")
                        .on_click(cx.listener(|view, _, window, cx| view.reload(window, cx))),
                );
            } else if self.preview.is_none() {
                content = content.child("Loading conversation…");
            } else {
                content = content.child(self.updates.clone());
            }
            return content.into_any_element();
        }
        if self.desktop {
            let resizable = window.viewport_size().width > px(1000.);
            let title_size = if window.viewport_size().width <= px(600.) {
                px(24.)
            } else {
                px((f32::from(window.viewport_size().width) * 0.0156).clamp(18., 24.))
            };
            let pane = self
                .item_pane(
                    false,
                    window.viewport_size().width <= px(600.),
                    title_size,
                    cx,
                )
                .into_any_element();
            let handle = resizable.then(|| self.pane_resize_handle(window, cx));
            let owner = cx.entity();
            return div()
                .relative()
                .size_full()
                .child(pane)
                .children(handle)
                .when(resizable, |pane| {
                    pane.child(
                        gpui_kit::canvas(
                            |_, _, _| (),
                            move |_, _, window, _| {
                                let motion_owner = owner.clone();
                                window.on_mouse_event(
                                    move |event: &gpui_kit::MouseMoveEvent, phase, window, cx| {
                                        if !phase.bubble() {
                                            return;
                                        }
                                        motion_owner.update(cx, |view, cx| {
                                            if let Some((start, width)) = view.pane_resize_drag {
                                                if event.dragging() {
                                                    view.resize_pane(
                                                        width + start - event.position.x,
                                                        cx,
                                                    );
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                } else {
                                                    view.pane_resize_drag = None;
                                                    cx.notify();
                                                }
                                            }
                                        });
                                    },
                                );
                                window.on_mouse_event(
                                    move |event: &gpui_kit::MouseUpEvent, phase, _, cx| {
                                        if phase.bubble()
                                            && event.button == gpui_kit::MouseButton::Left
                                        {
                                            owner.update(cx, |view, cx| {
                                                if view.pane_resize_drag.take().is_some() {
                                                    cx.notify();
                                                }
                                            });
                                        }
                                    },
                                );
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                })
                .into_any_element();
        }
        let native_previews = self
            .file_previews
            .values()
            .filter(|cell| cell.read(cx).native_preview_open())
            .cloned()
            .collect::<Vec<_>>();
        if self.updates.read(cx).rich_composing() {
            return div()
                .size_full()
                .child(self.mobile_rich_item(cx))
                .children(native_previews)
                .into_any_element();
        }
        if self.updates.read(cx).composing() {
            return div()
                .id("mobile-item-composer")
                .flex()
                .flex_col()
                .size_full()
                .min_h_0()
                .pt(self.safe_top)
                .pb(self.safe_bottom.max(self.keyboard_occlusion))
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .child(self.updates.clone())
                .children(native_previews)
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
                            screen.columns_scroll.set_offset(Default::default());
                            screen.files_scroll.set_offset(Default::default());
                            screen.choose_panel_tab(tab, window, cx);
                        }
                    })),
            );
        }

        let columns_direct = self.tab == ItemTab::Columns
            && self.preview.is_some()
            && !state_loading
            && !state_error;
        let files_direct = self.tab == ItemTab::Files
            && self.preview.is_some()
            && !state_loading
            && !state_error
            && self.files_list_direct(cx);
        let native_direct = self.tab == ItemTab::Files && self.native_files_direct(cx);
        let list_direct = columns_direct || files_direct || native_direct;
        let body = if state_loading || state_error {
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
                            .child(gpui_kit::component::Icon::new(
                                gpui_kit::assets::IconName::Ellipsis,
                            ))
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
                    .when(list_direct, |body| body.flex().flex_col())
                    .when(!list_direct && self.tab != ItemTab::Updates, |body| {
                        body.overflow_y_scroll()
                    })
                    .when(!list_direct, |body| body.track_scroll(&self.scroll))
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
            .children(native_previews)
            .into_any_element()
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use crate::automation::{AutomationFuture, AutomationTransport};
    use crate::session::{BoardFuture, ColumnSaveFuture, Session};
    use boardcraft_client::{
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

    type FixtureResult = Result<ConnectionPreview, boardcraft_client::EditError>;

    fn unavailable<T: 'static>() -> BoardFuture<T> {
        Box::pin(async { Err(boardcraft_client::EditError::Transport) })
    }

    #[derive(Clone)]
    struct Fixture {
        responses: Rc<RefCell<VecDeque<FixtureResult>>>,
        calls: Rc<Cell<usize>>,
        email_calls: Rc<Cell<usize>>,
        files: Rc<RefCell<Vec<FileEntry>>>,
        file_offsets: Rc<RefCell<Vec<u32>>>,
        file_page_results: Rc<RefCell<VecDeque<Result<FilePage, boardcraft_client::EditError>>>>,
        file_reads: Rc<RefCell<Vec<Uuid>>>,
        file_contents: Rc<RefCell<HashMap<Uuid, Vec<u8>>>>,
        file_read_gate: Rc<RefCell<Option<futures::channel::oneshot::Receiver<()>>>>,
        removed_files: Rc<RefCell<Vec<(Uuid, i64)>>>,
        fail_remove: Rc<Cell<bool>>,
        uploaded_files: Rc<RefCell<Vec<UploadItemFile>>>,
        upload_results: Rc<RefCell<VecDeque<Result<(), boardcraft_client::EditError>>>>,
        conversation: Rc<RefCell<boardcraft_client::ConversationPage>>,
        linked_results: Rc<
            RefCell<
                VecDeque<Result<boardcraft_client::LinkedUpdate, boardcraft_client::EditError>>,
            >,
        >,
        linked_reads: Rc<RefCell<Vec<Uuid>>>,
        linked_gate: Rc<RefCell<Option<futures::channel::oneshot::Receiver<()>>>>,
        fail_post: Rc<Cell<bool>>,
        posted: Rc<RefCell<Vec<boardcraft_client::SavePost>>>,
        drafts: Rc<RefCell<HashMap<String, String>>>,
        draft_gate: Rc<RefCell<Option<futures::channel::oneshot::Receiver<()>>>>,
        picked_files: Rc<RefCell<Option<Vec<crate::session::SelectedFile>>>>,
        name: Rc<RefCell<SavedItem>>,
        names_saved: Rc<RefCell<Vec<NameEdit>>>,
        activity_calls: Rc<RefCell<Vec<(u32, String)>>>,
        activity_pages: Rc<
            RefCell<
                VecDeque<
                    Result<boardcraft_client::CapturedActivityPage, boardcraft_client::EditError>,
                >,
            >,
        >,
    }

    impl Fixture {
        fn new(responses: impl IntoIterator<Item = FixtureResult>) -> Self {
            Self {
                responses: Rc::new(RefCell::new(responses.into_iter().collect())),
                calls: Rc::new(Cell::new(0)),
                email_calls: Rc::new(Cell::new(0)),
                files: Rc::new(RefCell::new(Vec::new())),
                file_offsets: Rc::new(RefCell::new(Vec::new())),
                file_page_results: Rc::new(RefCell::new(VecDeque::new())),
                file_reads: Rc::new(RefCell::new(Vec::new())),
                file_contents: Rc::new(RefCell::new(HashMap::new())),
                file_read_gate: Rc::new(RefCell::new(None)),
                removed_files: Rc::new(RefCell::new(Vec::new())),
                fail_remove: Rc::new(Cell::new(false)),
                uploaded_files: Rc::new(RefCell::new(Vec::new())),
                upload_results: Rc::new(RefCell::new(VecDeque::new())),
                conversation: Rc::new(RefCell::new(boardcraft_client::ConversationPage {
                    board_id: Uuid::from_u128(BOARD),
                    item_id: Uuid::from_u128(ITEM),
                    item_revision: 1,
                    total_count: 0,
                    offset: 0,
                    has_more: false,
                    can_write: true,
                    mention_targets: Vec::new(),
                    posts: Vec::new(),
                })),
                fail_post: Rc::new(Cell::new(false)),
                linked_results: Rc::new(RefCell::new(VecDeque::new())),
                linked_reads: Rc::new(RefCell::new(Vec::new())),
                linked_gate: Rc::new(RefCell::new(None)),
                posted: Rc::new(RefCell::new(Vec::new())),
                drafts: Rc::new(RefCell::new(HashMap::new())),
                draft_gate: Rc::new(RefCell::new(None)),
                picked_files: Rc::new(RefCell::new(None)),
                name: Rc::new(RefCell::new(SavedItem {
                    id: Uuid::from_u128(ITEM),
                    title: "Ink".into(),
                    revision: 1,
                    parent_item_id: None,
                    group_id: Some("work".into()),
                    update_count: 0,
                })),
                names_saved: Rc::new(RefCell::new(Vec::new())),
                activity_calls: Rc::new(RefCell::new(Vec::new())),
                activity_pages: Rc::new(RefCell::new(VecDeque::new())),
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
        fn captured_item_activity(
            &self,
            board: Uuid,
            item: Uuid,
            offset: u32,
            search: String,
        ) -> BoardFuture<boardcraft_client::CapturedActivityPage> {
            self.activity_calls
                .borrow_mut()
                .push((offset, search.clone()));
            if let Some(result) = self.activity_pages.borrow_mut().pop_front() {
                return Box::pin(async move { result });
            }
            Box::pin(async move {
                Ok(boardcraft_client::CapturedActivityPage::new(
                    board,
                    item,
                    offset,
                    search.trim().into(),
                    Vec::new(),
                    0,
                    false,
                )
                .with_capture(
                    None,
                    "No imported activity history is available for this item.".into(),
                ))
            })
        }
        fn item_update_email(&self, _: Uuid, _: Uuid) -> BoardFuture<String> {
            self.email_calls.set(self.email_calls.get() + 1);
            Box::pin(async { Err(boardcraft_client::EditError::IncomingItemEmailNotConfigured) })
        }
        fn read_conversation(
            &self,
            _: Uuid,
            _: Uuid,
            _: u32,
        ) -> BoardFuture<boardcraft_client::ConversationPage> {
            let page = self.conversation.borrow().clone();
            Box::pin(async move { Ok(page) })
        }
        fn read_linked_update(
            &self,
            _: Uuid,
            _: Uuid,
            post: Uuid,
        ) -> BoardFuture<boardcraft_client::LinkedUpdate> {
            self.linked_reads.borrow_mut().push(post);
            let result = self
                .linked_results
                .borrow_mut()
                .pop_front()
                .unwrap_or(Err(boardcraft_client::EditError::Missing));
            let gate = self.linked_gate.borrow_mut().take();
            Box::pin(async move {
                if let Some(gate) = gate {
                    let _ = gate.await;
                }
                result
            })
        }
        fn save_post(
            &self,
            _: Uuid,
            _: Uuid,
            input: boardcraft_client::SavePost,
        ) -> BoardFuture<boardcraft_client::ConversationPage> {
            self.posted.borrow_mut().push(input.clone());
            if self.fail_post.get() {
                return unavailable();
            }
            let mut page = self.conversation.borrow_mut();
            if page.posts.iter().any(|post| post.id == input.id)
                && input.item_revision != page.item_revision
            {
                return Box::pin(async { Err(boardcraft_client::EditError::Conflict) });
            }
            if let Some(post) = page.posts.iter_mut().find(|post| post.id == input.id) {
                post.body = input.body;
                post.body_format = input.body_format;
                post.mention_ids.clear();
                post.html = None;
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
                page.posts.push(boardcraft_client::ConversationPost {
                    id: input.id,
                    parent_id: input.parent_id,
                    author_id: Uuid::from_u128(900),
                    author_name: "Review Team".into(),
                    body: input.body,
                    body_format: input.body_format,
                    mention_ids: Vec::new(),
                    html: None,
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
                    historical: false,
                    reactions: Vec::new(),
                    reply_count: 0,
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
                .unwrap_or(Err(boardcraft_client::EditError::Transport));
            Box::pin(async move { next })
        }
        fn table(&self, _: Uuid) -> BoardFuture<MainTableRead> {
            unavailable()
        }
        fn command(&self, _: Uuid, _: boardcraft_client::TableCommand) -> BoardFuture<()> {
            unavailable()
        }
        fn recovery(&self, _: Uuid, _: RecoveryRequest) -> BoardFuture<ArchiveRead> {
            unavailable()
        }
        fn name_for_retry(&self, _: Uuid, _: Uuid) -> BoardFuture<SavedItem> {
            let name = self.name.borrow().clone();
            Box::pin(async move { Ok(name) })
        }
        fn rename(&self, _: Uuid, _: Uuid, edit: NameEdit) -> BoardFuture<SavedItem> {
            self.names_saved.borrow_mut().push(edit.clone());
            let name = self.name.clone();
            let responses = self.responses.clone();
            Box::pin(async move {
                let mut name = name.borrow_mut();
                if name.revision != edit.revision {
                    return Err(boardcraft_client::EditError::Conflict);
                }
                name.title = edit.title;
                name.revision += 1;
                if let Some(Ok(preview)) = responses.borrow_mut().front_mut() {
                    preview.item_name = name.title.clone();
                }
                Ok(name.clone())
            })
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
            Box::pin(async { Err(boardcraft_client::EditError::Transport.into()) })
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
        ) -> BoardFuture<boardcraft_client::TypedCell> {
            unavailable()
        }
        fn read_files(&self, _: Uuid, _: Uuid, _: Uuid, _: u32) -> BoardFuture<FilePage> {
            unavailable()
        }
        fn read_item_files(&self, board: Uuid, item: Uuid, offset: u32) -> BoardFuture<FilePage> {
            self.file_offsets.borrow_mut().push(offset);
            if let Some(result) = self.file_page_results.borrow_mut().pop_front() {
                return Box::pin(async move { result });
            }
            let files = self.files.borrow().clone();
            let revision = self.name.borrow().revision;
            Box::pin(async move {
                Ok(FilePage::new_item(
                    board,
                    item,
                    revision,
                    files.len() as u64,
                    files
                        .iter()
                        .skip(offset as usize)
                        .take(50)
                        .cloned()
                        .collect(),
                    files.len() > offset as usize + 50,
                    offset,
                ))
            })
        }
        fn read_item_file(&self, _: Uuid, _: Uuid, file: Uuid) -> BoardFuture<Vec<u8>> {
            self.file_reads.borrow_mut().push(file);
            let content = self
                .file_contents
                .borrow()
                .get(&file)
                .cloned()
                .unwrap_or_else(|| b"form attachment".to_vec());
            let gate = self.file_read_gate.borrow_mut().take();
            Box::pin(async move {
                if let Some(gate) = gate {
                    let _ = gate.await;
                }
                Ok(content)
            })
        }
        fn remove_item_file(&self, _: Uuid, _: Uuid, file: Uuid, revision: i64) -> BoardFuture<()> {
            self.removed_files.borrow_mut().push((file, revision));
            let failed = self.fail_remove.get();
            let files = self.files.clone();
            Box::pin(async move {
                if failed {
                    return Err(boardcraft_client::EditError::Conflict);
                }
                files.borrow_mut().retain(|entry| entry.id != file);
                Ok(())
            })
        }
        fn upload_item_file(
            &self,
            _: Uuid,
            _: Uuid,
            input: UploadItemFile,
        ) -> BoardFuture<FileEntry> {
            self.uploaded_files.borrow_mut().push(input.clone());
            let result = self
                .upload_results
                .borrow_mut()
                .pop_front()
                .unwrap_or(Ok(()));
            let files = self.files.clone();
            let name = self.name.clone();
            Box::pin(async move {
                result?;
                let file = FileEntry::new(
                    input.id,
                    input.name,
                    input.content.len() as u64,
                    "application/octet-stream".into(),
                    Uuid::from_u128(900),
                    "2026-12-13T00:00:00Z".into(),
                    None,
                    true,
                );
                files.borrow_mut().push(file.clone());
                name.borrow_mut().revision += 1;
                Ok(file)
            })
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
        ) -> BoardFuture<boardcraft_client::ConnectionBoardPage> {
            unavailable()
        }
        fn connection_items(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: String,
            _: u32,
        ) -> BoardFuture<boardcraft_client::ConnectionItemPage> {
            unavailable()
        }
        fn connection_cell(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
        ) -> BoardFuture<boardcraft_client::ConnectionCell> {
            unavailable()
        }
        fn save_connections(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: SaveBoardConnections,
        ) -> BoardFuture<boardcraft_client::ConnectionCell> {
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
                boardcraft_client::UserDateFormat::DayFirst,
                boardcraft_client::UserTimeFormat::TwentyFourHour,
            ),
            board_revision: 1,
            can_manage: false,
            columns: vec![
                column(STATUS, "Status", boardcraft_client::ColumnKind::Status, 0),
                column(NOTES, "Notes", boardcraft_client::ColumnKind::Text, 1),
                column(LINKS, "Link", boardcraft_client::ColumnKind::Link, 2),
                column(FILES, "Files", boardcraft_client::ColumnKind::Files, 3),
            ],
            hidden_columns: Vec::new(),
            cells: vec![
                boardcraft_client::TypedCell {
                    column_id: Uuid::from_u128(STATUS),
                    item_id: item,
                    revision: 1,
                    value: CellValue::Status(Some("done".into())),
                },
                boardcraft_client::TypedCell {
                    column_id: Uuid::from_u128(NOTES),
                    item_id: item,
                    revision: 1,
                    value: CellValue::Text(Some("Foundation".into())),
                },
                boardcraft_client::TypedCell {
                    column_id: Uuid::from_u128(LINKS),
                    item_id: item,
                    revision: 1,
                    value: CellValue::Link(Some(LinkValue::new(
                        "https://example.invalid".into(),
                        Some("Spec".into()),
                    ))),
                },
                boardcraft_client::TypedCell {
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
                        screen.set_workspace(Some("Boardcraft".into()), cx);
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
    fn files_empty_presentation_keeps_native_copy_and_shared_pane_controls(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let (window, screen) = visit(cx, fixture);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("mobile-item-files-title").label(),
                Some(FILES_EMPTY_TITLE)
            );
            assert_eq!(
                window.find("mobile-item-files-body").label(),
                Some(FILES_EMPTY_BODY)
            );
            assert!(window.try_find("item-files-upload").is_none());
            assert!(window.try_find("mobile-item-files-add").is_none());
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.click("desktop-item-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("mobile-item-files-title").label(),
                Some("No files yet")
            );
            assert_eq!(
                window.find("mobile-item-files-body").label(),
                Some("Upload files from your computer · up to 500 MiB")
            );
            assert_ne!(window.find("item-files-upload").disabled(), Some(true));
            assert_ne!(window.find("mobile-item-files-add").disabled(), Some(true));
            screen.update(cx, |screen, cx| {
                screen.uploading = true;
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(window.find("item-files-upload").disabled(), Some(true));
            assert_eq!(window.find("mobile-item-files-add").disabled(), Some(true));
            screen.update(cx, |screen, cx| {
                screen.uploading = false;
                screen.preview.as_mut().unwrap().can_edit = false;
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(window.find("item-files-upload").disabled(), Some(true));
            assert_eq!(window.find("mobile-item-files-add").disabled(), Some(true));
            screen.update(cx, |screen, cx| {
                let preview = screen.preview.as_mut().unwrap();
                preview.can_edit = true;
                preview
                    .columns
                    .columns
                    .retain(|column| column.kind != ColumnKind::Files);
                cx.notify();
            });
            window.render_frame(cx);
            assert_ne!(window.find("item-files-upload").disabled(), Some(true));
            assert_ne!(window.find("mobile-item-files-add").disabled(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_empty_upload_entries_share_picker_failure_and_cancel_recovery(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        let picks = Rc::new(Cell::new(0));
        let picker_calls = picks.clone();
        let session = Session::new(Rc::new(fixture.clone())).with_file_picker(move |_, _| {
            let count = picker_calls.get() + 1;
            picker_calls.set(count);
            Box::pin(async move {
                if count == 1 {
                    Err("The file picker could not open. Try again.".into())
                } else {
                    Ok(None)
                }
            })
        });
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| {
                screen.session = session;
                screen.use_desktop_drawer(cx);
            });
            window.click("desktop-item-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("item-files-upload", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(picks.get(), 1);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("mobile-item-files-error").label(),
                Some("The file picker could not open. Try again.")
            );
            assert!(window.find("mobile-item-files-empty").visible());
            window.click("mobile-item-files-add", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(picks.get(), 2);
        assert!(fixture.files.borrow().is_empty());
        assert!(fixture.posted.borrow().is_empty());
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("mobile-item-files-error").is_none());
            assert!(!screen.read(cx).uploading);
            assert_eq!(
                window.find("mobile-item-files-title").label(),
                Some("No files yet")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_gallery_upload_without_column_retains_bytes_and_id_for_explicit_retry(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let mut read = snapshot();
        read.columns
            .columns
            .retain(|column| column.kind != ColumnKind::Files);
        let fixture = Fixture::new([Ok(read)]);
        fixture
            .upload_results
            .borrow_mut()
            .extend([Err(boardcraft_client::EditError::Transport), Ok(())]);
        let reads = Rc::new(Cell::new(0));
        let observed = reads.clone();
        *fixture.picked_files.borrow_mut() = Some(vec![crate::session::SelectedFile::new(
            "gallery.txt".into(),
            3,
            move || {
                observed.set(observed.get() + 1);
                Box::pin(async { Ok(vec![1, 2, 3]) })
            },
        )]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.click("desktop-item-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("item-files-upload", cx)
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(reads.get(), 1);
        assert_eq!(fixture.uploaded_files.borrow().len(), 1);
        assert!(fixture.files.borrow().is_empty());
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("item-files-pending").label(),
                Some("gallery.txt")
            );
            assert!(!screen.read(cx).uploading);
            window.click("item-files-retry-upload", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(reads.get(), 1, "retry uses the original bytes");
        let calls = fixture.uploaded_files.borrow();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, calls[1].id);
        assert_eq!(calls[0].content, calls[1].content);
        assert_eq!(fixture.files.borrow().len(), 1);
        assert!(
            fixture.posted.borrow().is_empty(),
            "gallery upload does not create an update"
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(screen.read(cx).pending_files.is_empty());
            assert!(window.try_find("item-files-pending").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_gallery_partial_upload_retries_only_remaining_file_and_cancel_keeps_accepted_file(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        fixture.upload_results.borrow_mut().extend([
            Ok(()),
            Err(boardcraft_client::EditError::Conflict),
            Err(boardcraft_client::EditError::Transport),
        ]);
        *fixture.picked_files.borrow_mut() = Some(
            ["first.txt", "second.txt"]
                .into_iter()
                .map(|name| {
                    crate::session::SelectedFile::new(name.into(), 3, || {
                        Box::pin(async { Ok(vec![1, 2, 3]) })
                    })
                })
                .collect(),
        );
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.click("desktop-item-files", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-files-add", cx)
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.files.borrow().len(), 1);
        assert_eq!(fixture.uploaded_files.borrow()[0].item_revision, 1);
        assert_eq!(fixture.uploaded_files.borrow()[1].item_revision, 2);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("item-files-pending").label(),
                Some("second.txt")
            );
            window.click("item-files-retry-upload", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let calls = fixture.uploaded_files.borrow();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[1].id, calls[2].id);
        assert_ne!(calls[0].id, calls[2].id);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("item-files-cancel-upload", cx);
            window.render_frame(cx);
            assert!(screen.read(cx).pending_files.is_empty());
            assert!(screen.read(cx).file_error.is_none());
            assert!(window.try_find("item-files-pending").is_none());
        })
        .unwrap();
        assert_eq!(fixture.files.borrow().len(), 1);
    }

    #[gpui_kit::test]
    fn item_gallery_reopens_metadata_without_reading_bytes_and_reselects_same_operation(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([
            Ok(snapshot()),
            Ok(snapshot()),
            Ok(snapshot()),
            Ok(snapshot()),
        ]);
        fixture
            .upload_results
            .borrow_mut()
            .push_back(Err(boardcraft_client::EditError::Transport));
        *fixture.picked_files.borrow_mut() = Some(vec![crate::session::SelectedFile::new(
            "resume.txt".into(),
            3,
            || Box::pin(async { Ok(vec![6, 7, 8]) }),
        )]);
        let (first, first_screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(first, |_, window, cx| {
            first_screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.click("desktop-item-files", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(first, |_, window, cx| {
            window.click("mobile-item-files-add", cx)
        })
        .unwrap();
        cx.run_until_parked();
        let original = fixture.uploaded_files.borrow()[0].id;
        let stored = fixture
            .drafts
            .borrow()
            .values()
            .find(|value| value.contains("resume.txt"))
            .cloned()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stored).unwrap(),
            serde_json::json!([
                {"id": original, "name": "resume.txt"}
            ])
        );
        let reads = Rc::new(Cell::new(0));
        let observed = reads.clone();
        *fixture.picked_files.borrow_mut() = Some(vec![crate::session::SelectedFile::new(
            "resume.txt".into(),
            3,
            move || {
                observed.set(observed.get() + 1);
                Box::pin(async { Ok(vec![6, 7, 8]) })
            },
        )]);
        let (second, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(second, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.click("desktop-item-files", cx)
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            fixture.uploaded_files.borrow().len(),
            1,
            "restoring metadata never submits"
        );
        assert_eq!(reads.get(), 0, "restoring metadata never reads a file");
        cx.update_window(second, |_, window, cx| {
            window.render_frame(cx);
            assert!(screen.read(cx).pending_files[0].selected.is_none());
            window.click("item-files-retry-upload", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(reads.get(), 1);
        assert_eq!(fixture.uploaded_files.borrow()[1].id, original);
        assert!(
            !fixture
                .drafts
                .borrow()
                .values()
                .any(|value| value.contains("resume.txt"))
        );
    }

    #[gpui_kit::test]
    fn item_gallery_restored_selection_is_account_scoped_and_new_filename_gets_new_id(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot()), Ok(snapshot())]);
        let old = Uuid::from_u128(777);
        let key = format!(
            "item-files:{}:{}:{}",
            Uuid::from_u128(900),
            Uuid::from_u128(BOARD),
            Uuid::from_u128(ITEM)
        );
        fixture.drafts.borrow_mut().insert(
            key,
            serde_json::json!([{"id":old,"name":"original.txt"}]).to_string(),
        );
        let foreign_key = format!(
            "item-files:{}:{}:{}",
            Uuid::from_u128(901),
            Uuid::from_u128(BOARD),
            Uuid::from_u128(ITEM)
        );
        fixture
            .drafts
            .borrow_mut()
            .insert(foreign_key.clone(), "foreign draft".into());
        *fixture.picked_files.borrow_mut() = Some(vec![crate::session::SelectedFile::new(
            "replacement.txt".into(),
            3,
            || Box::pin(async { Ok(vec![1, 2, 3]) }),
        )]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.click("desktop-item-files", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("item-files-pending").label(),
                Some("original.txt")
            );
            window.click("item-files-retry-upload", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_ne!(fixture.uploaded_files.borrow()[0].id, old);
        assert_eq!(fixture.uploaded_files.borrow()[0].name, "replacement.txt");
        assert_eq!(
            fixture
                .drafts
                .borrow()
                .get(&foreign_key)
                .map(String::as_str),
            Some("foreign draft")
        );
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
                    .find(format!("mobile-item-file-entry-{file}"))
                    .label(),
                Some("response.txt")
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
                window.find("native-file-preview").bounds(),
                gpui_kit::base::test_support::texts(window)
                    .iter()
                    .filter(|text| text.path().starts_with(preview.path()))
                    .collect::<Vec<_>>()
            );
            assert!(window.find("native-file-preview-close").visible());
            assert_eq!(
                window.find("native-file-preview-name").label(),
                Some("response.txt")
            );
            assert_eq!(
                window.find("native-file-preview-fallback").label(),
                Some("Raw text · original file unchanged")
            );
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
    fn rich_files_gallery_matches_rows_and_shared_delete_confirmation(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot()), Ok(snapshot())]);
        for (id, name, post, can_remove) in [
            (941, "notes.txt", None, true),
            (942, "source.txt", Some(Uuid::from_u128(950)), true),
            (943, "readonly.txt", None, false),
        ] {
            fixture.files.borrow_mut().push(FileEntry::new(
                Uuid::from_u128(id),
                name.into(),
                65,
                "text/plain".into(),
                Uuid::from_u128(900),
                "2026-12-13T00:00:00Z".into(),
                post,
                can_remove,
            ));
        }
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.click("desktop-item-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let id = Uuid::from_u128(941);
            let row = window.find(format!("mobile-item-file-entry-{id}")).bounds();
            let icon = window.find(format!("item-file-icon-{id}")).bounds();
            let upload = window.find("item-files-upload").bounds();
            assert_eq!(row.size.height, px(68.));
            assert_eq!(icon.size, size(px(28.), px(28.)));
            assert_eq!(icon.left() - row.left(), px(15.));
            assert_eq!(upload.left(), row.left());
            assert!(upload.bottom() < row.top());
            assert!(
                window
                    .try_find(format!("mobile-item-file-{}", Uuid::from_u128(ITEM)))
                    .is_none()
            );
            assert!(
                window
                    .find(format!("item-file-go-update-{}", Uuid::from_u128(942)))
                    .visible()
            );
            assert!(
                window
                    .try_find(format!("item-file-delete-{}", Uuid::from_u128(942)))
                    .is_none()
            );
            assert!(
                window
                    .try_find(format!("item-file-delete-{}", Uuid::from_u128(943)))
                    .is_none()
            );
            window.click(format!("item-file-delete-{id}"), cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("item-file-delete-confirmation").label(),
                Some("Delete this file?")
            );
            window.click("cancel", cx);
        })
        .unwrap();
        assert!(fixture.removed_files.borrow().is_empty());
        cx.update_window(window, |_, window, cx| {
            window.click(format!("item-file-delete-{}", Uuid::from_u128(941)), cx);
            window.click("ok", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            fixture.removed_files.borrow().as_slice(),
            &[(Uuid::from_u128(941), 1)]
        );
        assert_eq!(fixture.files.borrow().len(), 2);
    }

    #[gpui_kit::test]
    fn rich_files_gallery_appends_pages_and_retries_failed_offset_without_losing_rows(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        for id in 1..=52 {
            fixture.files.borrow_mut().push(FileEntry::new(
                Uuid::from_u128(id),
                format!("file-{id}.txt"),
                1,
                "text/plain".into(),
                Uuid::from_u128(900),
                "2026-12-13T00:00:00Z".into(),
                None,
                false,
            ));
        }
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.click("desktop-item-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        fixture
            .file_page_results
            .borrow_mut()
            .push_back(Err(boardcraft_client::EditError::Transport));
        for _ in 0..12 {
            let found = cx
                .update_window(window, |_, window, cx| {
                    screen.update(cx, |screen, _| {
                        screen
                            .files_scroll
                            .scroll_to_item(51, gpui_kit::ScrollStrategy::Top);
                    });
                    window.render_frame(cx);
                    window.try_find("item-files-more").is_some()
                })
                .unwrap();
            if found {
                break;
            }
            cx.run_until_parked();
        }
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("item-files-more", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, _| {
                screen.files_scroll.set_offset(Default::default())
            });
            window.render_frame(cx);
            assert_eq!(
                screen.read(cx).files[0].page.as_ref().unwrap().files.len(),
                50
            );
            assert!(window.find("item-files-page-error").visible());
            window.click("mobile-item-files-retry", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.file_offsets.borrow().as_slice(), &[0, 50, 50]);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let page = screen.read(cx).files[0].page.as_ref().unwrap();
            assert_eq!(page.files.len(), 52);
            assert_eq!(
                page.files
                    .iter()
                    .map(|file| file.id)
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                52
            );
            assert!(window.try_find("item-files-more").is_none());
            assert!(window.try_find("item-files-page-error").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn gallery_go_to_update_retries_bounded_read_preserves_draft_and_returns_to_files(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let root = Uuid::from_u128(960);
        let target = Uuid::from_u128(961);
        let file = Uuid::from_u128(962);
        let post = |id, parent_id, body: &str| boardcraft_client::ConversationPost {
            id,
            parent_id,
            author_id: Uuid::from_u128(900),
            author_name: "Review Team".into(),
            body: body.into(),
            html: None,
            body_format: "markdown".into(),
            mention_ids: Vec::new(),
            files: Vec::new(),
            created_at: "2026-12-13T00:00:00Z".into(),
            edited: false,
            pinned: false,
            can_edit: true,
            historical: false,
            reactions: Vec::new(),
            reply_count: 0,
        };
        fixture.conversation.borrow_mut().total_count = 101;
        fixture.conversation.borrow_mut().has_more = true;
        let linked = boardcraft_client::LinkedUpdate {
            board_id: Uuid::from_u128(BOARD),
            item_id: Uuid::from_u128(ITEM),
            item_revision: 1,
            target_post_id: target,
            posts: vec![
                post(root, None, "Earlier root"),
                post(target, Some(root), "Requested reply"),
            ],
        };
        fixture
            .linked_results
            .borrow_mut()
            .extend([Err(boardcraft_client::EditError::Transport), Ok(linked)]);
        fixture.files.borrow_mut().push(FileEntry::new(
            file,
            "reply.txt".into(),
            65,
            "text/plain".into(),
            Uuid::from_u128(900),
            "2026-12-13T00:00:00Z".into(),
            Some(target),
            false,
        ));
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.click("desktop-item-updates", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("updates-write", cx);
            window.click("input-state", cx);
            window.input("Keep this draft while opening its source", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let drafts = fixture.drafts.borrow().clone();
        cx.update_window(window, |_, window, cx| {
            window.click("desktop-item-files", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(format!("item-file-go-update-{file}"), cx)
        })
        .unwrap();
        cx.run_until_parked();
        let (release, wait) = futures::channel::oneshot::channel();
        *fixture.linked_gate.borrow_mut() = Some(wait);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find("updates-linked-state")
                    .label()
                    .unwrap()
                    .starts_with("This update cannot be opened here.")
            );
            window.click("updates-linked-retry", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("updates-linked-state").label(),
                Some("Loading linked update…")
            );
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.linked_reads.borrow().as_slice(), &[target, target]);
        release.send(()).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("updates-linked-state").label(),
                Some("Linked update")
            );
            assert!(window.find(format!("update-{root}")).visible());
            assert_eq!(
                window.find(format!("update-{target}")).label(),
                Some("Linked reply")
            );
            assert_eq!(
                window.find(format!("update-{target}")).focused(),
                Some(true)
            );
            assert_eq!(
                window.find("input-state").value(),
                Some("Keep this draft while opening its source")
            );
            window.scroll(
                "updates-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(100000.))),
                cx,
            );
            assert_eq!(screen.read(cx).linked_return_tab, Some(ItemTab::Files));
            assert!(window.find("updates-linked-back").visible());
            window.click("updates-linked-back", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(screen.read(cx).tab, ItemTab::Files);
            assert!(
                window
                    .find(format!("mobile-item-file-entry-{file}"))
                    .visible()
            );
        })
        .unwrap();
        assert_eq!(*fixture.drafts.borrow(), drafts);
        assert!(fixture.posted.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn linked_update_stale_snapshot_requires_explicit_retry_before_showing_target(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        fixture.conversation.borrow_mut().item_revision = 2;
        let target = Uuid::from_u128(970);
        let post = boardcraft_client::ConversationPost {
            id: target,
            parent_id: None,
            author_id: Uuid::from_u128(900),
            author_name: "Review Team".into(),
            body: "Current linked update".into(),
            html: None,
            body_format: "markdown".into(),
            mention_ids: Vec::new(),
            files: Vec::new(),
            created_at: "2026-12-13T00:00:00Z".into(),
            edited: false,
            pinned: false,
            can_edit: true,
            historical: false,
            reactions: Vec::new(),
            reply_count: 0,
        };
        let linked = boardcraft_client::LinkedUpdate {
            board_id: Uuid::from_u128(BOARD),
            item_id: Uuid::from_u128(ITEM),
            item_revision: 1,
            target_post_id: target,
            posts: vec![post],
        };
        fixture.linked_results.borrow_mut().extend([
            Ok(linked.clone()),
            Ok(boardcraft_client::LinkedUpdate {
                item_revision: 2,
                ..linked
            }),
        ]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| {
                screen.use_desktop_drawer(cx);
                screen.open_target(
                    ItemPanelFocus {
                        post_id: Some(target),
                        tab: None,
                    },
                    window,
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.linked_reads.borrow().as_slice(), &[target]);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find("updates-linked-state")
                    .label()
                    .unwrap()
                    .starts_with("This update cannot be opened here.")
            );
            assert!(window.try_find("updates-linked-show").is_none());
            assert!(window.try_find(format!("update-{target}")).is_none());
            window.click("updates-linked-retry", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.linked_reads.borrow().as_slice(), &[target, target]);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("updates-linked-state").label(),
                Some("Linked update")
            );
            assert!(window.find(format!("update-{target}")).visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn linked_target_cancelled_by_tab_never_reopens_after_late_response(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let target = Uuid::from_u128(971);
        let (release, wait) = futures::channel::oneshot::channel();
        *fixture.linked_gate.borrow_mut() = Some(wait);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| {
                screen.use_desktop_drawer(cx);
                screen.open_target(
                    ItemPanelFocus {
                        post_id: Some(target),
                        tab: None,
                    },
                    window,
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("updates-linked-state").label(),
                Some("Loading linked update…")
            );
            window.click("desktop-item-files", cx);
        })
        .unwrap();
        let _ = release.send(());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(screen.read(cx).tab, ItemTab::Files);
            assert_eq!(
                screen.read(cx).panel_focus,
                ItemPanelFocus {
                    post_id: None,
                    tab: Some(ItemPanelTab::Files)
                }
            );
            assert!(window.try_find("updates-linked-state").is_none());
            window.click("desktop-item-updates", cx);
            window.render_frame(cx);
            assert!(window.try_find("updates-linked-state").is_none());
        })
        .unwrap();
        assert_eq!(fixture.linked_reads.borrow().as_slice(), &[target]);
    }

    #[gpui_kit::test]
    fn native_files_tiles_match_phone_geometry_wrap_and_keep_desktop_list(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        for (index, name, bytes) in [
            (1, "notes.txt", 1536),
            (2, "report.pdf", 2 * 1024 * 1024),
            (3, "archive.zip", 4),
        ] {
            fixture.files.borrow_mut().push(FileEntry::new(
                Uuid::from_u128(index),
                name.into(),
                bytes,
                "application/octet-stream".into(),
                Uuid::from_u128(900),
                "2026-12-13T00:00:00Z".into(),
                None,
                true,
            ));
        }
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-files", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let tiles = (1..=3)
                .map(|id| {
                    window
                        .find(SharedString::from(format!(
                            "mobile-item-file-entry-{}",
                            Uuid::from_u128(id)
                        )))
                        .bounds()
                })
                .collect::<Vec<_>>();
            assert!(
                tiles
                    .iter()
                    .all(|tile| tile.size == size(px(168.), px(168.)))
            );
            assert_eq!(tiles[0].top(), tiles[1].top());
            assert_eq!(tiles[1].left() - tiles[0].left(), px(176.));
            assert_eq!(tiles[2].top() - tiles[0].top(), px(184.));
            assert_eq!(
                window
                    .find(SharedString::from(format!(
                        "mobile-item-file-open-{}",
                        Uuid::from_u128(1)
                    )))
                    .bounds()
                    .size,
                size(px(166.), px(112.))
            );
            assert_eq!(
                window
                    .find(SharedString::from(format!(
                        "mobile-item-file-options-{}",
                        Uuid::from_u128(1)
                    )))
                    .bounds()
                    .size,
                size(px(44.), px(44.))
            );
            assert_eq!(
                window
                    .find(SharedString::from(format!(
                        "mobile-item-file-detail-{}",
                        Uuid::from_u128(1)
                    )))
                    .label(),
                Some("Document • 2KB")
            );
            assert!(
                window
                    .try_find(SharedString::from(format!(
                        "mobile-item-file-{}",
                        Uuid::from_u128(ITEM)
                    )))
                    .is_none()
            );
        })
        .unwrap();
        // Margins belong to every tile, including the last tile in a
        // row. At 348px two 176px outer tiles must wrap, despite 344px being
        // enough for two 168px tiles separated by a container gap.
        cx.simulate_window_resize(window, size(px(380.), px(820.)));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("mobile-item-file-tiles").bounds().size.width,
                px(348.)
            );
            let first = window
                .find(SharedString::from(format!(
                    "mobile-item-file-entry-{}",
                    Uuid::from_u128(1)
                )))
                .bounds();
            let second = window
                .find(SharedString::from(format!(
                    "mobile-item-file-entry-{}",
                    Uuid::from_u128(2)
                )))
                .bounds();
            assert_eq!(first.left(), second.left());
            assert_eq!(second.top() - first.top(), px(184.));
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.click("desktop-item-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let entry = window
                .find(SharedString::from(format!(
                    "mobile-item-file-entry-{}",
                    Uuid::from_u128(1)
                )))
                .bounds();
            assert!(entry.size.height < px(100.) && entry.size.width > px(168.));
            assert!(window.try_find("mobile-item-file-tiles").is_none());
            assert!(
                window
                    .try_find(SharedString::from(format!(
                        "mobile-item-file-options-{}",
                        Uuid::from_u128(1)
                    )))
                    .is_none()
            );
        })
        .unwrap();
        assert!(
            fixture.file_reads.borrow().is_empty(),
            "generic tiles never fetch file contents"
        );
    }

    #[gpui_kit::test]
    fn native_files_options_protect_source_updates_confirm_delete_and_show_failure(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot()), Ok(snapshot()), Ok(snapshot())]);
        let post = Uuid::from_u128(811);
        let gallery = Uuid::from_u128(812);
        fixture.files.borrow_mut().extend([
            FileEntry::new(
                post,
                "update.txt".into(),
                15,
                "application/octet-stream".into(),
                Uuid::from_u128(900),
                "2026-12-13T00:00:00Z".into(),
                Some(Uuid::from_u128(99)),
                true,
            ),
            FileEntry::new(
                gallery,
                "gallery.txt".into(),
                15,
                "application/octet-stream".into(),
                Uuid::from_u128(900),
                "2026-12-13T00:00:00Z".into(),
                None,
                true,
            ),
        ]);
        let (window, _) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-files", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(
                SharedString::from(format!("mobile-item-file-options-{post}")),
                cx,
            );
            window.render_frame(cx);
            assert!(
                window
                    .find(SharedString::from(format!(
                        "mobile-item-file-menu-open-{post}"
                    )))
                    .visible()
            );
            assert!(
                window
                    .try_find(SharedString::from(format!(
                        "mobile-item-file-menu-delete-{post}"
                    )))
                    .is_none()
            );
            window.click(
                SharedString::from(format!("mobile-item-file-menu-readonly-{post}")),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("mobile-item-file-readonly-reason").label(),
                Some(
                    "This attachment belongs to an update. Delete its source update to remove it."
                )
            );
            window.press("escape", cx);
            window.render_frame(cx);
            window.click(
                SharedString::from(format!("mobile-item-file-options-{gallery}")),
                cx,
            );
            window.render_frame(cx);
            assert!(
                window
                    .try_find(SharedString::from(format!(
                        "mobile-item-file-menu-readonly-{gallery}"
                    )))
                    .is_none()
            );
            window.click(
                SharedString::from(format!("mobile-item-file-menu-delete-{gallery}")),
                cx,
            );
            window.render_frame(cx);
            assert!(
                fixture.removed_files.borrow().is_empty(),
                "the destructive option must confirm before transport"
            );
            window.click("cancel", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(fixture.removed_files.borrow().is_empty());
        fixture.fail_remove.set(true);
        cx.update_window(window, |_, window, cx| {
            window.click(
                SharedString::from(format!("mobile-item-file-options-{gallery}")),
                cx,
            );
            window.render_frame(cx);
            window.click(
                SharedString::from(format!("mobile-item-file-menu-delete-{gallery}")),
                cx,
            );
            window.render_frame(cx);
            window.click("ok", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.removed_files.borrow().as_slice(), &[(gallery, 1)]);
        assert_eq!(fixture.files.borrow().len(), 2);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("mobile-item-files-error").label(),
                Some(crate::home::reason(&boardcraft_client::EditError::Conflict))
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn native_files_thumbnails_read_only_images_once_and_preview_closes_to_tiles(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let image = Uuid::from_u128(821);
        // The image decoder's existing PNG path is exercised by the real thumbnail request.
        let png = vec![
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 100, 96,
            248, 95, 15, 0, 2, 135, 1, 128, 235, 71, 186, 146, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66,
            96, 130,
        ];
        fixture
            .file_contents
            .borrow_mut()
            .insert(image, png.clone());
        fixture.files.borrow_mut().push(FileEntry::new(
            image,
            "pixel.png".into(),
            png.len() as u64,
            "image/png".into(),
            Uuid::from_u128(900),
            "2026-12-13T00:00:00Z".into(),
            None,
            false,
        ));
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-files", cx)
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.file_reads.borrow().as_slice(), &[image]);
        cx.update_window(window, |_, window, cx| {
            assert!(
                screen
                    .read(cx)
                    .file_thumbnails
                    .get(&image)
                    .is_some_and(Option::is_some)
            );
            window.click("mobile-item-tab-columns", cx);
            window.click("mobile-item-tab-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.file_reads.borrow().as_slice(), &[image]);
        cx.update_window(window, |_, window, cx| {
            window.click(
                SharedString::from(format!("mobile-item-file-open-{image}")),
                cx,
            )
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("native-file-preview-reset").visible());
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("native-file-preview").is_none());
            assert!(
                window
                    .find(SharedString::from(format!(
                        "mobile-item-file-options-{image}"
                    )))
                    .visible()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn native_file_viewer_respects_item_safe_area_and_close_stays_tappable(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::InputEvent as _;
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let file = Uuid::from_u128(830);
        let bytes = b"Native safe area".to_vec();
        fixture
            .file_contents
            .borrow_mut()
            .insert(file, bytes.clone());
        fixture.files.borrow_mut().push(FileEntry::new(
            file,
            "safe-area.txt".into(),
            bytes.len() as u64,
            "text/plain".into(),
            Uuid::from_u128(900),
            "2026-12-13T00:00:00Z".into(),
            None,
            false,
        ));
        let (window, screen) = visit(cx, fixture);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.set_safe_area(px(24.), px(32.), cx));
            window.click("mobile-item-tab-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(format!("mobile-item-file-open-{file}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let header = window.find("native-file-preview-header").bounds();
            let close = window.find("native-file-preview-close").bounds();
            let name = window.find("native-file-preview-name").bounds();
            let footer = window.find("native-file-preview-footer").bounds();
            assert_eq!(header.top(), px(24.));
            assert_eq!(close.top(), px(32.));
            assert_eq!(close.size.height, px(44.));
            assert!(name.top() >= header.top());
            assert!(name.bottom() <= header.bottom());
            assert_eq!(footer.bottom(), window.viewport_size().height - px(32.));
            // Insets may change while the retained fullscreen viewer is open.
            screen.update(cx, |screen, cx| screen.set_safe_area(px(30.), px(40.), cx));
            window.render_frame(cx);
            assert_eq!(
                window.find("native-file-preview-header").bounds().top(),
                px(30.)
            );
            assert_eq!(
                window.find("native-file-preview-footer").bounds().bottom(),
                window.viewport_size().height - px(40.)
            );
            let close_position = window.find("native-file-preview-close").bounds().center();
            assert!(
                window
                    .find("mobile-item-more")
                    .bounds()
                    .contains(&close_position),
                "the underlying item options button occupies the same tap position"
            );
            let touch = gpui_kit::TouchEvent {
                id: gpui_kit::TouchId(71),
                phase: gpui_kit::TouchPhase::Started,
                position: close_position,
                force: None,
                timestamp: None,
                predicted_position: None,
            };
            window.dispatch_event(touch.clone().to_platform_input(), cx);
            window.dispatch_event(
                gpui_kit::TouchEvent {
                    phase: gpui_kit::TouchPhase::Ended,
                    ..touch
                }
                .to_platform_input(),
                cx,
            );
            window.render_frame(cx);
            assert!(window.try_find("native-file-preview").is_none());
            assert!(
                !window.has_active_sheet(cx),
                "Close must consume the tap before removing its modal surface"
            );
            assert!(
                window
                    .find(format!("mobile-item-file-open-{file}"))
                    .visible()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn native_file_viewer_keeps_original_bytes_for_open_retries_and_releases_lease_on_back(
        cx: &mut TestAppContext,
    ) {
        struct Lease(Rc<Cell<usize>>);
        impl Drop for Lease {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let id = Uuid::from_u128(831);
        let original = b"\xef\xbb\xbfOne\nTwo".to_vec();
        fixture
            .file_contents
            .borrow_mut()
            .insert(id, original.clone());
        fixture.files.borrow_mut().push(FileEntry::new(
            id,
            "original.txt".into(),
            original.len() as u64,
            "application/octet-stream".into(),
            Uuid::from_u128(900),
            "2026-12-13T00:00:00Z".into(),
            None,
            false,
        ));
        let opened = Rc::new(RefCell::new(Vec::<Vec<u8>>::new()));
        let dropped = Rc::new(Cell::new(0));
        let requests = opened.clone();
        let released = dropped.clone();
        let session = Session::new(Rc::new(fixture.clone())).with_file_opener(move |download| {
            requests.borrow_mut().push(download.bytes().to_vec());
            let attempt = requests.borrow().len();
            let released = released.clone();
            Box::pin(async move {
                match attempt {
                    1 => Ok(None),
                    2 => Err("The file could not be opened in another app.".into()),
                    _ => Ok(Some(Box::new(Lease(released)) as Box<dyn std::any::Any>)),
                }
            })
        });
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, _| screen.session = session);
            window.click("mobile-item-tab-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(
                SharedString::from(format!("mobile-item-file-open-{id}")),
                cx,
            )
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("native-file-preview-name").label(),
                Some("original.txt")
            );
            let text = window.find("column-file-preview-text");
            assert!(
                gpui_kit::base::test_support::texts(window)
                    .iter()
                    .any(|record| record.path().starts_with(text.path())
                        && record.text() == "One\nTwo")
            );
            assert!(window.try_find("column-file-preview-download").is_none());
            window.click("native-file-preview-open", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("native-file-preview-fallback").label(),
                Some("No app on this device can open original.txt.")
            );
            window.click("native-file-preview-open", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("native-file-preview-fallback").label(),
                Some("The file could not be opened in another app.")
            );
            window.click("native-file-preview-open", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(dropped.get(), 0);
        assert_eq!(
            opened.borrow().as_slice(),
            &[original.clone(), original.clone(), original]
        );
        assert_eq!(
            fixture.file_reads.borrow().as_slice(),
            &[id],
            "Open retries reuse the accepted original bytes"
        );
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| assert!(screen.dismiss_updates(window, cx)));
            window.render_frame(cx);
            assert!(window.try_find("native-file-preview").is_none());
            assert!(
                window
                    .find(SharedString::from(format!("mobile-item-file-options-{id}")))
                    .visible()
            );
        })
        .unwrap();
        assert_eq!(dropped.get(), 1);
    }

    #[gpui_kit::test]
    fn native_file_viewer_close_cancels_delayed_read_and_never_reopens_after_response(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let id = Uuid::from_u128(832);
        fixture.files.borrow_mut().push(FileEntry::new(
            id,
            "delayed.txt".into(),
            15,
            "application/octet-stream".into(),
            Uuid::from_u128(900),
            "2026-12-13T00:00:00Z".into(),
            None,
            false,
        ));
        let (send, receive) = futures::channel::oneshot::channel();
        *fixture.file_read_gate.borrow_mut() = Some(receive);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("mobile-item-tab-files", cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(
                SharedString::from(format!("mobile-item-file-open-{id}")),
                cx,
            )
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.file_reads.borrow().as_slice(), &[id]);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("native-file-preview-close").visible());
            assert!(window.try_find("column-file-preview-text").is_none());
            window.click("native-file-preview-close", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            send.send(()).is_err(),
            "Close cancels the pending read future"
        );
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("native-file-preview").is_none());
            assert!(
                !screen.read(cx).file_previews[&Uuid::from_u128(ITEM)]
                    .read(cx)
                    .native_preview_open()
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
            CellValue::Location(Some(boardcraft_client::LocationValue::new(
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
        use boardcraft_client::{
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
        use boardcraft_client::TimeTrackingValue;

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
        use boardcraft_client::MirrorValue;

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
        use boardcraft_client::FormulaValue;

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
            boardcraft_client::UserDateFormat::MonthFirst,
            boardcraft_client::UserTimeFormat::TwelveHour,
        );
        read.columns.columns[1].kind = boardcraft_client::ColumnKind::LastUpdated;
        read.columns.columns[1].title = "Last updated".into();
        read.columns.cells[1].value = CellValue::LastUpdated(boardcraft_client::ItemAuditStamp {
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
    fn item_screen_renders_the_item_fields_and_all_four_tabs(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let (window, _screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("mobile-item-name").label(), Some("Ink"));
            assert_eq!(
                window.find("mobile-item-breadcrumb").label(),
                Some("Boardcraft › Review › Work")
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
            window.click("mobile-item-tab-updates", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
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
            window.render_frame(cx);
            assert!(window.find("mobile-item-files-loading").visible());
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("mobile-item-files-title").label(),
                Some(FILES_EMPTY_TITLE)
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
    fn mobile_composer_keeps_aa_above_keyboard_and_opens_the_shared_rich_pane(
        cx: &mut TestAppContext,
    ) {
        let (window, screen) = visit(cx, Fixture::new([Ok(snapshot())]));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.resize(size(px(390.), px(820.)));
            window.bounds_changed(cx);
            screen.update(cx, |screen, cx| screen.set_keyboard_occlusion(px(300.), cx));
            window.click("mobile-item-write-update", cx);
            window.render_frame(cx);
            let aa = window.find("updates-formatting").bounds();
            assert!(
                aa.bottom() <= px(520.),
                "Aa must remain above the visible keyboard edge: {aa:?}"
            );
            window.click("updates-formatting", cx);
            window.render_frame(cx);
            assert!(screen.read(cx).updates.read(cx).rich_composing());
            assert!(window.find("mobile-rich-item").visible());
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            let toolbar = window.find("updates-format-bold").bounds();
            assert!(
                toolbar.top() < px(520.),
                "Rich formatting must be reachable above the keyboard: {toolbar:?}"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_updates_dock_preserves_cancel_origin_opens_accepted_updates_and_hides_in_threads(
        cx: &mut TestAppContext,
    ) {
        let fixture = Fixture::new([Ok(snapshot())]);
        let root = Uuid::from_u128(889);
        fixture
            .conversation
            .borrow_mut()
            .posts
            .push(boardcraft_client::ConversationPost {
                id: root,
                parent_id: None,
                author_id: Uuid::from_u128(900),
                author_name: "Review Team".into(),
                body: "A thread".into(),
                body_format: "markdown".into(),
                mention_ids: Vec::new(),
                html: None,
                files: Vec::new(),
                created_at: "2026-12-12T00:00:00Z".into(),
                edited: false,
                pinned: false,
                can_edit: true,
                historical: false,
                reactions: Vec::new(),
                reply_count: 0,
            });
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
            window.click(format!("reply-{root}-updates-cancel"), cx);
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
            assert_eq!(screen.read(cx).rich_tab, ItemTab::Files);
            window.click("mobile-rich-back", cx);
            assert!(window.find("mobile-rich-item").visible());
            assert_eq!(screen.read(cx).rich_tab, ItemTab::Updates);
            window.click("mobile-rich-files", cx);
            window.click("mobile-rich-updates", cx);
            assert_eq!(screen.read(cx).rich_tab, ItemTab::Updates);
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
        let searched = Rc::new(Cell::new(0));
        let _subscription = cx.update(|cx| {
            let closed = closed.clone();
            let searched = searched.clone();
            cx.subscribe(&screen, move |_, event: &ItemScreenEvent, _| {
                if matches!(event, ItemScreenEvent::ClosePane) {
                    closed.set(closed.get() + 1);
                }
                if matches!(event, ItemScreenEvent::OpenSearch) {
                    searched.set(searched.get() + 1);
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
            window.click("mobile-rich-search", cx);
            window.click("mobile-rich-files", cx);
            window.click("mobile-rich-back", cx);
            assert!(window.find("mobile-rich-item").visible());
            assert_eq!(screen.read(cx).rich_tab, ItemTab::Updates);
            window.click("mobile-rich-files", cx);
            window.click("mobile-rich-close", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(closed.get(), 1);
        assert_eq!(searched.get(), 1);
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
        fixture
            .conversation
            .borrow_mut()
            .posts
            .push(boardcraft_client::ConversationPost {
                id: root,
                parent_id: None,
                author_id: Uuid::from_u128(900),
                author_name: "Review Team".into(),
                body: "Original update".into(),
                body_format: "markdown".into(),
                mention_ids: Vec::new(),
                html: None,
                files: Vec::new(),
                created_at: "2026-12-12T00:00:00Z".into(),
                edited: false,
                pinned: false,
                can_edit: true,
                historical: false,
                reactions: Vec::new(),
                reply_count: 0,
            });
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
            assert!(
                window
                    .find(format!("reply-{root}-updates-composer"))
                    .visible()
            );
            window
                .within(format!("reply-{root}-updates-composer"))
                .click("input-state", cx);
            window.input("Reply from Rust", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(format!("reply-{root}-updates-submit"), cx)
        })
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
            assert_eq!(
                window
                    .within(format!("edit-{root}-updates-composer"))
                    .find("input-state")
                    .value(),
                Some("Original update")
            );
            window
                .within(format!("edit-{root}-updates-composer"))
                .click("input-state", cx);
            window.press("secondary-a", cx);
            window.input("Retained edit", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(format!("edit-{root}-updates-cancel"), cx);
            window.render_frame(cx);
            let body = window.find(format!("update-body-{root}"));
            let painted = gpui_kit::base::test_support::texts(window);
            assert!(
                painted
                    .iter()
                    .any(|text| text.path().starts_with(body.path())
                        && text.text() == "Original update"
                        && text.visible()),
                "body={body:?}; painted={painted:?}"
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
            assert_eq!(
                window
                    .within(format!("edit-{root}-updates-composer"))
                    .find("input-state")
                    .value(),
                Some("Retained edit")
            );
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
        fixture
            .conversation
            .borrow_mut()
            .posts
            .push(boardcraft_client::ConversationPost {
                id: root,
                parent_id: None,
                author_id: Uuid::from_u128(900),
                author_name: "Review Team".into(),
                body: "First accepted text".into(),
                body_format: "markdown".into(),
                mention_ids: Vec::new(),
                html: None,
                files: Vec::new(),
                created_at: "2026-12-12T00:00:00Z".into(),
                edited: false,
                pinned: false,
                can_edit: true,
                historical: false,
                reactions: Vec::new(),
                reply_count: 0,
            });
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
            window
                .within(format!("edit-{root}-updates-composer"))
                .click("input-state", cx);
            window.press("secondary-a", cx);
            window.input("My retained change", cx);
        })
        .unwrap();
        {
            let mut page = fixture.conversation.borrow_mut();
            page.item_revision = 2;
            page.posts[0].body = "Peer accepted change".into();
        }
        cx.update_window(window, |_, window, cx| {
            window.click(format!("edit-{root}-updates-submit"), cx)
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.posted.borrow()[0].item_revision, 1);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window
                    .within(format!("edit-{root}-updates-composer"))
                    .find("input-state")
                    .value(),
                Some("My retained change")
            );
            assert_eq!(
                window
                    .find(format!("edit-{root}-updates-submit"))
                    .disabled(),
                Some(true)
            );
            window.click("updates-retry", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                window
                    .within(format!("edit-{root}-updates-composer"))
                    .find("input-state")
                    .value(),
                Some("My retained change")
            );
            assert_eq!(
                window
                    .find(format!("edit-{root}-updates-submit"))
                    .disabled(),
                Some(true)
            );
            window.click("updates-replace", cx);
            window.click(format!("edit-{root}-updates-submit"), cx);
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
        fixture
            .conversation
            .borrow_mut()
            .posts
            .push(boardcraft_client::ConversationPost {
                id: root,
                parent_id: None,
                author_id: Uuid::from_u128(900),
                author_name: "Review Team".into(),
                body: "Open a reply".into(),
                body_format: "markdown".into(),
                mention_ids: Vec::new(),
                html: None,
                files: Vec::new(),
                created_at: "2026-12-12T00:00:00Z".into(),
                edited: false,
                pinned: false,
                can_edit: true,
                historical: false,
                reactions: Vec::new(),
                reply_count: 0,
            });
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
            window
                .within(format!("reply-{root}-updates-composer"))
                .click("input-state", cx);
            window.input("Keep this reply draft", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(format!("reply-{root}-updates-cancel"), cx);
            assert!(
                window
                    .try_find(format!("reply-{root}-updates-composer"))
                    .is_none()
            );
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
        fixture
            .conversation
            .borrow_mut()
            .posts
            .push(boardcraft_client::ConversationPost {
                id: root,
                parent_id: None,
                author_id: Uuid::from_u128(900),
                author_name: "Review Team".into(),
                body: "Keyboard reply thread".into(),
                body_format: "markdown".into(),
                mention_ids: Vec::new(),
                html: None,
                files: Vec::new(),
                created_at: "2026-12-12T00:00:00Z".into(),
                edited: false,
                pinned: false,
                can_edit: true,
                historical: false,
                reactions: Vec::new(),
                reply_count: 0,
            });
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
            window
                .within(format!("reply-{root}-updates-composer"))
                .click("input-state", cx);
            window.input("Retain keyboard reply", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("escape", cx);
            assert!(
                window
                    .try_find(format!("reply-{root}-updates-composer"))
                    .is_none()
            );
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
                "the application keeps its explanatory viewer dock"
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
        let fixture = Fixture::new([Err(boardcraft_client::EditError::Transport), Ok(snapshot())]);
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
        let fixture = Fixture::new([Ok(snapshot()), Err(boardcraft_client::EditError::Transport)]);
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
    fn item_pane_resizes_with_captured_pointer_and_keyboard_only_on_wide_desktop(
        cx: &mut TestAppContext,
    ) {
        let (window, screen) = visit(cx, Fixture::new([Ok(snapshot())]));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.resize(size(px(1200.), px(820.)));
            window.bounds_changed(cx);
            screen.read(cx).pane_available.set(px(980.));
            window.render_frame(cx);
            assert!(window.find("item-pane-resize").visible());
            window.click("item-pane-resize", cx);
            window.press("left", cx);
            assert_eq!(screen.read(cx).pane_width(window), px(720.));
            window.press("right", cx);
            assert_eq!(screen.read(cx).pane_width(window), px(700.));
            window.press("home", cx);
            assert_eq!(screen.read(cx).pane_width(window), px(570.));
            window.press("end", cx);
            assert_eq!(screen.read(cx).pane_width(window), px(980.));
            let start = window.find("item-pane-resize").bounds().center();
            window.drag(start, start + gpui_kit::point(px(300.), px(0.)), cx);
            assert_eq!(screen.read(cx).pane_width(window), px(680.));
            assert!(screen.read(cx).pane_resize_drag.is_none());
            let start = window.find("item-pane-resize").bounds().center();
            window.drag(start, start + gpui_kit::point(px(600.), px(0.)), cx);
            assert_eq!(screen.read(cx).pane_width(window), px(570.));
            window.resize(size(px(800.), px(820.)));
            window.bounds_changed(cx);
            window.render_frame(cx);
            assert!(window.try_find("item-pane-resize").is_none());
            assert_eq!(screen.read(cx).pane_width(window), px(700.));
            window.resize(size(px(1200.), px(820.)));
            window.bounds_changed(cx);
            window.render_frame(cx);
            assert_eq!(screen.read(cx).pane_width(window), px(570.));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_panel_share_keeps_a_readonly_address_and_reports_copy(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, screen) = visit(cx, Fixture::new([Ok(snapshot())]));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.render_frame(cx);
            window.click("item-pane-share", cx);
            window.render_frame(cx);
            let address = window.find("item-share-url").value().unwrap().to_owned();
            assert!(address.ends_with(&format!("/pulses/{}", Uuid::from_u128(ITEM))));
            window.click("item-share-url", cx);
            window.input("replacement", cx);
            assert_eq!(
                window.find("item-share-url").value(),
                Some(address.as_str())
            );
            window.click("item-share-copy", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("item-share-status").label(),
                Some("Link copied.")
            );
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("item-share-url").is_none());
            assert!(window.find("item-pane-share").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_title_keeps_ime_enter_and_escape_inside_the_active_composition(
        cx: &mut TestAppContext,
    ) {
        let fixture = Fixture::new([Ok(snapshot())]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.render_frame(cx);
            window.click("item-title-rename", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let input = screen.read(cx).title_input.clone();
            input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "IME", Some(3..3), window, cx)
            });
            window.press("enter", cx);
            assert!(screen.read(cx).title_editing);
            assert!(!screen.read(cx).title_saving);
            assert!(fixture.names_saved.borrow().is_empty());
            input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "Candidate", Some(9..9), window, cx)
            });
            window.press("escape", cx);
            assert!(screen.read(cx).title_editing);
            assert!(!screen.read(cx).title_saving);
            input.update(cx, |input, cx| {
                let length = input.value().encode_utf16().count();
                input.replace_text_in_range(Some(0..length), "Composed title", window, cx);
                input.unmark_text(window, cx);
            });
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            fixture.names_saved.borrow().last().unwrap().title,
            "Composed title"
        );
        cx.read(|cx| assert!(!screen.read(cx).title_editing));
    }

    #[gpui_kit::test]
    fn item_share_reports_clipboard_failure_selects_the_address_and_retries(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, screen) = visit(cx, Fixture::new([Ok(snapshot())]));
        let (finish, pending) = futures::channel::oneshot::channel::<bool>();
        let result = Rc::new(RefCell::new(Some(pending)));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| {
                screen.session =
                    screen
                        .session
                        .clone()
                        .with_async_text_clipboard_writer(move |_| {
                            let pending = result.borrow_mut().take();
                            Box::pin(async move {
                                match pending {
                                    Some(pending) => pending.await.unwrap_or(false),
                                    None => true,
                                }
                            })
                        });
                screen.use_desktop_drawer(cx);
            });
            window.render_frame(cx);
            window.click("item-pane-share", cx);
            window.click("item-share-copy", cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("item-share-copy").label(),
                Some("Copy item link")
            );
            assert_eq!(window.find("item-share-copy").disabled(), Some(true));
            assert!(window.try_find("item-share-error").is_none());
        })
        .unwrap();
        finish.send(false).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("item-share-error").visible());
            assert!(window.try_find("item-share-status").is_none());
            assert_eq!(window.find("item-share-url").focused(), Some(true));
            let address = window.find("item-share-url").value().unwrap().to_owned();
            window.press("secondary-c", cx);
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some(address)
            );
            window.click("item-share-copy", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("item-share-status").visible());
            assert!(window.try_find("item-share-error").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_update_email_retries_the_unconfigured_host_without_losing_the_pane(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.render_frame(cx);
            window.click("item-update-email", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("item-update-email-error").label(),
                Some("Incoming item email is not configured.")
            );
            window.click("item-update-email-retry", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.email_calls.get(), 2);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("item-update-email-error").visible());
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("item-update-email-error").is_none());
            assert!(window.find("item-update-email").visible());
        })
        .unwrap();
        assert!(fixture.posted.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn item_panel_title_validates_cancels_and_requires_explicit_conflict_review(
        cx: &mut TestAppContext,
    ) {
        let fixture = Fixture::new([Ok(snapshot()), Ok(snapshot()), Ok(snapshot())]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.render_frame(cx);
            window.click("item-title-rename", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("secondary-a", cx);
            window.press("backspace", cx);
            window.press("enter", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("item-title-error").label(),
                Some("Enter an item name.")
            );
            window.input("Cancelled", cx);
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(
                window
                    .within("desktop-item-title")
                    .try_find("input-state")
                    .is_none()
            );
            assert!(fixture.names_saved.borrow().is_empty());
            assert_eq!(screen.read(cx).current_title(), "Ink");
            window.click("item-title-rename", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.input("Retained title", cx);
            fixture.name.borrow_mut().revision = 2;
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window
                    .within("desktop-item-title")
                    .find("input-state")
                    .value(),
                Some("Retained title")
            );
            assert_eq!(
                window.find("item-title-error").label(),
                Some("The item changed. Press Enter to save your name over the latest value.")
            );
            window.click("item-pane-share", cx);
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            fixture.names_saved.borrow().len(),
            1,
            "blur must not overwrite a conflict"
        );
        cx.update_window(window, |_, window, cx| {
            window.within("desktop-item-title").click("input-state", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.name.borrow().title, "Retained title");
        assert_eq!(fixture.names_saved.borrow()[1].revision, 2);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("desktop-item-title").label(),
                Some("Retained title")
            );
            assert!(
                window
                    .within("desktop-item-title")
                    .try_find("input-state")
                    .is_none()
            );
            window.click("item-title-rename", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.input("Saved on blur", cx);
            window.click("desktop-item-files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(fixture.name.borrow().title, "Saved on blur");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("desktop-item-title").label(),
                Some("Saved on blur")
            );
            assert_eq!(screen.read(cx).tab, ItemTab::Files);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn item_activity_pages_retries_and_debounces_search_inside_the_same_pane(
        cx: &mut TestAppContext,
    ) {
        use boardcraft_client::{CapturedActivityEntry, CapturedActivityPage, EditError};
        cx.update(|cx| cx.set_reduce_motion(true));
        let fixture = Fixture::new([Ok(snapshot())]);
        let entry = |ix| {
            CapturedActivityEntry::new(
                format!("event-{ix}"),
                "Alex".into(),
                Some("2026-12-13T00:00:00Z".into()),
                "Changed Status".into(),
                "Status".into(),
                "Working on it".into(),
                "Done".into(),
            )
            .with_local_timestamp(Some("2026-12-13".into()), Some("10:00".into()))
        };
        let page = |offset, entries: Vec<_>, search: &str, total| {
            CapturedActivityPage::new(
                Uuid::from_u128(BOARD),
                Uuid::from_u128(ITEM),
                offset,
                search.into(),
                entries,
                total,
                offset + 50 < total,
            )
            .with_capture(
                Some("2026-12-13T00:00:00Z".into()),
                "Captured source history".into(),
            )
        };
        fixture.activity_pages.borrow_mut().extend([
            Ok(page(0, (0..50).map(entry).collect(), "", 51)),
            Err(EditError::Transport),
            Ok(page(50, vec![entry(50)], "", 51)),
            Ok(page(0, Vec::new(), "No match", 0)),
        ]);
        let (window, screen) = visit(cx, fixture.clone());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.render_frame(cx);
            window.click("desktop-item-activity", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(screen.read(cx).tab, ItemTab::Activity);
            assert!(window.find("item-captured-activity-event-0").visible());
            // The pane's normal scroll region owns the complete bounded page.
            window.scroll(
                "desktop-item-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-18000.))),
                cx,
            );
            assert_eq!(window.find("item-activity-newer").disabled(), Some(true));
            window.click("item-activity-older", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.scroll(
                "desktop-item-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(18000.))),
                cx,
            );
            window.click("item-activity-retry", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("item-captured-activity-event-50").visible());
            assert_eq!(window.find("item-activity-older").disabled(), Some(true));
            window.scroll(
                "desktop-item-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(18000.))),
                cx,
            );
            window.click("item-activity-search", cx);
            window.input("No match", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            &*fixture.activity_calls.borrow(),
            &[(0, String::new()), (50, String::new()), (50, String::new())]
        );
        cx.background_executor
            .advance_clock(std::time::Duration::from_millis(249));
        cx.run_until_parked();
        assert_eq!(fixture.activity_calls.borrow().len(), 3);
        cx.background_executor
            .advance_clock(std::time::Duration::from_millis(1));
        cx.run_until_parked();
        assert_eq!(
            fixture.activity_calls.borrow().last(),
            Some(&(0, "No match".into()))
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("item-captured-activity-event-50").is_none());
            assert!(window.try_find("item-activity-older").is_none());
            assert_eq!(
                window.find("item-activity-search").value(),
                Some("No match")
            );
            window.click("desktop-item-updates", cx);
            window.click("desktop-item-activity", cx);
            assert_eq!(window.find("item-activity-search").value(), Some(""));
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
                    ItemScreenEvent::PaneResized => "resize",
                    ItemScreenEvent::OpenSearch => "search",
                    ItemScreenEvent::LocationChanged(_) => return,
                    ItemScreenEvent::CellSaved { .. } => "extraction-saved",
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
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(events.borrow().is_empty());
            assert!(!window.has_active_sheet(cx));
            assert!(window.find("item-captured-activity").visible());
            assert_eq!(screen.read(cx).rich_tab, ItemTab::Activity);
            window.click("mobile-rich-back", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("mobile-item").visible());
            window.click("mobile-item-more", cx);
            window.click("mobile-item-sheet-reload", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(events.borrow().is_empty());
            assert!(!window.has_active_sheet(cx));
            assert_eq!(fixture.calls.get(), 2);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn plugin_panel_uses_the_authorized_item_card(cx: &mut TestAppContext) {
        use boardcraft_client::plugins::ui::{Component, Contributions, Installed, Panel, Source};
        let mut preview = snapshot();
        preview.extensions.push(Installed {
            id: "jobs".into(),
            ui: Contributions {
                workspace_sidebar: None,
                item_panel: Some(Panel {
                    title: "Job summary".into(),
                    components: vec![Component::Field {
                        label: "Job".into(),
                        source: Source::ItemTitle,
                    }],
                }),
            },
        });
        let (window, screen) = visit(cx, Fixture::new([Ok(preview)]));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.resize(size(px(1000.), px(820.)));
            window.bounds_changed(cx);
            window.render_frame(cx);
            window.click("mobile-item-tab-item-card", cx);
            assert_eq!(window.find("item-panel-jobs").label(), Some("Job summary"));
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.render_frame(cx);
            window.click("item-plugin-panels", cx);
            assert_eq!(window.find("item-panel-jobs").label(), Some("Job summary"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn desktop_item_panel_places_scheduled_after_activity_and_loads_on_enter(
        cx: &mut TestAppContext,
    ) {
        let fixture = Fixture::new([Ok(snapshot())]);
        let (window, screen) = visit(cx, fixture);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.resize(size(px(1000.), px(820.)));
            window.bounds_changed(cx);
            screen.update(cx, |screen, cx| screen.use_desktop_drawer(cx));
            window.render_frame(cx);
            let activity = window.find("desktop-item-activity").bounds();
            let scheduled = window.find("desktop-item-scheduled").bounds();
            assert!(
                activity.left() < scheduled.left(),
                "Scheduled follows Activity log"
            );
            assert_eq!(
                window.find("desktop-item-scheduled").label(),
                Some("Scheduled")
            );
            assert!(window.try_find("scheduled-updates-error").is_none());
            window.click("desktop-item-scheduled", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(screen.read(cx).tab, ItemTab::Scheduled);
            assert!(
                window
                    .find("scheduled-updates-error")
                    .label()
                    .unwrap()
                    .starts_with("Scheduled updates could not load.")
            );
            assert!(window.find("scheduled-updates-retry").visible());
        })
        .unwrap();
    }
}

fn column_row_key(id: Uuid) -> u64 {
    let raw = id.as_u128();
    (raw as u64) ^ ((raw >> 64) as u64)
}

#[derive(Clone, Copy)]
enum ItemFilesRow {
    Header,
    GroupError(usize),
    GroupLoading(usize),
    File { group: usize, file: usize },
    LoadMore(usize),
}

impl ItemFilesRow {
    fn code(self) -> u64 {
        let (kind, index): (u64, u64) = match self {
            ItemFilesRow::Header => (0, 0),
            ItemFilesRow::GroupError(group) => (1, group as u64),
            ItemFilesRow::GroupLoading(group) => (2, group as u64),
            ItemFilesRow::File { group, file } => (3, group as u64 * 1_000_000 + file as u64),
            ItemFilesRow::LoadMore(group) => (4, group as u64),
        };
        (kind << 56) | (index & 0x00FF_FFFF_FFFF_FFFF)
    }

    fn fallback(self) -> f32 {
        match self {
            ItemFilesRow::Header => 72.,
            ItemFilesRow::GroupError(_) => 68.,
            ItemFilesRow::GroupLoading(_) => 24.,
            ItemFilesRow::File { .. } => 86.,
            ItemFilesRow::LoadMore(_) => 36.,
        }
    }
}

#[derive(Clone, Copy)]
enum NativeFilesRow {
    Tiles(usize),
    GroupError(usize),
    Loading,
    FileError,
}

impl NativeFilesRow {
    fn code(self) -> u64 {
        match self {
            NativeFilesRow::Tiles(start) => start as u64,
            NativeFilesRow::GroupError(group) => 1_000_000_000 + group as u64,
            NativeFilesRow::Loading => 2_000_000_000,
            NativeFilesRow::FileError => 2_000_000_001,
        }
    }

    fn fallback(self) -> f32 {
        match self {
            NativeFilesRow::Tiles(_) => 184.,
            NativeFilesRow::GroupError(_) => 120.,
            NativeFilesRow::Loading => 30.,
            NativeFilesRow::FileError => 30.,
        }
    }
}
