//! The board's single view catalogue, selection and management interaction owner.
use super::*;
use boardcraft_client::{
    DeleteView, DuplicateView, ReorderViews, SaveBoardView, ViewCatalog, ViewKind,
};
use gpui_kit::base::{Link, Selectable};
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::{
    Bounds, ClipboardItem, DispatchPhase, FontWeight, KeyDownEvent, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, px,
};
use std::cell::Cell;
use web_time::Instant;

pub(super) fn bounded_input(text: &str, maximum: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|ch| {
            units += ch.len_utf16();
            units <= maximum
        })
        .collect()
}

const VIEW_KINDS: [(&str, Option<ViewKind>); 18] = [
    ("Table", Some(ViewKind::Table)),
    ("Gantt", Some(ViewKind::Gantt)),
    ("Chart", Some(ViewKind::Charts)),
    ("Calendar", Some(ViewKind::Calendar)),
    ("Kanban", Some(ViewKind::Kanban)),
    ("Timeline", Some(ViewKind::Timeline)),
    ("Canvas", None),
    ("Map", Some(ViewKind::Map)),
    ("Doc", None),
    ("File gallery", None),
    ("Form", Some(ViewKind::Form)),
    ("Dashboard", None),
    ("Build with Vibe", None),
    ("Installation Tracker", None),
    ("Setup Quality Hub", None),
    ("Build app from scratch", None),
    ("Apps", None),
    ("Explore more views", None),
];

struct TabPointer {
    id: Uuid,
    origin: Point<Pixels>,
    point: Point<Pixels>,
    dragging: bool,
}
#[derive(Default)]
struct TabGeometry {
    strip: Bounds<Pixels>,
    tabs: HashMap<Uuid, Bounds<Pixels>>,
    offset: Point<Pixels>,
}

#[derive(Clone)]
#[expect(
    clippy::large_enum_variant,
    reason = "One short-lived dialog operation is consumed immediately by the dialog event loop"
)]
enum Operation {
    Read,
    Select(Uuid),
    Save(SaveBoardView, bool),
    Duplicate(Uuid, DuplicateView),
    Delete(Uuid, DeleteView),
    Reorder(ReorderViews),
}

pub(in crate::groups) struct ViewsDialog {
    pub(super) owner: WeakEntity<Table>,
    pub(super) binding: session::Session,
    pub(super) board: Uuid,
    pub(super) writable: bool,
    pub(super) sheet: bool,
    pub(super) native_palette: Option<crate::home::Palette>,
    pub(super) adding: bool,
    pub(super) search: Entity<InputState>,
    pub(super) scroll: gpui_kit::ScrollHandle,
    pub(super) _search_events: Subscription,
    pub(super) views: Vec<SavedView>,
    pub(super) pending: bool,
    pub(super) deleting: Option<Uuid>,
    pub(super) active: Option<Uuid>,
    board_revision: i64,
    selection_revision: i64,
    proposed: Option<(ViewKind, Uuid)>,
    duplicate: Option<(Uuid, Uuid)>,
    rename: Option<(SavedView, Entity<InputState>)>,
    rename_events: Option<Subscription>,
    reading: bool,
    pub(super) notice: String,
    pub(super) request: Option<Task<()>>,
    focus: HashMap<Uuid, FocusHandle>,
    copied: bool,
    width: Pixels,
    tab_drop: Option<(Uuid, bool)>,
    tab_pointer: Option<TabPointer>,
    tab_geometry: Rc<RefCell<TabGeometry>>,
    tab_scroll: gpui_kit::ScrollHandle,
    tab_suppression: Option<Instant>,
    tab_activation: Option<Subscription>,
    tab_scroll_scheduled: Rc<Cell<bool>>,
}

impl ViewsDialog {
    pub(super) fn new(
        owner: WeakEntity<Table>,
        binding: session::Session,
        board: Uuid,
        writable: bool,
        search: Entity<InputState>,
        search_events: Subscription,
    ) -> Self {
        Self {
            owner,
            binding,
            board,
            writable,
            sheet: false,
            native_palette: None,
            adding: false,
            search,
            scroll: gpui_kit::ScrollHandle::new(),
            _search_events: search_events,
            views: Vec::new(),
            pending: false,
            deleting: None,
            active: None,
            board_revision: 0,
            selection_revision: 0,
            proposed: None,
            duplicate: None,
            rename: None,
            rename_events: None,
            reading: false,
            notice: String::new(),
            request: None,
            focus: HashMap::new(),
            copied: false,
            width: px(0.),
            tab_drop: None,
            tab_pointer: None,
            tab_geometry: Rc::default(),
            tab_scroll: gpui_kit::ScrollHandle::new(),
            tab_suppression: None,
            tab_activation: None,
            tab_scroll_scheduled: Rc::new(Cell::new(false)),
        }
    }

    pub(super) fn accept(&mut self, catalog: ViewCatalog, cx: &mut Context<Self>) {
        self.board_revision = catalog.board_revision;
        self.selection_revision = catalog.selection_revision;
        self.views = catalog.views;
        for view in &self.views {
            self.focus
                .entry(view.id)
                .or_insert_with(|| cx.focus_handle());
        }
        if self.active.is_none() {
            self.active = Some(catalog.selected_view_id);
        }
        cx.notify();
    }

    pub(super) fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sheet && !self.pending {
            self.views.clear();
            self.search
                .update(cx, |input, cx| input.set_value("", w, cx));
        }
        self.run(Operation::Read, w, cx);
    }

    fn run(&mut self, operation: Operation, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        self.deleting = match &operation {
            Operation::Delete(id, _) => Some(*id),
            _ => None,
        };
        self.notice.clear();
        self.reading = matches!(operation, Operation::Read);
        let binding = self.binding.clone();
        let board = self.board;
        let active = self.active;
        let main = self.views.iter().find(|v| v.is_main).map(|v| v.id);
        let executor = cx.background_executor().clone();
        self.request = Some(cx.spawn_in(w, async move |dialog, cx| {
            let result = async {
                let target = match &operation {
                    Operation::Read => None,
                    Operation::Select(id) => Some(*id),
                    Operation::Save(input, select) => {
                        // Readback recovers an accepted save whose acknowledgement was lost.
                        let accepted = session::read_view_catalog(&binding, board, &executor).await?
                            .views.into_iter().any(|v| v.id == input.id && v.name == input.name
                                && v.kind == input.kind && v.settings.as_ref() == Some(&input.settings)
                                && v.revision > input.expected_revision);
                        if !accepted { session::save_board_view(&binding, board, input, &executor).await?; }
                        select.then_some(input.id)
                    }
                    Operation::Duplicate(id, input) => {
                        session::duplicate_board_view(&binding, board, *id, input, &executor).await?;
                        Some(input.new_id)
                    }
                    Operation::Delete(id, input) => {
                        session::delete_board_view(&binding, board, *id, input, &executor).await?;
                        if active == Some(*id) { main } else { None }
                    }
                    Operation::Reorder(input) => {
                        session::reorder_board_views(&binding, board, input, &executor).await?;
                        None
                    }
                };
                let catalog = if let Some(id) = target {
                    session::select_board_view(&binding, board, id, &executor).await?
                } else { session::read_view_catalog(&binding, board, &executor).await? };
                Ok::<_, EditError>((catalog, target))
            }.await;
            let _ = dialog.update_in(cx, |dialog, w, cx| {
                dialog.pending = false;
                dialog.deleting = None;
                match result {
                    Ok((catalog, target)) => {
                        dialog.reading = false;
                        dialog.notice.clear();
                        let mounted_view = match &operation {
                            Operation::Select(id) => catalog.views.iter().find(|view| view.id == *id).and_then(|saved| {
                                if saved.board_id != dialog.board || (saved.kind == ViewKind::Map && saved.settings.is_none()) {
                                    return None;
                                }
                                dialog.owner.upgrade().and_then(|owner| {
                                    let owner = owner.read(cx);
                                    owner.map_view.as_ref().and_then(|screen| {
                                        let mounted = screen.read(cx);
                                        (owner.board == saved.board_id && mounted.view_id() == *id && mounted.kind() == saved.kind)
                                            .then(|| (screen.clone(), saved.clone()))
                                    })
                                })
                            }),
                            _ => None,
                        };
                        let renamed = match &operation {
                            Operation::Save(input, false) if dialog.rename.as_ref().is_some_and(|(view, _)| view.id == input.id) => Some(input.id),
                            _ => None,
                        };
                        dialog.accept(catalog, cx);
                        if matches!(operation, Operation::Save(_, _)) {
                            dialog.rename = None;
                            dialog.rename_events = None;
                            dialog.proposed = None;
                        }
                        if let Some(id) = renamed {
                            dialog.restore_tab_focus(id, w, cx);
                        }
                        if matches!(operation, Operation::Duplicate(_, _)) { dialog.duplicate = None; }
                        if let Some(id) = target {
                            dialog.active = Some(id);
                            dialog.close_surface(w, cx);
                            if let Some((screen, saved)) = mounted_view {
                                let owner = dialog.owner.clone();
                                w.defer(cx, move |w, cx| {
                                    let Some(table) = owner.upgrade() else { return };
                                    let still_mounted = table.read(cx).map_view.as_ref().is_some_and(|mounted| mounted.entity_id() == screen.entity_id());
                                    if !still_mounted { return; }
                                    if saved.kind == ViewKind::Map {
                                        // A newer accepted definition remains intact if this catalogue snapshot is older.
                                        screen.update(cx, |screen, cx| {
                                            screen.accept_saved_definition(saved.board_id, saved.id, saved.revision, &saved, 0, w, cx);
                                        });
                                    }
                                    table.update(cx, |table, cx| table.reload(w, cx));
                                });
                            } else {
                                let _ = dialog.owner.update(cx, |_, cx| cx.emit(OpenView(id)));
                            }
                        }
                    }
                    Err(error) => {
                        dialog.notice = match error {
                            EditError::Conflict => "This view changed. Reload views to review the latest settings; your draft is retained.",
                            EditError::PermissionDenied => "You do not have permission to change this view.",
                            EditError::Missing => "This view is no longer available. Reload views.",
                            EditError::ViewValidation(reason) => reason.message(),
                            EditError::InvalidDraft => "The view could not be saved. Check its name and settings.",
                            _ => "The request could not be confirmed. Retry uses the same view identity.",
                        }.into();
                        if matches!(error, EditError::SessionRejected) {
                            let _ = dialog.owner.update(cx, |_, cx| cx.emit(AccessLost(error)));
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn apply(&mut self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.sheet && self.active == Some(id) && !self.adding {
            self.close_surface(w, cx);
        } else {
            self.run(Operation::Select(id), w, cx);
        }
    }

    fn create(&mut self, kind: ViewKind, w: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.pending {
            return;
        }
        let id = match self.proposed {
            Some((previous, id)) if previous == kind => id,
            _ => {
                let id = Uuid::new_v4();
                self.proposed = Some((kind, id));
                id
            }
        };
        let columns = self
            .owner
            .upgrade()
            .and_then(|owner| owner.read(cx).columns.accepted.clone())
            .map_or_else(Vec::new, |table| table.columns);
        let name = match kind {
            ViewKind::Table => "Table",
            ViewKind::Map => "Map",
            ViewKind::Kanban => "Kanban",
            ViewKind::Calendar => "Calendar",
            ViewKind::Timeline => "Timeline",
            ViewKind::Gantt => "Gantt",
            ViewKind::Charts => "Chart",
            ViewKind::Form => "Form",
        };
        self.run(
            Operation::Save(
                SaveBoardView::new(
                    id,
                    name.into(),
                    0,
                    kind,
                    super::new_visual_settings(kind, id, &columns),
                ),
                true,
            ),
            w,
            cx,
        );
    }

    fn duplicate(&mut self, view: SavedView, w: &mut Window, cx: &mut Context<Self>) {
        let id = match self.duplicate {
            Some((source, id)) if source == view.id => id,
            _ => {
                let id = Uuid::new_v4();
                self.duplicate = Some((view.id, id));
                id
            }
        };
        self.run(
            Operation::Duplicate(
                view.id,
                DuplicateView::new(view.revision, id, format!("Duplicate of {}", view.name)),
            ),
            w,
            cx,
        );
    }

    fn restore_tab_focus(&self, id: Uuid, w: &mut Window, cx: &Context<Self>) {
        let Some(focus) = self.focus.get(&id).cloned() else {
            return;
        };
        let dialog = cx.weak_entity();
        w.on_next_frame(move |w, cx| {
            let Some(dialog) = dialog.upgrade() else {
                return;
            };
            let restore = {
                let dialog = dialog.read(cx);
                dialog.rename.is_none()
                    && dialog.views.iter().any(|view| view.id == id)
                    && dialog
                        .owner
                        .upgrade()
                        .is_some_and(|owner| !owner.read(cx).presentation.is_touch())
            };
            if restore {
                focus.focus(w, cx);
            }
        });
    }

    fn begin_rename(&mut self, view: SavedView, w: &mut Window, cx: &mut Context<Self>) {
        if !self.writable {
            return;
        }
        let input = cx.new(|cx| InputState::new(w, cx).default_value(view.name.clone()));
        self.rename_events =
            Some(
                cx.subscribe_in(&input, w, |s, input, event, w, cx| match event {
                    InputEvent::Change => {
                        let text = bounded_input(&input.read(cx).value(), 100);
                        if text != input.read(cx).value().as_str() {
                            input.update(cx, |i, cx| i.set_value(text, w, cx));
                        }
                    }
                    InputEvent::PressEnter { .. } | InputEvent::Blur => s.save_rename(w, cx),
                    _ => {}
                }),
            );
        input.update(cx, |input, cx| input.focus(w, cx));
        self.rename = Some((view, input));
        cx.notify();
    }

    fn save_rename(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((view, input)) = &self.rename else {
            return;
        };
        let name = input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let Some(settings) = view.settings.clone() else {
            self.notice = "This legacy view retains its original filters. Review a canonical replacement before changing its settings.".into();
            cx.notify();
            return;
        };
        self.run(
            Operation::Save(
                SaveBoardView::new(view.id, name, view.revision, view.kind, settings),
                false,
            ),
            w,
            cx,
        );
    }

    fn reorder(&mut self, id: Uuid, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.pending {
            return;
        }
        let mut ids = self.views.iter().map(|v| v.id).collect::<Vec<_>>();
        let Some(old) = ids.iter().position(|v| *v == id) else {
            return;
        };
        ids.remove(old);
        ids.insert(index.min(ids.len()), id);
        if ids.iter().copied().eq(self.views.iter().map(|v| v.id)) {
            return;
        }
        self.run(
            Operation::Reorder(ReorderViews::new(
                self.board_revision,
                Some(self.selection_revision),
                ids,
            )),
            w,
            cx,
        );
    }

    pub(super) fn close_surface(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            if !self.sheet {
                return;
            }
            self.request = None;
            self.pending = false;
            self.reading = false;
        }
        let opened = self
            .owner
            .update(cx, |table, cx| {
                let opened = table.views_open;
                table.views_open = false;
                if opened {
                    table.views_focus.focus(w, cx);
                }
                cx.notify();
                opened
            })
            .unwrap_or(false);
        if opened && !self.sheet {
            w.close_dialog(cx);
        }
        self.adding = false;
        cx.notify();
    }

    pub(super) fn native_sheet(
        &mut self,
        safe_top: Pixels,
        safe_bottom: Pixels,
        palette: crate::home::Palette,
        focus: FocusHandle,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.native_palette = Some(palette);
        let close = cx.weak_entity();
        let dismissed = close.clone();
        let header = div()
            .id("view-picker-header")
            .test_support()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .h(px(68.))
            .flex_none()
            .child(
                div()
                    .id("view-picker-title")
                    .test_support()
                    .text_size(px(23.))
                    .font_bold()
                    .child("Views"),
            )
            .child(
                Button::new("close-views")
                    .ghost()
                    .size(px(48.))
                    .absolute()
                    .left(px(12.))
                    .top(px(10.))
                    .accessibility_label("Close views")
                    .p_0()
                    .text_color(palette.secondary)
                    .child(div().text_size(px(32.)).child("×"))
                    .on_click(move |_, w, cx| {
                        let _ = close.update(cx, |s, cx| s.close_surface(w, cx));
                    }),
            );
        let panel = div()
            .id("native-view-catalogue")
            .test_support()
            .absolute()
            .left_0()
            .right_0()
            .top(safe_top + px(92.))
            .bottom(safe_bottom)
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_hidden()
            .rounded_tl(px(24.))
            .rounded_tr(px(24.))
            .bg(palette.surface)
            .text_color(palette.foreground)
            .border_1()
            .border_color(palette.outline)
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(16.))
                    .pb(px(24.))
                    .child(cx.entity()),
            );
        gpui_kit::base::Dialog::new(cx)
            .open(true)
            .layer(2, true)
            .focus_handle(focus)
            .accessibility_label("Views")
            .close_on_escape(true)
            .close_on_backdrop_press(false)
            .on_ok(|_, _, _| false)
            .on_open_change(move |shown, _, w, cx| {
                if !shown {
                    let _ = dismissed.update(cx, |s, cx| s.close_surface(w, cx));
                }
            })
            .top_0()
            .left_0()
            .w(w.viewport_size().width)
            .h(w.viewport_size().height)
            .backdrop(div().size_full())
            .popup(panel)
            .into_any_element()
    }

    fn share(&mut self, view: SavedView, w: &mut Window, cx: &mut Context<Self>) {
        self.copied = false;
        let link = self.binding.view_link(self.board, Some(view.id));
        let input = cx.new(|cx| InputState::new(w, cx).default_value(link.clone()));
        let weak = cx.weak_entity();
        let binding = self.binding.clone();
        w.open_dialog(cx, move |dialog, _, cx| {
            let copied = weak.upgrade().is_some_and(|s| s.read(cx).copied);
            let owner = weak.clone();
            let url = link.clone();
            let external = binding.clone();
            dialog.title("Share view").child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().font_semibold().child(view.name.clone()))
                    .child("Only people with access to this view in Boardcraft can open the link.")
                    .child(
                        div().child("View").child(
                            Input::new(&input)
                                .id("view-share-url")
                                .aria_label("View URL")
                                .readonly(true)
                                .w_full(),
                        ),
                    )
                    .child(
                        Button::new("view-copy-link")
                            .ghost()
                            .label(if copied { "Copied" } else { "Copy view link" })
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                                let _ = owner.update(cx, |s, cx| {
                                    s.copied = true;
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Link::new("view-open-link")
                            .child("Open in new tab")
                            .href(link.clone())
                            .open_with(move |url, _, _, cx| {
                                external.open_external_url(
                                    url,
                                    session::ExternalUrlTarget::NewWindow,
                                    cx,
                                )
                            }),
                    ),
            )
        });
    }

    fn error(&self, cx: &Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .children((!self.notice.is_empty()).then(|| {
                div()
                    .id("view-operation-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(self.notice.clone())
                    .child(self.notice.clone())
            }))
            .when(!self.notice.is_empty() && !self.adding, |row| {
                row.child(
                    Button::new("reload-views")
                        .label(if self.sheet {
                            "Retry"
                        } else {
                            "Reload saved views"
                        })
                        .disabled(self.pending)
                        .on_click(cx.listener(|s, _, w, cx| s.reload(w, cx))),
                )
            })
            .into_any_element()
    }

    fn add_options(&self, cx: &Context<Self>) -> AnyElement {
        let palette = crate::home::Palette::from_theme(cx);
        let mut list = div()
            .id("add-view-options")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(600.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        for (name, kind) in VIEW_KINDS {
            list = list.child(
                Button::new(SharedString::from(format!("add-view-{name}")))
                    .accessibility_label(name)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .w_full()
                            .gap_3()
                            .text_size(px(16.))
                            .child(name)
                            .children(
                                kind.is_none()
                                    .then(|| div().text_xs().child("Not available")),
                            ),
                    )
                    .ghost()
                    .w_full()
                    .justify_start()
                    .h_auto()
                    .min_h(px(48.))
                    .px(px(16.))
                    .py(px(12.))
                    .rounded(px(10.))
                    .text_size(px(16.))
                    .bg(palette.surface)
                    .disabled(kind.is_none() || self.pending || !self.writable)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(kind) = kind {
                            s.create(kind, w, cx);
                        }
                    })),
            );
        }
        list.into_any_element()
    }

    fn add_menu(owner: WeakEntity<Self>, mut menu: PopupMenu) -> PopupMenu {
        for (label, kind) in VIEW_KINDS {
            let owner = owner.clone();
            menu = menu.item(PopupMenuItem::new(label).disabled(kind.is_none()).on_click(
                move |_, w, cx| {
                    if let Some(kind) = kind {
                        let _ = owner.update(cx, |s, cx| s.create(kind, w, cx));
                    }
                },
            ));
        }
        menu
    }

    fn key(&mut self, id: Uuid, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.alt
            || key.modifiers.control
            || key.modifiers.platform
            || key.modifiers.shift
        {
            return;
        }
        let Some(index) = self.views.iter().position(|v| v.id == id) else {
            return;
        };
        let next = match key.key.as_str() {
            "left" => (index + self.views.len() - 1) % self.views.len(),
            "right" => (index + 1) % self.views.len(),
            "home" => 0,
            "end" => self.views.len() - 1,
            "space" => index,
            _ => return,
        };
        w.prevent_default();
        cx.stop_propagation();
        if !self.pending {
            let id = self.views[next].id;
            if let Some(focus) = self.focus.get(&id) {
                focus.focus(w, cx);
            }
            self.run(Operation::Select(id), w, cx);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn menu(
        view: SavedView,
        index: usize,
        total: usize,
        writable: bool,
        weak: WeakEntity<Self>,
        menu: PopupMenu,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let sharing = weak.clone();
        let shared = view.clone();
        let copy = weak.clone();
        let copy_id = view.id;
        let open = weak.clone();
        let mut menu = menu
            .item(PopupMenuItem::new("Share view").on_click(move |_, w, cx| {
                let _ = sharing.update(cx, |s, cx| s.share(shared.clone(), w, cx));
            }))
            .item(
                PopupMenuItem::new("Copy link to view").on_click(move |_, _, cx| {
                    let _ = copy.update(cx, |s, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            s.binding.view_link(s.board, Some(copy_id)),
                        ));
                        s.notice.clear();
                        cx.notify();
                    });
                }),
            )
            .item(
                PopupMenuItem::new("Open view in new tab").on_click(move |_, _, cx| {
                    let _ = open.update(cx, |s, cx| {
                        s.binding.open_external_url(
                            &s.binding.view_link(s.board, Some(copy_id)),
                            session::ExternalUrlTarget::NewWindow,
                            cx,
                        );
                    });
                }),
            );
        if writable {
            let rename = weak.clone();
            let renamed = view.clone();
            let duplicate = weak.clone();
            let duplicated = view.clone();
            let reorder = weak.clone();
            let id = view.id;
            let delete = weak;
            let deleted = view.clone();
            menu = menu
                .separator()
                .item(PopupMenuItem::new("Rename view").on_click(move |_, w, cx| {
                    let _ = rename.update(cx, |s, cx| s.begin_rename(renamed.clone(), w, cx));
                }))
                .item(
                    PopupMenuItem::new("Duplicate view").on_click(move |_, w, cx| {
                        let _ =
                            duplicate.update(cx, |s, cx| s.duplicate(duplicated.clone(), w, cx));
                    }),
                )
                .submenu("Reorder (for you only)", w, cx, move |mut menu, _, _| {
                    for (label, target, disabled) in [
                        ("Move back", index.saturating_sub(1), index == 0),
                        (
                            "Move ahead",
                            (index + 1).min(total.saturating_sub(1)),
                            index + 1 >= total,
                        ),
                        ("Move to first", 0, index == 0),
                        ("Move to last", total.saturating_sub(1), index + 1 >= total),
                    ] {
                        let owner = reorder.clone();
                        menu = menu.item(PopupMenuItem::new(label).disabled(disabled).on_click(
                            move |_, w, cx| {
                                let _ = owner.update(cx, |s, cx| s.reorder(id, target, w, cx));
                            },
                        ));
                    }
                    menu
                })
                .item(
                    PopupMenuItem::new("Delete view")
                        .disabled(view.is_main || total <= 1)
                        .on_click(move |_, w, cx| {
                            let _ = delete.update(cx, |s, cx| {
                                s.run(
                                    Operation::Delete(
                                        deleted.id,
                                        DeleteView::new(deleted.revision),
                                    ),
                                    w,
                                    cx,
                                )
                            });
                        }),
                );
        }
        menu
    }

    fn cancel_tab_pointer(&mut self, cx: &mut Context<Self>) {
        if self
            .tab_pointer
            .take()
            .is_some_and(|pointer| pointer.dragging)
        {
            self.tab_suppression = Some(Instant::now() + Duration::from_millis(500));
        }
        self.tab_drop = None;
        cx.notify();
    }

    fn tab_target(&self, point: Point<Pixels>) -> Option<(Uuid, bool)> {
        let geometry = self.tab_geometry.borrow();
        if !geometry.strip.contains(&point) {
            return None;
        }
        let shift = self.tab_scroll.offset() - geometry.offset;
        geometry.tabs.iter().find_map(|(id, bounds)| {
            let bounds = Bounds::new(bounds.origin + shift, bounds.size);
            bounds
                .contains(&point)
                .then_some((*id, point.x > bounds.center().x))
        })
    }

    fn move_tab_pointer(&mut self, event: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(pointer) = self.tab_pointer.as_mut() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left)
            || !self.writable
            || self.pending
            || self.rename.is_some()
        {
            self.cancel_tab_pointer(cx);
            return;
        }
        pointer.point = event.position;
        if !pointer.dragging && (pointer.point - pointer.origin).magnitude() >= 6. {
            pointer.dragging = true;
            if let Some(focus) = self.focus.get(&pointer.id) {
                focus.focus(w, cx);
            }
        }
        if pointer.dragging {
            self.tab_drop = self.tab_target(event.position);
            w.prevent_default();
            cx.notify();
        }
    }

    fn finish_tab_pointer(&mut self, event: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left {
            return;
        }
        let Some(pointer) = self.tab_pointer.take() else {
            return;
        };
        self.tab_drop = None;
        if !pointer.dragging {
            return;
        }
        self.tab_suppression = Some(Instant::now() + Duration::from_millis(500));
        if let Some((target, after)) = self.tab_target(pointer.point)
            && target != pointer.id
        {
            let remaining = self
                .views
                .iter()
                .filter(|view| view.id != pointer.id)
                .map(|view| view.id)
                .collect::<Vec<_>>();
            if let Some(index) = remaining.iter().position(|id| *id == target) {
                self.reorder(pointer.id, index + usize::from(after), w, cx);
            }
        }
        cx.notify();
    }

    fn scroll_tab_pointer(&mut self, cx: &mut Context<Self>) {
        let Some(pointer) = self.tab_pointer.as_ref().filter(|pointer| pointer.dragging) else {
            return;
        };
        let point = pointer.point;
        let bounds = self.tab_geometry.borrow().strip;
        let velocity = if point.x < bounds.left() + px(44.) {
            -px((f32::from(bounds.left() + px(44.) - point.x) / 5.).ceil())
        } else if point.x > bounds.right() - px(44.) {
            px((f32::from(point.x - bounds.right() + px(44.)) / 5.).ceil())
        } else {
            px(0.)
        };
        let mut offset = self.tab_scroll.offset();
        let next = (offset.x - velocity).clamp(-self.tab_scroll.max_offset().x, px(0.));
        if offset.x != next {
            offset.x = next;
            self.tab_scroll.set_offset(offset);
            self.tab_drop = self.tab_target(point);
            cx.notify();
        }
    }

    pub(super) fn tabs(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.tab_activation.is_none() {
            self.tab_activation = Some(cx.observe_window_activation(w, |s, w, cx| {
                if !w.is_window_active() {
                    s.cancel_tab_pointer(cx);
                }
            }));
        }
        let style = w.text_style();
        let widths = self
            .views
            .iter()
            .map(|view| {
                if self.rename.as_ref().is_some_and(|(v, _)| v.id == view.id) {
                    px(200.)
                } else {
                    w.text_system()
                        .shape_line(
                            view.name.clone().into(),
                            px(14.),
                            &[style.to_run(view.name.len())],
                            None,
                        )
                        .width
                        + px(20.)
                        + if self.active == Some(view.id) {
                            px(25.)
                        } else {
                            px(0.)
                        }
                }
            })
            .collect::<Vec<_>>();
        let add = if self.writable { px(42.) } else { px(0.) };
        let total = widths.iter().copied().fold(px(0.), |a, b| a + b);
        let overflow = total + add > self.width;
        let available = (self.width - add - if overflow { px(74.) } else { px(0.) }).max(px(0.));
        let mut visible = Vec::new();
        let mut used = px(0.);
        for (index, width) in widths.iter().enumerate() {
            if used + *width <= available {
                visible.push(index);
                used += *width;
            }
        }
        if let Some(active) = self.views.iter().position(|v| Some(v.id) == self.active)
            && !visible.contains(&active)
        {
            while !visible.is_empty() && used + widths[active] > available {
                used -= widths[visible.pop().unwrap()];
            }
            visible.push(active);
        }
        let weak = cx.weak_entity();
        let measuring = weak.clone();
        let pointer_owner = weak.clone();
        let geometry = self.tab_geometry.clone();
        let scroll = self.tab_scroll.clone();
        let painted_geometry = geometry.clone();
        let scheduled = self.tab_scroll_scheduled.clone();
        let scrolling = self
            .tab_pointer
            .as_ref()
            .is_some_and(|pointer| pointer.dragging);
        // Keep window listeners outside the scrolling contents, including when
        // a long selected tab is wider than the viewport.
        let interaction = gpui_kit::canvas(
            move |bounds, _, cx| {
                geometry.borrow_mut().tabs.clear();
                let owner = measuring.clone();
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |s, cx| {
                        if s.width != bounds.size.width {
                            s.width = bounds.size.width;
                            cx.notify();
                        }
                    });
                });
            },
            move |_, _, w, _| {
                {
                    let mut geometry = painted_geometry.borrow_mut();
                    geometry.strip = scroll.bounds();
                    geometry.offset = scroll.offset();
                }
                let owner = pointer_owner.clone();
                w.on_mouse_event(move |event: &MouseMoveEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = owner.update(cx, |s, cx| s.move_tab_pointer(event, w, cx));
                    }
                });
                let owner = pointer_owner.clone();
                w.on_mouse_event(move |event: &MouseUpEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = owner.update(cx, |s, cx| s.finish_tab_pointer(event, w, cx));
                    }
                });
                if scrolling && !scheduled.replace(true) {
                    w.on_next_frame(move |_, cx| {
                        scheduled.set(false);
                        let _ = pointer_owner.update(cx, |s, cx| s.scroll_tab_pointer(cx));
                    });
                }
            },
        )
        .absolute()
        .inset_0();
        let mut tabs = div()
            .id("board-view-catalogue")
            .test_support()
            .capture_key_down(cx.listener(|s, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" && s.tab_pointer.is_some() {
                    s.cancel_tab_pointer(cx);
                    w.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .role(Role::TabList)
            .aria_label("Board views")
            .relative()
            .flex()
            .when(scrolling, |tabs| {
                tabs.cursor(gpui_kit::CursorStyle::ClosedHand)
            })
            .items_center()
            .gap(px(2.))
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .track_scroll(&self.tab_scroll)
            .flex_shrink_0()
            .border_b_1()
            .border_color(cx.theme().border);
        for index in visible {
            let view = self.views[index].clone();
            let id = view.id;
            let selected = self.active == Some(id);
            let geometry = self.tab_geometry.clone();
            let mut tab = div()
                .id(SharedString::from(format!("view-tab-container-{id}")))
                .relative()
                .capture_key_down(cx.listener(move |s, event: &KeyDownEvent, w, cx| {
                    if event.keystroke.key == "escape"
                        && s.rename.as_ref().is_some_and(|(view, _)| view.id == id)
                    {
                        s.rename = None;
                        s.rename_events = None;
                        s.restore_tab_focus(id, w, cx);
                        w.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .flex()
                .items_center()
                .flex_shrink_0()
                .on_prepaint(move |bounds, _, _| {
                    geometry.borrow_mut().tabs.insert(id, bounds);
                })
                .when(
                    self.tab_pointer
                        .as_ref()
                        .is_some_and(|pointer| pointer.dragging && pointer.id == id),
                    |tab| tab.opacity(0.4),
                )
                .border_b_2()
                .border_color(if selected {
                    cx.theme().primary
                } else {
                    gpui_kit::transparent_black()
                });
            if let Some((renamed, input)) = &self.rename
                && renamed.id == id
            {
                tab = tab.child(
                    Input::new(input)
                        .id("view-inline-rename")
                        .aria_label("View name")
                        .w(px(190.))
                        .m(px(4.))
                        .disabled(self.pending),
                );
            } else {
                let focus = self
                    .focus
                    .entry(id)
                    .or_insert_with(|| cx.focus_handle())
                    .clone()
                    .tab_stop(selected);
                tab = tab.child(
                    div()
                        .id(SharedString::from(format!("view-tab-{id}")))
                        .test_support()
                        .role(Role::Tab)
                        .aria_label(view.name.clone())
                        .aria_selected(selected)
                        .track_focus(&focus)
                        .cursor_pointer()
                        .when(scrolling, |label| {
                            label.cursor(gpui_kit::CursorStyle::ClosedHand)
                        })
                        .px(px(9.))
                        .pt(px(11.))
                        .pb(px(9.))
                        .text_size(px(14.))
                        .hover(|s| s.bg(cx.theme().muted))
                        .on_key_down(cx.listener(move |s, event, w, cx| s.key(id, event, w, cx)))
                        .on_click(cx.listener(move |s, event: &gpui_kit::ClickEvent, w, cx| {
                            if s.tab_suppression
                                .take()
                                .is_some_and(|until| Instant::now() < until)
                            {
                                w.prevent_default();
                                cx.stop_propagation();
                                return;
                            }
                            if let Some(focus) = s.focus.get(&id) {
                                focus.focus(w, cx);
                            }
                            if event.click_count() == 2 && s.writable {
                                if let Some(view) = s.views.iter().find(|v| v.id == id).cloned() {
                                    s.begin_rename(view, w, cx);
                                }
                            } else {
                                s.apply(id, w, cx);
                            }
                        }))
                        .when(
                            self.writable && !self.pending && self.rename.is_none(),
                            |label| {
                                label.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(
                                        move |s, event: &gpui_kit::MouseDownEvent, w, cx| {
                                            if !w.last_input_was_touch() {
                                                if let Some(focus) = s.focus.get(&id) {
                                                    focus.focus(w, cx);
                                                }
                                                s.tab_pointer = Some(TabPointer {
                                                    id,
                                                    origin: event.position,
                                                    point: event.position,
                                                    dragging: false,
                                                });
                                                s.tab_drop = None;
                                            }
                                        },
                                    ),
                                )
                            },
                        )
                        .child(view.name.clone()),
                );
            }
            if selected {
                let menu_owner = weak.clone();
                let menu_view = view.clone();
                let total = self.views.len();
                let writable = self.writable && !self.pending;
                tab = tab.child(
                    Button::new(SharedString::from(format!("view-menu-{id}")))
                        .icon(gpui_kit::assets::IconName::Ellipsis)
                        .ghost()
                        .w(px(25.))
                        .h(px(26.))
                        .p_0()
                        .accessibility_label(format!("View menu for {}", view.name))
                        .dropdown_menu(move |menu, w, cx| {
                            Self::menu(
                                menu_view.clone(),
                                index,
                                total,
                                writable,
                                menu_owner.clone(),
                                menu,
                                w,
                                cx,
                            )
                        }),
                );
            }
            if self
                .tab_pointer
                .as_ref()
                .is_some_and(|pointer| pointer.dragging)
                && let Some((target, after)) = self.tab_drop
                && target == id
            {
                tab = tab.child(
                    div()
                        .id(SharedString::from(format!("view-tab-insertion-{id}")))
                        .test_support()
                        .absolute()
                        .top(px(2.))
                        .bottom(px(2.))
                        .w(px(3.))
                        .when(after, |marker| marker.right_0())
                        .when(!after, |marker| marker.left_0())
                        .bg(cx.theme().link),
                );
            }
            if selected && self.writable {
                let context_owner = weak.clone();
                let context_view = view.clone();
                let total = self.views.len();
                let writable = !self.pending;
                tabs = tabs.child(tab.context_menu(move |menu, w, cx| {
                    Self::menu(
                        context_view.clone(),
                        index,
                        total,
                        writable,
                        context_owner.clone(),
                        menu,
                        w,
                        cx,
                    )
                }));
            } else {
                tabs = tabs.child(tab);
            }
        }
        if self.writable {
            let add_owner = weak.clone();
            tabs = tabs.child(
                Button::new("add-board-view")
                    .label("+")
                    .ghost()
                    .w(px(42.))
                    .text_size(px(20.))
                    .accessibility_label("Add view")
                    .disabled(self.pending)
                    .dropdown_menu(move |menu, _, _| Self::add_menu(add_owner.clone(), menu)),
            );
        }
        if overflow {
            let all = self.views.clone();
            let owner = weak;
            let writable = self.writable;
            tabs = tabs.child(
                Button::new("all-board-views")
                    .label("All views")
                    .ghost()
                    .w(px(74.))
                    .dropdown_menu(move |mut menu, w, cx| {
                        for view in &all {
                            let owner = owner.clone();
                            let id = view.id;
                            menu = menu.item(PopupMenuItem::new(view.name.clone()).on_click(
                                move |_, w, cx| {
                                    let _ = owner.update(cx, |s, cx| s.apply(id, w, cx));
                                },
                            ));
                        }
                        if writable {
                            let add = owner.clone();
                            menu =
                                menu.separator()
                                    .submenu("Add view", w, cx, move |menu, _, _| {
                                        Self::add_menu(add.clone(), menu)
                                    });
                        }
                        menu
                    }),
            );
        }
        div()
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .child(interaction)
            .child(tabs)
            .child(self.error(cx))
            .into_any_element()
    }
}

impl Render for ViewsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self
            .native_palette
            .filter(|_| self.sheet)
            .unwrap_or_else(|| crate::home::Palette::from_theme(cx));
        let mut body = div()
            .id("view-catalogue-surface")
            .flex()
            .flex_col()
            .min_h_0()
            .when(self.sheet, |body| body.h_full())
            .gap_3()
            .when(self.sheet, |body| body.gap_0())
            .capture_key_down(cx.listener(|s, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" {
                    if s.rename.take().is_some() {
                        s.rename_events = None;
                        cx.notify();
                    } else {
                        s.close_surface(w, cx);
                    }
                    cx.stop_propagation();
                }
            }));
        if self.adding {
            body = body.child(self.error(cx)).child(self.add_options(cx));
        } else {
            let query = self.search.read(cx).value().trim().to_lowercase();
            body = body
                .child(
                    Input::new(&self.search)
                        .id("view-search")
                        .aria_label("Search views")
                        .prefix(
                            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Search)
                                .with_size(px(24.)),
                        )
                        .cleanable(true)
                        .disabled(self.pending)
                        .large()
                        .when(self.sheet, |input| {
                            input
                                .appearance(false)
                                .min_h(px(48.))
                                .rounded(px(0.))
                                .mt(px(12.))
                                .mb(px(4.))
                                .text_size(px(14.))
                                .text_color(palette.foreground)
                                .bg(palette.raised)
                        }),
                )
                .child(
                    div()
                        .min_h(px(24.))
                        .when(self.sheet, |status| {
                            status
                                .min_h(px(16.))
                                .my(px(4.))
                                .text_size(px(14.))
                                .text_color(palette.secondary)
                        })
                        .child(self.error(cx))
                        .children(self.pending.then(|| {
                            div()
                                .id("view-operation-pending")
                                .role(Role::Status)
                                .aria_label(if self.reading {
                                    "Loading views"
                                } else {
                                    "Opening view"
                                })
                                .flex()
                                .justify_center()
                                .child(
                                    gpui_kit::component::spinner::Spinner::new()
                                        .with_size(px(24.))
                                        .color(palette.accent),
                                )
                        }))
                        .children(
                            (!self.pending
                                && self
                                    .views
                                    .iter()
                                    .all(|v| !v.name.to_lowercase().contains(&query)))
                            .then(|| {
                                div().id("empty-view-search").text_size(px(14.)).child(
                                    if query.is_empty() {
                                        "No views are available for this board."
                                    } else {
                                        "No matching views."
                                    },
                                )
                            }),
                        ),
                )
                .child(
                    div()
                        .text_size(px(if self.sheet { 16. } else { 14. }))
                        .when(self.sheet, |label| label.mt(px(12.)).mb(px(8.)))
                        .child("Board views"),
                );
            let mut rows = div()
                .id("view-catalogue-rows")
                .flex()
                .flex_col()
                .gap(px(if self.sheet { 0. } else { 8. }))
                .min_h_0()
                .when(!self.sheet, |rows| rows.max_h(px(530.)))
                .when(self.sheet, |rows| rows.flex_1())
                .overflow_y_scroll()
                .track_scroll(&self.scroll);
            for view in self
                .views
                .iter()
                .filter(|v| v.name.to_lowercase().contains(&query))
            {
                let id = view.id;
                let selected = self.active == Some(id);
                let icon = match view.kind {
                    ViewKind::Form => "▤",
                    _ => "▦",
                };
                rows = rows.child(
                    Button::new(SharedString::from(format!("open-view-{id}")))
                        .selected(selected)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .w_full()
                                .gap(px(14.))
                                .child(div().text_size(px(24.)).child(icon))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(if self.sheet { 19. } else { 14. }))
                                        .font_weight(if selected {
                                            FontWeight::BOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .child(view.name.clone()),
                                )
                                .children(selected.then(|| {
                                    div()
                                        .text_size(px(24.))
                                        .text_color(if self.sheet {
                                            palette.accent
                                        } else {
                                            cx.theme().primary
                                        })
                                        .child("✓")
                                })),
                        )
                        .accessibility_label(format!(
                            "{}{}",
                            view.name,
                            if selected { ", selected" } else { "" }
                        ))
                        .w_full()
                        .h_auto()
                        .min_h(px(if self.sheet { 66. } else { 38. }))
                        .justify_start()
                        .px(px(14.))
                        .py(px(12.))
                        .border_1()
                        .border_color(if selected {
                            cx.theme().primary
                        } else {
                            cx.theme().border
                        })
                        .text_size(px(if self.sheet { 19. } else { 14. }))
                        .font_weight(if selected {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .when(self.sheet, |row| {
                            row.px(px(18.))
                                .py(px(18.))
                                .my(px(6.))
                                .border_2()
                                .rounded(px(16.))
                                .line_height(gpui_kit::relative(1.2))
                                .border_color(if selected {
                                    palette.accent
                                } else {
                                    gpui_kit::transparent_black()
                                })
                                .bg(if selected {
                                    palette.selected
                                } else {
                                    palette.raised
                                })
                                .text_color(palette.foreground)
                        })
                        .disabled(self.pending)
                        .on_click(cx.listener(move |s, _, w, cx| s.apply(id, w, cx))),
                );
            }
            body = body.child(rows);
        }
        body.when(self.adding, |body| {
            body.children(self.pending.then(|| {
                div()
                    .id("view-operation-pending")
                    .role(Role::Status)
                    .child("Creating view…")
            }))
        })
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{AnyWindowHandle, TestAppContext, size, test::TestWindowExt};
    use serde_json::json;

    fn catalog() -> ViewCatalog {
        let views = (0..9).map(|n| json!({
            "id":Uuid::from_u128(700+n),"board_id":Uuid::from_u128(201),
            "name": if n == 0 {"Main table"} else {"Map"}, "filter":"", "shared":true,
            "owner":Uuid::from_u128(1),"filters":{}, "kind":if n == 0 {"table"} else {"map"},
            "settings":{},"revision":1,"issues":[],"position":n,"is_main":n==0
        })).collect::<Vec<_>>();
        serde_json::from_value(
            json!({"views":views,"selected_view_id":Uuid::from_u128(708),
            "board_revision":7,"selection_revision":2}),
        )
        .unwrap()
    }

    fn mount(
        cx: &mut TestAppContext,
        touch: bool,
    ) -> (AnyWindowHandle, Entity<Table>, Entity<ViewsDialog>) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(window, size(px(if touch { 390. } else { 560. }), px(860.)));
        cx.update(|cx| cx.set_reduce_motion(true));
        let dialog = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(
                        if touch {
                            crate::UiPresentation::Mobile
                        } else {
                            crate::UiPresentation::Desktop
                        },
                        cx,
                    );
                    let catalog = catalog();
                    table.binding = session::Session::with_snapshot_and_views_for_tests(
                        table.read.clone(),
                        catalog.views.clone(),
                    );
                    table.accept_view_catalog(catalog, Uuid::from_u128(708), w, cx);
                    table.saved_views.clone().unwrap()
                })
            })
            .unwrap();
        cx.run_until_parked();
        (window, table, dialog)
    }

    #[gpui_kit::test]
    fn catalogue_creation_is_separate_and_uncertain_retry_keeps_its_identity(
        cx: &mut TestAppContext,
    ) {
        let (window, table, dialog) = mount(cx, true);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.add_view(w, cx));
            w.render_frame(cx);
            assert!(w.try_find("view-search").is_none());
            assert_eq!(w.find("add-view-Canvas").disabled(), Some(true));
            assert_eq!(w.find("add-view-Doc").disabled(), Some(true));
            w.click("add-view-Form", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let first = cx.read(|cx| dialog.read(cx).proposed.unwrap());
        assert_eq!(first.0, ViewKind::Form);
        assert!(!first.1.is_nil());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(!dialog.read(cx).pending);
            assert!(w.find("view-operation-error").visible());
            w.click("add-view-Form", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| dialog.read(cx).proposed.unwrap()), first);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-view-Calendar", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let next = cx.read(|cx| dialog.read(cx).proposed.unwrap());
        assert_eq!(next.0, ViewKind::Calendar);
        assert_ne!(next.1, first.1);
    }
}
