//! Visit-local workspace navigation. No routing, requests or board writes live here.

use std::{rc::Rc, time::Duration};

use boardcraft_client::{BoardRecord, HomeWorkspace};
use gpui_kit::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, ListSizingBehavior, ParentElement, Pixels, Render, Role,
    SharedString, Size, StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::{
        Disableable, Selectable,
        motion::{Easing, Presence, Transition},
    },
    component::{
        ActiveTheme, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        popover::Popover,
        v_virtual_list,
    },
    deferred, div,
    prelude::FluentBuilder,
    px, rems,
};
use uuid::Uuid;

use crate::{board_search::filter_workspace_boards, workspace::desktop::workspace_badge};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Presentation {
    Pinned,
    Collapsed,
    Peek,
}

#[derive(Clone, Copy)]
pub(crate) enum WorkspaceAction {
    Create,
    Rename(Uuid),
    Delete(Uuid),
    Recovery,
}

pub(crate) enum NavigationEvent {
    Workspace(WorkspaceAction),
    Open(Option<Uuid>),
    NewBoard(Uuid),
    ImportData(Uuid),
    Refresh,
    Manage(Uuid),
    BrowseWorkspaces,
    Chats,
    MyWork,
    BoardAction { board: Uuid, action: BoardRowAction },
    ArchivedBoards,
}

/// One owner-scoped board-list row command; the workspace owns the dialog and
/// the request so every host shares the same behaviour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoardRowAction {
    Rename,
    MoveToFolder,
    MoveToWorkspace,
    MoveToTemplate,
    ConvertToBoard,
    ChangeType,
    ToggleFavorite,
    Duplicate,
    SaveAsTemplate,
    UseTemplate,
    Archive,
    Delete,
    Recovery,
}

enum BoardList {
    Loading,
    Ready(Vec<BoardRecord>),
    Failed,
    Denied,
}

/// The input owns the query; presentation, focus and the cancellable hover task
/// belong to this view and survive board changes and pin/collapse transitions.
pub(crate) struct Navigation {
    presentation: Presentation,
    compact: bool,
    drawer_open: bool,
    _window_bounds: Subscription,
    pointer: [bool; 2], // trigger and panel form one hover region
    transition: Option<(bool, Task<()>)>,
    rail_focus: FocusHandle,
    panel_focus: FocusHandle,
    search_focus: FocusHandle,
    search: Entity<InputState>,
    search_open: bool,
    _search_events: Subscription,
    scroll: VirtualListScrollHandle,
    boards: BoardList,
    selected: Option<Uuid>,
    workspace: Option<Uuid>,
    workspaces: Vec<HomeWorkspace>,
    switch_query: Entity<InputState>,
    switch_open: bool,
    managing: bool,
    my_work_active: bool,
    chats_active: bool,
    authenticated: bool,
    can_create_board: bool,
    busy: bool,
}

impl EventEmitter<NavigationEvent> for Navigation {}

impl Navigation {
    pub(crate) fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search boards"));
        let switch_query =
            cx.new(|cx| InputState::new(w, cx).placeholder("Search for a workspace"));
        cx.subscribe(&switch_query, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let search_events = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            presentation: Presentation::Pinned,
            compact: is_compact(w),
            drawer_open: false,
            _window_bounds: cx.observe_window_bounds(w, |view, w, cx| {
                let compact = is_compact(w);
                if compact != view.compact {
                    view.compact = compact;
                    view.transition = None;
                    view.pointer = [false; 2];
                    if view.presentation == Presentation::Peek {
                        view.presentation = Presentation::Collapsed;
                    }
                    if compact && !view.drawer_open && view.panel_focus.contains_focused(w, cx) {
                        view.rail_focus.focus(w, cx);
                    }
                }
                cx.notify();
            }),
            pointer: [false; 2],
            transition: None,
            rail_focus: cx.focus_handle().tab_stop(true),
            panel_focus: cx.focus_handle(),
            search_focus: cx.focus_handle().tab_stop(true),
            search,
            search_open: false,
            _search_events: search_events,
            scroll: VirtualListScrollHandle::new(),
            boards: BoardList::Loading,
            selected: None,
            workspace: None,
            workspaces: Vec::new(),
            switch_query,
            switch_open: false,
            managing: false,
            my_work_active: false,
            chats_active: false,
            authenticated: false,
            can_create_board: false,
            busy: false,
        }
    }

    pub(crate) fn set_workspaces(
        &mut self,
        workspaces: &[HomeWorkspace],
        can_create_board: bool,
        cx: &mut Context<Self>,
    ) {
        self.can_create_board = can_create_board;
        self.workspaces = workspaces.to_vec();
        self.workspaces
            .sort_by_cached_key(|workspace| workspace.name.to_lowercase());
        if !self.workspaces.iter().any(|w| Some(w.id) == self.workspace) {
            self.workspace = self.workspaces.first().map(|workspace| workspace.id);
        }
        cx.notify();
    }

    pub(crate) fn current_workspace(&self) -> Option<Uuid> {
        self.workspace
    }

    pub(crate) fn visible_width(&self, w: &Window) -> Pixels {
        let pinned =
            !self.chats_active && !self.compact && self.presentation == Presentation::Pinned;
        rems(if pinned { 22. } else { 4.5 }).to_pixels(w.rem_size())
    }

    pub(crate) fn refresh_workspace_boards(
        &mut self,
        boards: &[BoardRecord],
        cx: &mut Context<Self>,
    ) {
        self.boards = BoardList::Ready(boards.to_vec());
        cx.notify();
    }

    pub(crate) fn show_workspace(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace != Some(id) {
            self.set_search_open(false, window, cx);
        }
        self.workspace = Some(id);
        self.managing = true;
        self.selected = None;
        cx.notify();
    }

    pub(crate) fn loading(&mut self, authenticated: bool, cx: &mut Context<Self>) {
        self.boards = BoardList::Loading;
        self.authenticated = authenticated;
        self.busy = false;
        cx.notify();
    }

    pub(crate) fn loaded(
        &mut self,
        boards: Option<&[BoardRecord]>,
        selected: Option<Uuid>,
        denied: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = boards.and_then(|boards| {
            selected
                .and_then(|id| boards.iter().find(|board| board.id == id))
                .map(|board| board.workspace_id)
                .or(self.workspace)
                .or_else(|| boards.first().map(|board| board.workspace_id))
        });
        // A temporary list failure is not a workspace change. Keep its draft.
        if workspace.is_some() && workspace != self.workspace {
            self.workspace = workspace;
            self.set_search_open(false, w, cx);
        }
        self.selected = selected;
        self.managing = false;
        self.boards = match boards {
            Some(boards) => BoardList::Ready(boards.to_vec()),
            None if denied => BoardList::Denied,
            None => BoardList::Failed,
        };
        cx.notify();
    }

    pub(crate) fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        if busy {
            self.transition = None;
        }
        cx.notify();
    }

    pub(crate) fn set_chats_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.chats_active != active {
            self.chats_active = active;
            self.drawer_open = false;
            self.transition = None;
            self.pointer = [false; 2];
            if self.presentation == Presentation::Peek {
                self.presentation = Presentation::Collapsed;
            }
            cx.notify();
        }
    }

    pub(crate) fn set_my_work_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if active {
            self.managing = false;
            self.selected = None;
        }
        self.my_work_active = active;
        cx.notify();
    }

    /// Called for history as well as row activation; never unpins navigation.
    pub(crate) fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.transition = None;
        self.pointer = [false; 2];
        if self.drawer_open || self.presentation == Presentation::Peek {
            if self.drawer_open || self.panel_focus.contains_focused(w, cx) {
                self.rail_focus.focus(w, cx);
            }
            self.drawer_open = false;
            if self.presentation == Presentation::Peek {
                self.presentation = Presentation::Collapsed;
            }
            cx.notify();
        }
    }

    fn set_pinned(&mut self, pinned: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.transition = None;
        self.pointer = [false; 2];
        if self.compact || self.chats_active {
            self.drawer_open = pinned;
            if pinned {
                self.panel_focus.focus(w, cx);
            } else {
                self.rail_focus.focus(w, cx);
            }
            cx.notify();
            return;
        }
        self.presentation = if pinned {
            Presentation::Pinned
        } else {
            Presentation::Collapsed
        };
        self.rail_focus.focus(w, cx);
        cx.notify();
    }

    fn pointer_changed(
        &mut self,
        region: usize,
        over: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer[region] = over;
        if self.busy
            || self.compact
            || self.chats_active
            || self.drawer_open
            || self.presentation == Presentation::Pinned
            || !hover_enabled()
        {
            self.transition = None;
            return;
        }
        let over = self.pointer.iter().any(|over| *over);
        if (self.presentation == Presentation::Peek) == over {
            self.transition = None;
            return;
        }
        if self
            .transition
            .as_ref()
            .is_some_and(|(target, _)| *target == over)
        {
            return;
        }
        self.transition = None;
        self.transition = Some((
            over,
            cx.spawn_in(w, async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(if over { 140 } else { 220 }))
                    .await;
                let _ = view.update_in(cx, |view, w, cx| {
                    if view.presentation == Presentation::Pinned
                        || view.busy
                        || view.compact
                        || view.drawer_open
                        || !hover_enabled()
                    {
                        return;
                    }
                    if over && view.pointer.iter().any(|over| *over) {
                        view.presentation = Presentation::Peek;
                        view.panel_focus.focus(w, cx);
                        cx.notify();
                    } else if !over && !view.pointer.iter().any(|over| *over) {
                        view.dismiss(w, cx);
                    }
                });
            }),
        ));
    }

    fn set_search_open(&mut self, open: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.search_open = open;
        self.search.update(cx, |input, cx| {
            input.set_value("", w, cx);
            if open {
                input.focus(w, cx);
            }
        });
        cx.notify();
    }

    fn escape(&mut self, event: &gpui_kit::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            return;
        }
        // Consume before Input's Escape action. The first Escape clears search;
        // the second can dismiss the peek without ever changing the pin.
        if self.search_open
            && self
                .search
                .read(cx)
                .focus_handle(cx)
                .contains_focused(w, cx)
        {
            self.set_search_open(false, w, cx);
            self.search_focus.focus(w, cx);
            cx.stop_propagation();
        } else if self.drawer_open || self.presentation == Presentation::Peek {
            self.dismiss(w, cx);
            cx.stop_propagation();
        }
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chats = self.chats_active;
        div()
            .id("main-navigation")
            .role(Role::Navigation)
            .aria_label("Main navigation")
            .w(rems(4.5))
            .h_full()
            .flex_shrink_0()
            .py_4()
            .px_1()
            .bg(cx.theme().sidebar)
            .child(
                // Kit's managed tooltip installs its own on_hover on Button.
                // Track the trigger region on a distinct element, never twice.
                div()
                    .id("workspace-hover-trigger")
                    .when(!chats, |trigger| {
                        trigger.on_hover(
                            cx.listener(|s, over, w, cx| s.pointer_changed(0, *over, w, cx)),
                        )
                    })
                    .child(
                        Button::new("workspace-navigation-toggle")
                            .ghost()
                            .selected(!chats)
                            .w_full()
                            .h_12()
                            .px_0()
                            .accessibility_label("Workspace navigation")
                            .tooltip(if chats {
                                "Workspace"
                            } else if !self.compact && self.presentation == Presentation::Pinned {
                                "Collapse workspace navigation"
                            } else {
                                "Open workspace navigation"
                            })
                            .aria_expanded(self.panel_visible())
                            .track_focus(&self.rail_focus)
                            .disabled(self.busy)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1()
                                    .text_xl()
                                    .when(cfg!(target_os = "android"), |label| label.child("Menu"))
                                    .when(!cfg!(target_os = "android"), |label| {
                                        label.child(IconName::PanelsTopLeft)
                                    })
                                    .child(div().text_xs().child("Workspace")),
                            )
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.set_pinned(
                                    if s.compact || chats {
                                        !s.drawer_open
                                    } else {
                                        s.presentation != Presentation::Pinned
                                    },
                                    w,
                                    cx,
                                )
                            })),
                    ),
            )
            .children(self.authenticated.then(|| {
                div().flex().flex_col().gap_2().mt_2().child(
                    Button::new("workspace-rail-chats")
                        .ghost()
                        .selected(chats)
                        .w_full()
                        .h_12()
                        .px_0()
                        .disabled(self.busy)
                        .on_click(cx.listener(|nav, _, _, cx| {
                            nav.drawer_open = false;
                            cx.emit(NavigationEvent::Chats);
                        }))
                        .accessibility_label("Chats")
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1()
                                .child(IconName::MessageCircle)
                                .child(div().text_xs().child("Chats")),
                        ),
                )
            }))
    }

    fn panel_visible(&self) -> bool {
        self.drawer_open
            || (!self.chats_active && !self.compact && self.presentation != Presentation::Collapsed)
    }

    fn workspace_switcher(&self, disabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .workspaces
            .iter()
            .find(|entry| Some(entry.id) == self.workspace)
            .map_or("Workspace", |entry| entry.name.as_str());
        let weak = cx.weak_entity();
        let popup = weak.clone();
        Popover::new("workspace-switcher")
            .open(self.switch_open)
            .on_open_change(move |open, window, cx| {
                _ = weak.update(cx, |nav, cx| {
                    nav.switch_open = *open;
                    if *open {
                        nav.switch_query
                            .update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    cx.notify();
                });
            })
            .trigger(
                Button::new("workspace-switcher-trigger")
                    .outline()
                    .w_full()
                    .h(px(40.))
                    .disabled(disabled)
                    .accessibility_label(format!("Switch workspace, {name}"))
                    .child(workspace_badge(name, false))
                    .child(div().flex_1().min_w_0().truncate().child(name.to_owned()))
                    .child(IconName::ChevronDown),
            )
            .content(move |_, _, cx| {
                let Some(nav) = popup.upgrade() else {
                    return div().into_any_element();
                };
                nav.update(cx, |nav, cx| nav.workspace_options(cx).into_any_element())
            })
    }

    fn workspace_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.switch_query.read(cx).value().trim().to_lowercase();
        let mut entries = self
            .workspaces
            .iter()
            .filter(|entry| entry.name.to_lowercase().contains(&query))
            .peekable();
        let empty = entries.peek().is_none();
        div()
            .w(px(192.))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Input::new(&self.switch_query)
                    .small()
                    .aria_label("Search for a workspace"),
            )
            .child(
                div()
                    .id("workspace-options-scroll")
                    .max_h(px(258.))
                    .overflow_y_scroll()
                    .children(empty.then(|| div().p_2().child("No matching workspaces.")))
                    .children(entries.map(|entry| {
                        let id = entry.id;
                        Button::new(SharedString::from(format!("switch-workspace-{id}")))
                            .ghost()
                            .w_full()
                            .justify_start()
                            .selected(self.workspace == Some(id))
                            .h(px(36.))
                            .child(workspace_badge(&entry.name, false))
                            .child(div().truncate().child(entry.name.clone()))
                            .on_click(cx.listener(move |nav, _, window, cx| {
                                nav.switch_open = false;
                                nav.dismiss(window, cx);
                                cx.emit(NavigationEvent::Manage(id));
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_1()
                    .child(
                        Button::new("browse-all-workspaces")
                            .ghost()
                            .w_full()
                            .justify_start()
                            .label("Browse all")
                            .on_click(cx.listener(|nav, _, window, cx| {
                                nav.switch_open = false;
                                nav.dismiss(window, cx);
                                cx.emit(NavigationEvent::BrowseWorkspaces);
                                cx.notify();
                            })),
                    )
                    .when(self.can_create_board, |footer| {
                        footer.child(
                            Button::new("add-workspace")
                                .ghost()
                                .w_full()
                                .justify_start()
                                .label("Add workspace")
                                .on_click(cx.listener(|nav, _, window, cx| {
                                    nav.switch_open = false;
                                    nav.dismiss(window, cx);
                                    cx.emit(NavigationEvent::Workspace(WorkspaceAction::Create));
                                })),
                        )
                    }),
            )
    }

    fn board_row(
        &self,
        board: &BoardRecord,
        active: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = board.id;
        let name = board.name.clone();
        // Owner-scoped commands stay visible and are disabled for every other role,
        // matching the row menu.
        let owner = self.can_create_board;
        let favorite = board.favorite;
        let is_template = board.is_template;
        let weak = cx.weak_entity();
        let (first_copy, first_action) = if is_template {
            ("Use template", BoardRowAction::UseTemplate)
        } else {
            ("Duplicate", BoardRowAction::Duplicate)
        };
        let (second_copy, second_action) = if is_template {
            ("Duplicate", BoardRowAction::Duplicate)
        } else {
            ("Save as a template", BoardRowAction::SaveAsTemplate)
        };
        let favorite_label = if favorite {
            "Remove from favorites"
        } else {
            "Add to favorites"
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                Button::new(SharedString::from(format!("board-{id}")))
                    .ghost()
                    .selected(active)
                    .when(active, |button| {
                        button
                            .bg(cx.theme().sidebar_accent)
                            .text_color(cx.theme().sidebar_accent_foreground)
                    })
                    .disabled(disabled)
                    .flex_1()
                    .min_w_0()
                    .accessibility_label(if active {
                        format!("{}, current board", name)
                    } else {
                        name.clone()
                    })
                    .when(!cfg!(target_os = "android"), |button| {
                        button.child(IconName::PanelsTopLeft)
                    })
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.dismiss(w, cx);
                        cx.emit(NavigationEvent::Open(Some(id)));
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("board-menu-{id}")))
                    .ghost()
                    .icon(IconName::Ellipsis)
                    .accessibility_label(format!("Actions for {name}"))
                    .disabled(disabled)
                    .dropdown_menu(move |menu, window, cx| {
                        let submenu_weak = weak.clone();
                        let template = if is_template {
                            ("Convert to board", BoardRowAction::ConvertToBoard)
                        } else {
                            ("Move to template", BoardRowAction::MoveToTemplate)
                        };
                        menu.item(row_action_item(
                            &weak,
                            "Rename",
                            id,
                            BoardRowAction::Rename,
                            !owner,
                        ))
                        .submenu("Move to", window, cx, move |menu, _, _| {
                            menu.item(row_action_item(
                                &submenu_weak,
                                "Move to folder",
                                id,
                                BoardRowAction::MoveToFolder,
                                !owner,
                            ))
                            .item(row_action_item(
                                &submenu_weak,
                                "Move to workspace",
                                id,
                                BoardRowAction::MoveToWorkspace,
                                !owner,
                            ))
                            .item(row_action_item(
                                &submenu_weak,
                                template.0,
                                id,
                                template.1,
                                !owner,
                            ))
                        })
                        .item(row_action_item(
                            &weak,
                            "Change type",
                            id,
                            BoardRowAction::ChangeType,
                            !owner,
                        ))
                        .item(row_action_item(
                            &weak,
                            favorite_label,
                            id,
                            BoardRowAction::ToggleFavorite,
                            false,
                        ))
                        .item(row_action_item(&weak, first_copy, id, first_action, !owner))
                        .item(row_action_item(
                            &weak,
                            second_copy,
                            id,
                            second_action,
                            !owner,
                        ))
                        .item(row_action_item(
                            &weak,
                            "Archive",
                            id,
                            BoardRowAction::Archive,
                            !owner,
                        ))
                        .item(row_action_item(
                            &weak,
                            "Delete",
                            id,
                            BoardRowAction::Delete,
                            !owner,
                        ))
                        .item(row_action_item(
                            &weak,
                            "Archived & deleted boards",
                            id,
                            BoardRowAction::Recovery,
                            false,
                        ))
                    }),
            )
    }

    fn panel(
        &self,
        w: &Window,
        overlay: bool,
        visible: bool,
        width: Pixels,
        progress: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // A closing panel can still paint its slide, but cannot accept a command.
        let disabled = self.busy || !visible;
        let mut list = div().id("board-list").flex().flex_col().flex_1().min_h_0();
        match &self.boards {
            BoardList::Ready(boards) => {
                let query = self.search.read(cx).value();
                let matches = filter_workspace_boards(boards, self.workspace, &query);
                let empty = matches.is_empty();
                if empty {
                    let any = boards
                        .iter()
                        .any(|board| Some(board.workspace_id) == self.workspace);
                    list = list.child(
                        div()
                            .id("list-status")
                            .role(Role::Status)
                            .aria_label(if any {
                                "No matching boards."
                            } else {
                                "No boards"
                            })
                            .child(if any {
                                "No matching boards."
                            } else {
                                "No boards"
                            }),
                    );
                } else {
                    let row_height = rems(2.5).to_pixels(w.rem_size());
                    let sizes = Rc::new(
                        matches
                            .iter()
                            .map(|_| Size {
                                width: px(0.),
                                height: row_height,
                            })
                            .collect::<Vec<_>>(),
                    );
                    let rows = v_virtual_list(
                        cx.entity(),
                        "navigation-board-rows",
                        sizes,
                        move |nav, visible, _w, cx| {
                            let BoardList::Ready(boards) = &nav.boards else {
                                return Vec::new();
                            };
                            visible
                                .filter_map(|index| {
                                    let row = matches.get(index)?;
                                    let id = row.id;
                                    let board = boards.iter().find(|board| board.id == id)?;
                                    if let Some(plugin) = &row.plugin {
                                        return Some(
                                            div()
                                                .py_0p5()
                                                .child(
                                                    Button::new(SharedString::from(format!(
                                                        "plugin-{plugin}-{id}"
                                                    )))
                                                    .ghost()
                                                    .disabled(disabled)
                                                    .w_full()
                                                    .accessibility_label(format!(
                                                        "{}, open {}",
                                                        row.name, board.name
                                                    ))
                                                    .tooltip(format!("Open {}", board.name))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .truncate()
                                                            .child(row.name.clone()),
                                                    )
                                                    .on_click(cx.listener(move |s, _, w, cx| {
                                                        s.dismiss(w, cx);
                                                        cx.emit(NavigationEvent::Open(Some(id)));
                                                    })),
                                                )
                                                .into_any_element(),
                                        );
                                    }
                                    let active = nav.selected == Some(id);
                                    Some(
                                        div()
                                            .py_0p5()
                                            .child(nav.board_row(board, active, disabled, cx))
                                            .into_any_element(),
                                    )
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .track_scroll(&self.scroll)
                    .with_sizing_behavior(ListSizingBehavior::Auto)
                    .size_full();
                    list = list.child(rows);
                }
            }
            BoardList::Failed => {
                list = list.child("Could not load boards").child(
                    Button::new("retry-list")
                        .label("Retry board list")
                        .disabled(disabled)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(NavigationEvent::Refresh))),
                );
            }
            BoardList::Loading | BoardList::Denied => {}
        }
        let mut panel = div()
            .id("workspace-sidebar")
            .role(Role::Navigation)
            .aria_label("Workspace navigation")
            .track_focus(&self.panel_focus)
            .flex()
            .flex_col()
            .h_full()
            .w(width)
            .flex_shrink_0()
            .px_3()
            .py_4()
            .gap_2()
            .rounded_tl(px(20.))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .on_hover(cx.listener(|s, over, w, cx| s.pointer_changed(1, *over, w, cx)))
            .capture_key_down(cx.listener(Self::escape))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .child(div().flex_1().min_w_0().truncate().child("Workspace"))
                    .when(self.can_create_board, |bar| {
                        bar.child(
                            Button::new("workspace-sidebar-actions")
                                .ghost()
                                .icon(IconName::Ellipsis)
                                .accessibility_label("Workspace actions")
                                .disabled(disabled)
                                .dropdown_menu({
                                    let weak = cx.weak_entity();
                                    let id = self.workspace;
                                    move |mut menu, _, _| {
                                        for (label, action) in [
                                            ("Add workspace", Some(WorkspaceAction::Create)),
                                            ("Rename workspace", id.map(WorkspaceAction::Rename)),
                                            ("Delete workspace", id.map(WorkspaceAction::Delete)),
                                            (
                                                "View archived & deleted workspaces",
                                                Some(WorkspaceAction::Recovery),
                                            ),
                                        ] {
                                            let weak = weak.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(label)
                                                    .disabled(action.is_none())
                                                    .on_click(move |_, w, cx| {
                                                        if let Some(action) = action {
                                                            _ = weak.update(cx, |nav, cx| {
                                                                nav.dismiss(w, cx);
                                                                cx.emit(
                                                                    NavigationEvent::Workspace(
                                                                        action,
                                                                    ),
                                                                );
                                                            });
                                                        }
                                                    }),
                                            );
                                        }
                                        let weak = weak.clone();
                                        menu.item(
                                            PopupMenuItem::new("View archived & deleted boards")
                                                .disabled(id.is_none())
                                                .on_click(move |_, _, cx| {
                                                    _ = weak.update(cx, |_, cx| {
                                                        cx.emit(NavigationEvent::ArchivedBoards)
                                                    });
                                                }),
                                        )
                                    }
                                }),
                        )
                    })
                    .child(
                        Button::new("workspace-search-toggle")
                            .ghost()
                            .when(cfg!(target_os = "android"), |button| button.label("Search"))
                            .when(!cfg!(target_os = "android"), |button| {
                                button.icon(IconName::Search)
                            })
                            .accessibility_label("Search workspace boards")
                            .tooltip("Search workspace boards")
                            .aria_expanded(self.search_open)
                            .track_focus(&self.search_focus)
                            .disabled(disabled)
                            .on_click(
                                cx.listener(|s, _, w, cx| s.set_search_open(!s.search_open, w, cx)),
                            ),
                    )
                    .child(
                        Button::new("workspace-navigation-close")
                            .ghost()
                            .when(cfg!(target_os = "android"), |button| button.label("Close"))
                            .when(!cfg!(target_os = "android"), |button| {
                                button.icon(IconName::ChevronLeft)
                            })
                            .accessibility_label("Close workspace navigation")
                            .tooltip("Collapse workspace navigation")
                            .disabled(disabled)
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.drawer_open = false;
                                s.set_pinned(false, w, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.workspace_switcher(disabled, cx)),
                    )
                    .when(self.can_create_board, |bar| {
                        bar.child(
                            Button::new("workspace-quick-add")
                                .outline()
                                .icon(IconName::Plus)
                                .h(px(40.))
                                .accessibility_label("Add workspace")
                                .disabled(disabled)
                                .on_click(cx.listener(|nav, _, w, cx| {
                                    nav.dismiss(w, cx);
                                    cx.emit(NavigationEvent::Workspace(WorkspaceAction::Create));
                                })),
                        )
                    }),
            )
            .child(
                Button::new("workspace-my-work")
                    .ghost()
                    .selected(self.my_work_active)
                    .accessibility_label("My Work")
                    .child(div().flex_1().child("My Work"))
                    .disabled(disabled)
                    .on_click(cx.listener(|nav, _, window, cx| {
                        nav.dismiss(window, cx);
                        cx.emit(NavigationEvent::MyWork);
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mt_4()
                    .px_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Content"))
                    .children(self.can_create_board.then(|| {
                        let nav = cx.weak_entity();
                        let create = nav.clone();
                        add_content_menu(
                            self.workspace,
                            disabled,
                            false,
                            move |w, cx| {
                                _ = create.update(cx, |nav, cx| {
                                    nav.dismiss(w, cx);
                                    cx.emit(NavigationEvent::Workspace(WorkspaceAction::Create));
                                });
                            },
                            move |workspace, import, _, cx| {
                                let _ = nav.update(cx, |nav, cx| {
                                    if nav.can_create_board
                                        && nav.current_workspace() == Some(workspace)
                                    {
                                        cx.emit(if import {
                                            NavigationEvent::ImportData(workspace)
                                        } else {
                                            NavigationEvent::NewBoard(workspace)
                                        });
                                    }
                                });
                            },
                        )
                    })),
            )
            .children(self.workspace.map(|id| {
                Button::new("manage-workspace")
                    .ghost()
                    .w_full()
                    .accessibility_label("Manage workspace")
                    .icon(IconName::PanelsTopLeft)
                    .child(div().flex_1().child("Manage workspace"))
                    .selected(self.managing)
                    .disabled(disabled)
                    .on_click(cx.listener(move |nav, _, window, cx| {
                        nav.dismiss(window, cx);
                        cx.emit(NavigationEvent::Manage(id));
                    }))
            }))
            .children(self.search_open.then(|| {
                div().px_2().child(
                    Input::new(&self.search)
                        .id("workspace-search-input")
                        .small()
                        .w_full()
                        .disabled(disabled)
                        .aria_label("Search boards"),
                )
            }))
            .child(list);
        if overlay {
            if visible {
                // A flyout covers the board's hit targets as well as its paint.
                // Otherwise a sidebar click can also focus or activate a row below it.
                panel = panel.occlude();
            }
            panel = panel
                .absolute()
                .left(-width * (1.0 - progress))
                .top_0()
                .bottom_0()
                .shadow_lg();
        }
        panel
    }
}

/// One board-row command; each activation emits the shared workspace event so
/// the dialog and request stay in the workspace, not in navigation.
fn row_action_item(
    weak: &WeakEntity<Navigation>,
    label: &'static str,
    board: Uuid,
    action: BoardRowAction,
    disabled: bool,
) -> PopupMenuItem {
    let weak = weak.clone();
    PopupMenuItem::new(label)
        .disabled(disabled)
        .on_click(move |_, _, cx| {
            let _ = weak.update(cx, |_, cx| {
                cx.emit(NavigationEvent::BoardAction { board, action });
            });
        })
}

pub(crate) fn add_content_menu(
    workspace: Option<Uuid>,
    disabled: bool,
    touch: bool,
    open_workspace: impl Fn(&mut Window, &mut App) + 'static,
    open_new_board: impl Fn(Uuid, bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let open_new_board = std::rc::Rc::new(open_new_board);
    let open_workspace = std::rc::Rc::new(open_workspace);
    Button::new("workspace-add-content")
        .when(!touch, |button| button.ghost())
        .when(touch, |button| button.outline().size(px(40.)))
        .icon(IconName::Plus)
        .accessibility_label("Add to workspace")
        .disabled(disabled)
        .dropdown_menu(move |menu, _, _| {
            let board_action = |label: &'static str, import: bool| {
                let open_new_board = open_new_board.clone();
                PopupMenuItem::new(label)
                    .disabled(workspace.is_none())
                    .on_click(move |_, w, cx| {
                        if let Some(workspace) = workspace {
                            let open_new_board = open_new_board.clone();
                            w.defer(cx, move |w, cx| open_new_board(workspace, import, w, cx));
                        }
                    })
            };
            menu.item(board_action("New board", false))
                .item(board_action("Import data", true))
                .item(PopupMenuItem::new("New workspace").on_click({
                    let open = open_workspace.clone();
                    move |_, w, cx| {
                        let open = open.clone();
                        w.defer(cx, move |w, cx| open(w, cx));
                    }
                }))
        })
}

impl Render for Navigation {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.panel_visible();
        let pinned =
            !self.chats_active && !self.compact && self.presentation == Presentation::Pinned;
        let rail_width = rems(4.5).to_pixels(w.rem_size());
        let width = rems(17.5)
            .to_pixels(w.rem_size())
            .min((w.viewport_size().width - rail_width).max(px(0.)));
        let motion = if reduced_motion(cx) {
            Duration::ZERO
        } else {
            Duration::from_millis(300)
        };
        let overlay =
            Presence::new("workspace-navigation-slide", visible && !pinned)
                .transition(Transition::new(motion).easing(
                    Easing::cubic_bezier(0.4, 0.0, 0.2, 1.0).expect("valid sidebar easing"),
                ))
                .sample(w, cx);
        div()
            .id("workspace-navigation")
            .relative()
            .flex()
            .h_full()
            .flex_shrink_0()
            .child(self.rail(cx))
            .children(pinned.then(|| self.panel(w, false, true, width, 1.0, cx)))
            // Desktop reveals a stationary panel; compact moves the drawer.
            // Both clip at the rail and never reserve table space.
            .children((!pinned && overlay.should_render()).then(|| {
                deferred(
                    div()
                        .id("workspace-overlay-clip")
                        .absolute()
                        .left(rail_width)
                        .top_0()
                        .bottom_0()
                        .w(if self.compact {
                            width
                        } else {
                            width * overlay.progress
                        })
                        .overflow_hidden()
                        .child(self.panel(
                            w,
                            true,
                            visible,
                            width,
                            if self.compact { overlay.progress } else { 1.0 },
                            cx,
                        )),
                )
                .with_priority(1)
            }))
    }
}

fn is_compact(w: &Window) -> bool {
    // This is the application viewport breakpoint, independent of UI font zoom.
    w.viewport_size().width <= px(700.)
}

fn reduced_motion(cx: &gpui_kit::App) -> bool {
    cx.reduce_motion()
}
fn hover_enabled() -> bool {
    !cfg!(target_os = "android")
}
