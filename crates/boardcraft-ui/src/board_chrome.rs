//! The same board title, view tabs, tools and cell lanes on every Rust client.
//! Callers retain data and commands; these components own the visible structure.
use crate::UiPresentation;
use crate::home::Palette;
use gpui_kit::{
    AnyElement, App, ElementId, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, Role, SharedString, StatefulInteractiveElement, StyleRefinement,
    Styled, TestSupportExt, Window,
    component::{
        ActiveTheme, IconName, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        spinner::Spinner,
    },
    div,
    prelude::FluentBuilder,
    px, rems,
};
use std::rc::Rc;

pub(crate) const BOARD_FIND_DOCK_HEIGHT: f32 = 4.5;

/// Native board quick find. The client owns the query, debounce and focus;
/// this dock presents the MAUI board-search actions without a second view layer.
#[derive(IntoElement)]
pub struct BoardFindDock {
    search: Entity<InputState>,
    busy: bool,
    disabled: bool,
    focused: bool,
    focus: Option<FocusHandle>,
    clear: Option<Button>,
    cancel: Option<Button>,
    home: Option<Button>,
    filters: Option<Button>,
}

impl BoardFindDock {
    pub fn new(search: &Entity<InputState>) -> Self {
        Self {
            search: search.clone(),
            busy: false,
            disabled: false,
            focused: false,
            focus: None,
            clear: None,
            cancel: None,
            home: None,
            filters: None,
        }
    }
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }
    /// Track the whole dock so focus can move to Clear or Cancel without ending a search.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }
    pub fn clear(mut self, button: Button) -> Self {
        self.clear = Some(button);
        self
    }
    pub fn cancel(mut self, button: Button) -> Self {
        self.cancel = Some(button);
        self
    }
    pub fn home(mut self, button: Button) -> Self {
        self.home = Some(button);
        self
    }
    pub fn filters(mut self, button: Button) -> Self {
        self.filters = Some(button);
        self
    }
}

impl RenderOnce for BoardFindDock {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::base::Disableable;
        let mut input = Input::new(&self.search)
            .id("mobile-quick-find")
            .large()
            .bordered(false)
            .appearance(false)
            .flex_1()
            .min_w_0()
            .aria_label("Quick find")
            .disabled(self.disabled);
        if self.busy {
            // The Android host currently leaves SVG elements blank in a live
            // frame, including the spinner; keep progress visible as text.
            input = if cfg!(target_os = "android") {
                input.prefix(
                    div()
                        .id("mobile-filter-progress")
                        .role(Role::Status)
                        .aria_label("Filtering items")
                        .child("…"),
                )
            } else {
                input.prefix(Spinner::new().small())
            };
        } else {
            input = input.prefix(gpui_kit::component::Icon::new(IconName::Search));
        }
        let mut search = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(rems(3.25))
            .pl_3()
            .pr_2()
            .rounded_full()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .child(input);
        if !self.search.read(cx).value().is_empty() {
            search = search.children(self.clear.map(|button| {
                let button = if cfg!(target_os = "android") {
                    button.label("×")
                } else {
                    button.icon(IconName::Close)
                };
                button
                    .ghost()
                    .accessibility_label("Clear board filter")
                    .h(rems(2.75))
                    .w(rems(2.25))
                    .disabled(self.disabled)
            }));
        }
        let mut dock = div()
            .id("board-find-dock")
            .role(Role::Toolbar)
            .aria_label("Board quick find")
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .pt_2()
            .pb_3()
            .h(rems(BOARD_FIND_DOCK_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .child(search);
        if let Some(focus) = &self.focus {
            dock = dock.track_focus(focus);
        }
        if self.focused {
            dock = dock.children(self.cancel.map(|button| {
                button
                    .label("Cancel")
                    .h(rems(3.25))
                    .w(rems(7.))
                    .rounded_full()
            }));
        } else {
            dock = dock
                .children(self.filters.map(|button| {
                    button
                        .icon(gpui_kit::assets::IconName::ListFilter)
                        .accessibility_label("Board filters")
                        .small()
                        .px_0()
                        .size(rems(3.25))
                        .rounded_full()
                }))
                .children(self.home.map(|button| {
                    button
                        .icon(gpui_kit::assets::IconName::House)
                        .accessibility_label("Home")
                        .small()
                        .px_0()
                        .size(rems(3.25))
                        .rounded_full()
                }));
        }
        dock
    }
}

/// The Main table's selected-item actions. Clients retain the selection and commands,
/// and place this bar outside their table's scrolling region.
#[derive(IntoElement)]
pub struct BoardSelectionBar {
    count: usize,
    status_controls: Option<AnyElement>,
    duplicate: Option<Button>,
    export: Option<(Button, bool)>,
    archive: Option<Button>,
    delete: Option<Button>,
    convert: Option<Button>,
    move_to: Option<Button>,
    clear: Option<Button>,
    error: Option<String>,
    compact: bool,
}

impl BoardSelectionBar {
    pub fn new(count: usize) -> Self {
        Self {
            count,
            status_controls: None,
            duplicate: None,
            export: None,
            archive: None,
            delete: None,
            convert: None,
            move_to: None,
            clear: None,
            error: None,
            compact: false,
        }
    }
    /// Compact touch widths match the reference's scrolling phone bar.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
    /// Column choice and label picker, owned by the client's accepted Status state.
    pub fn status_controls(mut self, controls: impl IntoElement) -> Self {
        self.status_controls = Some(controls.into_any_element());
        self
    }
    pub(crate) fn duplicate(mut self, button: Button) -> Self {
        self.duplicate = Some(button);
        self
    }
    pub(crate) fn export(mut self, button: Button, exporting: bool, error: Option<&str>) -> Self {
        self.export = Some((button, exporting));
        self.error = error.map(str::to_owned);
        self
    }
    pub fn archive(mut self, button: Button) -> Self {
        self.archive = Some(button);
        self
    }
    pub fn delete(mut self, button: Button) -> Self {
        self.delete = Some(button);
        self
    }
    pub(crate) fn convert(mut self, button: Button) -> Self {
        self.convert = Some(button);
        self
    }
    pub fn move_to(mut self, button: Button) -> Self {
        self.move_to = Some(button);
        self
    }
    pub fn clear(mut self, button: Button) -> Self {
        self.clear = Some(button);
        self
    }
}

impl RenderOnce for BoardSelectionBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::component::Icon;
        let mut actions = div()
            .id("board-selection-actions")
            .flex()
            .min_w_0()
            .items_stretch()
            .overflow_x_scroll()
            .child(
                div()
                    .id("board-selection-count")
                    .role(Role::Status)
                    .aria_label(format!("{} selected", self.count))
                    .test_support()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_center()
                    .flex_shrink_0()
                    .min_w(if self.compact {
                        gpui_kit::rems(3.5)
                    } else {
                        gpui_kit::rems(4.)
                    })
                    .px(if self.compact {
                        gpui_kit::rems(0.5)
                    } else {
                        gpui_kit::rems(1.0625)
                    })
                    .rounded_l_lg()
                    .bg(cx.theme().primary)
                    .text_color(cx.theme().primary_foreground)
                    .child(div().text_2xl().child(self.count.to_string()))
                    .child(div().text_xs().child("selected")),
            )
            .children(self.status_controls);
        let (export, exporting) = self.export.unzip();
        for (button, caption, icon) in [
            (self.duplicate, "Duplicate", "icons/copy.svg"),
            (
                export,
                if exporting == Some(true) {
                    "Exporting…"
                } else {
                    "Export"
                },
                "icons/download.svg",
            ),
            (self.archive, "Archive", "icons/archive.svg"),
            (self.delete, "Delete", "icons/trash.svg"),
            (self.convert, "Convert", "icons/arrow-right-left.svg"),
            (self.move_to, "Move to", "icons/arrow-right.svg"),
        ] {
            if let Some(button) = button {
                let compact = self.compact;
                // The reference's phone bar stacks the icon above the label at
                // every width; the strip scrolls when it cannot fit.
                let content = div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1p5()
                    .child(Icon::default().path(icon).small());
                actions = actions.child(
                    button
                        .ghost()
                        .accessibility_label(caption)
                        .h_full()
                        .min_w(if compact {
                            // 66px at the 16px rem used by the reference.
                            gpui_kit::rems(4.125)
                        } else {
                            gpui_kit::rems(4.75)
                        })
                        .flex_shrink_0()
                        .px(gpui_kit::rems(0.75))
                        .rounded_none()
                        .child(content.child(div().text_xs().child(caption))),
                );
            }
        }
        div()
            .id("board-selection-bar")
            .role(Role::Toolbar)
            .aria_label("Selected item actions")
            .test_support()
            .occlude()
            .relative()
            .flex()
            .items_stretch()
            .h(rems(4.375))
            .max_w_full()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .shadow_lg()
            .child(actions.children(self.clear.map(|button| {
                button
                    .ghost()
                    .label("×")
                    .accessibility_label("Clear item selection")
                    .h_full()
                    .w(gpui_kit::rems(2.5))
                    .flex_shrink_0()
                    .rounded_none()
                    .border_l_1()
                    .border_color(cx.theme().border)
            })))
            .children(self.error.map(|error| {
                div()
                    .id("selection-export-error")
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .test_support()
                    .absolute()
                    .bottom_full()
                    .left_0()
                    .right_0()
                    .border_1()
                    .border_color(cx.theme().warning)
                    .bg(cx.theme().background)
                    .p_3()
                    .text_sm()
                    .child(error)
            }))
    }
}

#[derive(IntoElement)]
pub struct BoardHeader {
    title: SharedString,
    title_action: Option<AnyElement>,
    actions: Option<AnyElement>,
}

impl BoardHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            title_action: None,
            actions: None,
        }
    }

    pub(crate) fn title_action(mut self, action: impl IntoElement) -> Self {
        self.title_action = Some(action.into_any_element());
        self
    }

    pub fn actions(mut self, actions: impl IntoElement) -> Self {
        self.actions = Some(actions.into_any_element());
        self
    }
}

impl RenderOnce for BoardHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .id("board-header")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .py_2()
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("board-title")
                            .role(Role::Heading)
                            .min_w_0()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(self.title),
                    )
                    .children(self.title_action),
            )
            .children(self.actions)
    }
}

/// The reference mobile app's view row: the current view picker and, for an editable
/// board, the adjacent add-view button. The desktop tab strip is not shown on
/// the phone, so this shared component carries the same saved-view commands.
#[derive(IntoElement)]
pub struct BoardViewRow {
    name: SharedString,
    palette: Palette,
    can_add: bool,
    on_views: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_add: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

impl BoardViewRow {
    pub fn new(name: impl Into<SharedString>, palette: Palette) -> Self {
        Self {
            name: name.into(),
            palette,
            can_add: false,
            on_views: None,
            on_add: None,
        }
    }
    pub fn can_add(mut self, can_add: bool) -> Self {
        self.can_add = can_add;
        self
    }
    pub fn on_views(mut self, listener: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_views = Some(Rc::new(listener));
        self
    }
    pub fn on_add(mut self, listener: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_add = Some(Rc::new(listener));
        self
    }
}

impl RenderOnce for BoardViewRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let p = self.palette;
        // Android draws no SVG assets in a live frame, so the table glyph is
        // built from the same bordered dividers rather than an icon asset.
        let table_icon = div()
            .w(px(18.))
            .h(px(16.))
            .flex_shrink_0()
            .relative()
            .rounded(px(2.))
            .border_1()
            .border_color(p.secondary)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(4.))
                    .h(px(1.))
                    .bg(p.secondary),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(6.))
                    .w(px(1.))
                    .bg(p.secondary),
            );
        let chevron = div()
            .flex_shrink_0()
            .text_color(p.secondary)
            .child(gpui_kit::component::Icon::new(IconName::ChevronDown).small());
        let mut picker = div()
            .id("mobile-views-open")
            .test_support()
            .role(Role::Button)
            .aria_label("Choose board view")
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .min_h(px(46.))
            .rounded(px(12.))
            .border_1()
            .border_color(p.outline)
            .bg(p.background)
            .cursor_pointer()
            .child(table_icon)
            .child(
                div()
                    .id("mobile-view-name")
                    .test_support()
                    .role(Role::Label)
                    .aria_label(self.name.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(17.))
                    .text_color(p.foreground)
                    .child(self.name),
            )
            .child(chevron);
        if let Some(on_views) = self.on_views {
            picker = picker.on_click(move |_, window, cx| on_views(window, cx));
        }
        let add = self.can_add.then(|| {
            let mut add = div()
                .id("mobile-add-view")
                .test_support()
                .role(Role::Button)
                .aria_label("Add view")
                .flex()
                .items_center()
                .justify_center()
                .size(px(46.))
                .flex_shrink_0()
                .rounded(px(12.))
                .bg(p.selected)
                .cursor_pointer()
                .text_color(p.foreground)
                .child(gpui_kit::component::Icon::new(IconName::Plus).size(px(20.)));
            if let Some(on_add) = self.on_add {
                add = add.on_click(move |_, window, cx| on_add(window, cx));
            }
            add
        });
        div()
            .id("mobile-view-row")
            .test_support()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(16.))
            .pt(px(2.))
            .pb(px(10.))
            .child(picker)
            .children(add)
    }
}

#[derive(IntoElement, Default)]
pub struct BoardToolbar {
    new_item: Option<Button>,
    new_item_options: Option<AnyElement>,
    search: Option<(Entity<InputState>, ElementId)>,
    filters: Option<AnyElement>,
    settings: Option<AnyElement>,
    tools: Option<AnyElement>,
    trailing: Vec<Button>,
    busy: bool,
    presentation: UiPresentation,
}

impl BoardToolbar {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn new_item(mut self, button: Button) -> Self {
        self.new_item = Some(button);
        self
    }
    pub fn new_item_options(mut self, button: impl IntoElement) -> Self {
        self.new_item_options = Some(button.into_any_element());
        self
    }
    pub fn search(mut self, state: &Entity<InputState>, id: impl Into<ElementId>) -> Self {
        self.search = Some((state.clone(), id.into()));
        self
    }
    pub(crate) fn filters(mut self, filters: impl IntoElement) -> Self {
        self.filters = Some(filters.into_any_element());
        self
    }
    pub(crate) fn settings(mut self, settings: impl IntoElement) -> Self {
        self.settings = Some(settings.into_any_element());
        self
    }
    pub fn tools(mut self, button: impl IntoElement) -> Self {
        self.tools = Some(button.into_any_element());
        self
    }
    pub fn action(mut self, button: Button) -> Self {
        self.trailing.push(button.ghost());
        self
    }
    pub fn presentation(mut self, presentation: UiPresentation) -> Self {
        self.presentation = presentation;
        self
    }
    pub fn search_disabled(mut self, disabled: bool) -> Self {
        self.busy = disabled;
        self
    }
    pub fn new_item_options_trigger(id: impl Into<ElementId>) -> Button {
        let button = Button::new(id)
            .primary()
            .small()
            .accessibility_label("New item options");
        if cfg!(target_os = "android") {
            button.large().label("v").min_h(rems(2.75))
        } else {
            button.icon(IconName::ChevronDown)
        }
    }
    pub fn tools_trigger(id: impl Into<ElementId>) -> Button {
        let button = Button::new(id).ghost().accessibility_label("Board tools");
        if cfg!(target_os = "android") {
            button.large().label("…").min_h(rems(2.75))
        } else {
            button.small().icon(IconName::Ellipsis)
        }
    }
}

impl RenderOnce for BoardToolbar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut tools = div()
            .id("board-tools")
            .role(Role::Toolbar)
            .aria_label("Board tools")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .py_2();
        if self.new_item.is_some() || self.new_item_options.is_some() {
            tools = tools.child(
                div()
                    .flex()
                    .items_center()
                    .children(self.new_item.map(|button| {
                        let button = button.primary().label("New item");
                        if self.presentation.is_touch() {
                            button.large().min_h(rems(2.75))
                        } else {
                            button.small()
                        }
                    }))
                    .children(self.new_item_options),
            );
        }
        if let Some((state, id)) = self.search {
            tools = tools.child(
                Input::new(&state)
                    .id(id)
                    .small()
                    .bordered(false)
                    .prefix(IconName::Search)
                    .w_48()
                    .aria_label("Search items")
                    .disabled(self.busy),
            );
        }
        tools
            .children(self.filters)
            .children(self.settings)
            .children(self.trailing.into_iter().map(|button| {
                if self.presentation.is_touch() {
                    button.large().min_h(rems(2.75))
                } else {
                    button.small()
                }
            }))
            .children(self.tools)
    }
}

/// Item and column-header lanes share the same geometry. Row commands and
/// editors stay inside the name lane; optional columns do not resize that lane.
#[derive(IntoElement)]
pub struct BoardRow {
    leading: Option<AnyElement>,
    name: AnyElement,
    cells: Vec<BoardCell>,
    trailing: Option<AnyElement>,
    header: bool,
    summary: bool,
    touch: bool,
    presentation: UiPresentation,
    horizontal_offset: f32,
    viewport_width: Option<gpui_kit::Pixels>,
    column_extent: Option<f32>,
    name_width: Option<f32>,
    /// Subitem rows indent their frozen name lane without moving the columns.
    name_indent: f32,
    item_selected: Option<bool>,
}

enum BoardCell {
    Wrapped(AnyElement, Option<f32>, Option<f32>),
    Positioned(AnyElement),
}

impl BoardCell {
    fn width(&self, fallback: f32) -> f32 {
        match self {
            Self::Wrapped(_, width, _) => width.unwrap_or(fallback),
            Self::Positioned(_) => 0.,
        }
    }
}

impl BoardRow {
    pub fn new(name: impl IntoElement) -> Self {
        Self {
            leading: None,
            name: name.into_any_element(),
            cells: Vec::new(),
            trailing: None,
            header: false,
            summary: false,
            touch: false,
            presentation: UiPresentation::default(),
            horizontal_offset: 0.,
            viewport_width: None,
            column_extent: None,
            name_width: None,
            name_indent: 0.,
            item_selected: None,
        }
    }
    pub(crate) fn name_indent(mut self, indent: f32) -> Self {
        self.name_indent = indent.max(0.);
        self
    }
    pub(crate) fn item_selected(mut self, selected: bool) -> Self {
        self.item_selected = Some(selected);
        self
    }
    pub(crate) fn name_width(mut self, width: f32) -> Self {
        self.name_width = Some(width.max(0.));
        self
    }
    pub fn leading(mut self, leading: impl IntoElement) -> Self {
        self.leading = Some(leading.into_any_element());
        self
    }
    pub fn cell(mut self, cell: impl IntoElement) -> Self {
        self.cells
            .push(BoardCell::Wrapped(cell.into_any_element(), None, None));
        self
    }
    /// Saved column geometry is data; all presentations consume the same width.
    pub fn cell_with_width(mut self, cell: impl IntoElement, width: i64) -> Self {
        self.cells.push(BoardCell::Wrapped(
            cell.into_any_element(),
            Some(width.clamp(48, 800) as f32 / 16.),
            None,
        ));
        self
    }
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }
    pub fn header(mut self) -> Self {
        self.header = true;
        self
    }
    pub(crate) fn summary(mut self) -> Self {
        self.summary = true;
        self
    }
    pub fn touch(mut self) -> Self {
        self.touch = true;
        self
    }
    pub fn presentation(mut self, presentation: UiPresentation) -> Self {
        self.presentation = presentation;
        self.touch = presentation.is_touch();
        self
    }
    /// The board scroll owner supplies one offset to headers and all item rows.
    pub fn horizontal_offset(mut self, offset: f32) -> Self {
        self.horizontal_offset = offset;
        self
    }
    pub(crate) fn viewport_width(mut self, width: gpui_kit::Pixels) -> Self {
        self.viewport_width = Some(width);
        self
    }
    pub(crate) fn column_extent(mut self, width: f32) -> Self {
        self.column_extent = Some(width);
        self
    }
    pub(crate) fn positioned_cell(mut self, cell: impl IntoElement, left: f32, width: f32) -> Self {
        self.cells.push(BoardCell::Wrapped(
            cell.into_any_element(),
            Some(width),
            Some(left),
        ));
        self
    }

    /// Idle controls can take the slot geometry on their own root.
    pub(crate) fn direct_cell(mut self, cell: AnyElement) -> Self {
        self.cells.push(BoardCell::Positioned(cell));
        self
    }

    pub(crate) fn cell_style(left: f32, width: f32, border: gpui_kit::Hsla) -> StyleRefinement {
        StyleRefinement::default()
            .absolute()
            .top_0()
            .left(rems(left))
            .h_full()
            .w(rems(width))
            .border_l_1()
            .border_color(border)
    }
}

fn compact_board_rows(presentation: UiPresentation, window: &Window) -> bool {
    presentation.is_touch() || window.viewport_size().width <= gpui_kit::px(700.)
}
/// Horizontal content insets, in rem, for the same board on every client.
pub(crate) fn board_content_insets(presentation: UiPresentation) -> (f32, f32) {
    if presentation.is_touch() {
        (1., 0.)
    } else {
        (2.5, 1.5)
    }
}
fn board_row_viewport(
    width: gpui_kit::Pixels,
    presentation: UiPresentation,
    window: &Window,
) -> f32 {
    let (left, right) = board_content_insets(presentation);
    (width / window.rem_size() - left - right).max(0.)
}
fn compact_name_track(viewport: f32, name_width: Option<f32>) -> f32 {
    (viewport - 4.).clamp(10., name_width.unwrap_or(22.5).max(10.))
}

fn desktop_name_track(viewport: f32, name_width: Option<f32>) -> f32 {
    // Leave room for a data column even when a sidebar or panel opens.
    name_width
        .unwrap_or(22.5)
        .min((viewport - 3.5 - 10.).max(10.))
}

/// Track positions and clipping use the same fixed lanes as the rendered row.
pub(crate) fn board_column_viewport(
    width: gpui_kit::Pixels,
    presentation: UiPresentation,
    offset: f32,
    name_width: Option<f32>,
    window: &Window,
) -> (f32, std::ops::Range<f32>, f32) {
    let viewport = board_row_viewport(width, presentation, window);
    // Right padding follows the last column. During a pan the viewport can
    // show cells all the way to the window edge, past that padding.
    let right = offset + viewport + board_content_insets(presentation).1 - 0.375;
    if compact_board_rows(presentation, window) {
        let name = compact_name_track(viewport, name_width);
        let fixed = 2.375 + name;
        let frozen = 2.375 + (name - offset).clamp(10., name);
        (
            fixed,
            offset + frozen - fixed..right - fixed,
            8.75,
        )
    } else {
        let fixed = 3.5 + desktop_name_track(viewport, name_width);
        (fixed, offset..right - fixed, 10.)
    }
}

impl RenderOnce for BoardRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let viewport = board_row_viewport(
            self.viewport_width.unwrap_or(window.viewport_size().width),
            self.presentation,
            window,
        );
        let offset = self.horizontal_offset.max(0.);
        // The opaque frozen lane must reflect the same state as the row
        // behind it, including when the pointer is over a scrolling cell.
        let item_surface = |lane: gpui_kit::Div| match self.item_selected {
            Some(true) => lane.bg(cx.theme().list_active),
            Some(false) if !self.touch => {
                lane.group_hover("board-item", |s| s.bg(cx.theme().list_hover))
            }
            _ => lane,
        };
        let viewport_right = offset + viewport;
        if compact_board_rows(self.presentation, window) {
            // Mobile bridge geometry belongs to this shared row. The name lane
            // remains frozen while the same table scroll owner reveals columns.
            // Match the table's presentation-specific content insets when
            // capping the name track against its usable viewport.
            let name_track = compact_name_track(viewport, self.name_width);
            let rail = 2.375;
            let extent = self.column_extent.unwrap_or_else(|| {
                self.cells.iter().map(|cell| cell.width(8.75)).sum::<f32>()
                    + if self.trailing.is_some() { 4.25 } else { 0. }
            });
            let width = rail + name_track + extent;
            // The scroll owner already clamps its offset to the content. A
            // second clamp here can lag that offset and slide frozen names
            // underneath the workspace rail.
            let frozen = (name_track - offset).clamp(10., name_track);
            let mut row = div()
                .relative()
                .flex()
                .items_center()
                .w_full()
                .min_w(rems(width))
                .min_h(rems(if self.touch { 2.75 } else { 2.25 }))
                .when(!self.summary, |row| {
                    row.border_b_1().border_color(cx.theme().border)
                });
            let mut cell_left = rail + name_track;
            for cell in self.cells {
                let (cell, width, left) = match cell {
                    BoardCell::Positioned(cell) => {
                        row = row.child(cell);
                        continue;
                    }
                    BoardCell::Wrapped(cell, width, left) => (cell, width, left),
                };
                let cell_width = width.unwrap_or(8.75);
                let left = left.map_or(cell_left, |left| rail + name_track + left);
                if self.column_extent.is_some()
                    || (left + cell_width > offset + rail + frozen && left < viewport_right)
                {
                    row = row.child(
                        div()
                            .absolute()
                            .left(rems(left))
                            .w(rems(cell_width))
                            .h_full()
                            .flex()
                            .items_stretch()
                            .child(cell),
                    );
                }
                cell_left += cell_width;
            }
            if let Some(trailing) = self.trailing {
                let left = self
                    .column_extent
                    .map_or(cell_left, |extent| rail + name_track + extent - 4.25);
                row = row.child(
                    div()
                        .absolute()
                        .left(rems(left))
                        .w(rems(4.25))
                        .h_full()
                        .child(trailing),
                );
            }
            let mut name = div()
                .relative()
                .left(rems(offset))
                .flex()
                .items_center()
                .min_h(rems(if self.touch { 2.75 } else { 2.25 }))
                .w(rems(rail + frozen))
                .pl(rems(self.name_indent))
                .bg(cx.theme().background)
                .map(item_surface)
                .block_mouse_except_scroll()
                .when(!self.summary, |name| {
                    name.border_r_1().border_color(cx.theme().border)
                })
                .child(
                    div()
                        .w(rems(rail))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .children(self.leading),
                )
                .child(div().flex_1().min_w_0().child(self.name));
            if self.header {
                name = name.text_sm().text_color(cx.theme().muted_foreground);
            }
            return row.child(name);
        }
        let name_width = desktop_name_track(viewport, self.name_width);
        let name = div()
            .min_w_0()
            .px_2()
            .flex()
            .items_center()
            .w(rems((name_width - self.name_indent).max(0.)))
            .flex_shrink_0()
            .when(!self.summary, |name| {
                name.border_l_1().border_color(cx.theme().border)
            })
            .child(self.name);
        let fixed_width = 3.5 + name_width;
        let extent = self.column_extent.unwrap_or_else(|| {
            self.cells.iter().map(|cell| cell.width(10.)).sum::<f32>()
                + if self.trailing.is_some() { 4.25 } else { 0. }
        });
        let width = rems(fixed_width + extent);
        let mut row = div()
            .relative()
            .flex()
            .w_full()
            .min_w(width)
            .items_stretch()
            .min_h(if self.touch { rems(2.75) } else { rems(2.25) })
            .when(!self.summary, |row| {
                row.bg(cx.theme().group_box)
                    .map(item_surface)
                    .border_b_1()
                    .border_color(cx.theme().border)
            });
        let mut cell_left = fixed_width;
        for cell in self.cells {
            let (cell, width, left) = match cell {
                BoardCell::Positioned(cell) => {
                    row = row.child(cell);
                    continue;
                }
                BoardCell::Wrapped(cell, width, left) => (cell, width, left),
            };
            let cell_width = width.unwrap_or(10.);
            let left = left.map_or(cell_left, |left| fixed_width + left);
            cell_left += cell_width;
            if self.column_extent.is_none()
                && (left + cell_width <= offset + fixed_width || left >= viewport_right)
            {
                continue;
            }
            let mut slot = div()
                .absolute()
                .left(rems(left))
                .h_full()
                .w(rems(cell_width))
                .flex_shrink_0()
                .flex()
                .border_l_1()
                .border_color(cx.theme().border)
                .child(cell);
            slot = if self.header {
                slot.items_center()
            } else {
                slot.items_stretch()
            };
            row = row.child(slot);
        }
        if self.header {
            row = row.text_sm().text_color(cx.theme().muted_foreground);
        }
        row.children(self.trailing.map(|trailing| {
            let left = self
                .column_extent
                .map_or(cell_left, |extent| fixed_width + extent - 4.25);
            div()
                .absolute()
                .left(rems(left))
                .w(rems(4.25))
                .h_full()
                .child(trailing)
        }))
        .child(
            div()
                .relative()
                .left(rems(offset))
                .w(rems(fixed_width))
                .pl(rems(self.name_indent))
                .flex_shrink_0()
                .flex()
                .bg(if self.summary {
                    cx.theme().background
                } else {
                    cx.theme().group_box
                })
                .map(item_surface)
                .block_mouse_except_scroll()
                .when(offset > 0. && !self.summary, |lane| {
                    lane.border_r_1().border_color(cx.theme().border)
                })
                .child(
                    div()
                        .w(rems(3.5))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .children(self.leading),
                )
                .child(name),
        )
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::{BoardFindDock, BoardHeader, BoardRow, BoardToolbar, BoardViewRow};
    use gpui_kit::prelude::FluentBuilder;
    use gpui_kit::{
        App, AppContext, Bounds, Context, Entity, FocusHandle, IntoElement, MouseButton,
        ParentElement, Render, Styled, Subscription, TestAppContext, Window, WindowBounds,
        WindowOptions,
        base::Disableable,
        component::{
            button::Button,
            input::{InputEvent, InputState},
        },
        div, px, size,
        test::{TestEventExt, TestWindowExt},
    };
    use std::{cell::Cell, rc::Rc};

    struct Board {
        search: Entity<InputState>,
        name_width: Option<f32>,
        added: usize,
        disabled: bool,
    }

    struct FindDock {
        search: Entity<InputState>,
        focus: FocusHandle,
        outside: FocusHandle,
        focused: bool,
        disabled: bool,
        homes: usize,
        cancellations: usize,
        _events: Vec<Subscription>,
    }

    impl Render for FindDock {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let dock = BoardFindDock::new(&self.search)
                .track_focus(&self.focus)
                .focused(self.focused)
                .disabled(self.disabled)
                .clear(
                    Button::new("dock-clear").on_click(cx.listener(|dock, _, w, cx| {
                        dock.search.update(cx, |input, cx| {
                            input.set_value("", w, cx);
                            input.focus(w, cx);
                        });
                        cx.notify();
                    })),
                )
                .cancel(
                    Button::new("dock-cancel").on_click(cx.listener(|dock, _, w, cx| {
                        dock.search
                            .update(cx, |input, cx| input.set_value("", w, cx));
                        dock.focused = false;
                        dock.cancellations += 1;
                        w.focus(&dock.outside, cx);
                        cx.notify();
                    })),
                )
                .home(
                    Button::new("dock-home").on_click(cx.listener(|dock, _, _, cx| {
                        dock.homes += 1;
                        cx.notify();
                    })),
                );
            div().flex().flex_col().child(dock).child(
                Button::new("outside")
                    .label("Board")
                    .track_focus(&self.outside),
            )
        }
    }

    #[gpui_kit::test]
    fn native_find_dock_clear_cancel_and_home(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, dock) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(420.), px(140.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |w, cx| {
                    cx.new(|cx| {
                        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Quick find"));
                        let focus = cx.focus_handle();
                        let outside = cx.focus_handle().tab_stop(true);
                        let input_events =
                            cx.subscribe(&search, |dock: &mut FindDock, _, event, cx| {
                                if matches!(event, InputEvent::Focus) {
                                    dock.focused = true;
                                    cx.notify();
                                }
                            });
                        let weak = cx.weak_entity();
                        let focus_events = w.on_focus_out(&focus, cx, move |_, _, cx| {
                            let _ = weak.update(cx, |dock, cx| {
                                dock.focused = false;
                                cx.notify();
                            });
                        });
                        FindDock {
                            search,
                            focus,
                            outside,
                            focused: false,
                            disabled: false,
                            homes: 0,
                            cancellations: 0,
                            _events: vec![input_events, focus_events],
                        }
                    })
                },
            )
            .unwrap()
        });
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.activate_window();
            w.render_frame(cx);
            w.click("dock-home", cx);
            assert_eq!(dock.read(cx).homes, 1);
            w.click("mobile-quick-find", cx);
            w.input("Ink", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(dock.read(cx).focused);
            assert!(w.find("dock-cancel").bounds().size.height >= px(44.));
            assert!(
                w.find("mobile-quick-find").bounds().right()
                    <= w.find("dock-cancel").bounds().left()
            );
            w.press("tab", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("dock-clear").focused(), Some(true));
            assert_eq!(w.find("dock-clear").label(), Some("Clear board filter"));
            assert!(w.try_find("dock-cancel").is_some());
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let cancel_position = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert!(dock.read(cx).search.read(cx).value().is_empty());
                assert_eq!(w.find("mobile-quick-find").focused(), Some(true));
                assert!(w.try_find("dock-cancel").is_some());
                w.input("Ink", cx);
                let position = w.find("dock-cancel").bounds().center();
                w.pointer_down(position, MouseButton::Left, cx);
                position
            })
            .unwrap();
        // Let the input's blur and dock focus subscription run before pointer release.
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("dock-cancel").is_some());
            w.pointer_up(cancel_position, MouseButton::Left, cx);
            assert_eq!(dock.read(cx).cancellations, 1);
            assert!(dock.read(cx).search.read(cx).value().is_empty());
            assert_eq!(w.find("outside").focused(), Some(true));
            assert!(w.try_find("dock-cancel").is_none());
            w.click("mobile-quick-find", cx);
            w.input("Sketch", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            dock.update(cx, |dock, cx| {
                dock.disabled = true;
                cx.notify();
            });
            w.render_frame(cx);
            w.click("dock-clear", cx);
            assert_eq!(dock.read(cx).search.read(cx).value().as_ref(), "Sketch");
            w.click("dock-cancel", cx);
            assert_eq!(dock.read(cx).cancellations, 2);
            assert!(dock.read(cx).search.read(cx).value().is_empty());
            w.click("dock-home", cx);
            assert_eq!(dock.read(cx).homes, 2);
        })
        .unwrap();
    }

    impl Render for Board {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(BoardHeader::new("Roadmap"))
                .child(
                    BoardToolbar::new()
                        .new_item(Button::new("new-item").disabled(self.disabled).on_click(
                            cx.listener(|board, _, _, cx| {
                                board.added += 1;
                                cx.notify();
                            }),
                        ))
                        .search(&self.search, "search")
                        .search_disabled(self.disabled),
                )
                .child(
                    BoardRow::new(Button::new("header-name").label("Item").w_full())
                        .cell(Button::new("header-status").label("Status").w_full())
                        .when_some(self.name_width, |row, width| row.name_width(width))
                        .header(),
                )
                .child(
                    BoardRow::new(Button::new("row-name").label("Review").w_full())
                        .cell(Button::new("row-status").label("Done").w_full())
                        .when_some(self.name_width, |row, width| row.name_width(width)),
                )
        }
    }

    #[gpui_kit::test]
    fn shared_board_controls_and_column_lanes(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, board) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(900.), px(500.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |w, cx| {
                    cx.new(|cx| Board {
                        search: cx.new(|cx| InputState::new(w, cx)),
                        name_width: None,
                        added: 0,
                        disabled: false,
                    })
                },
            )
            .unwrap()
        });
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let header = w.find("header-name").bounds();
            let row = w.find("row-name").bounds();
            assert_eq!(header.left(), row.left());
            assert_eq!(header.size.width, row.size.width);
            assert_eq!(
                w.find("header-status").bounds().left(),
                w.find("row-status").bounds().left()
            );
            assert!(w.find("row-status").bounds().left() > row.right());
            w.click("new-item", cx);
            assert_eq!(board.read(cx).added, 1);
            board.update(cx, |board, cx| {
                board.name_width = Some(15.);
                cx.notify();
            });
            w.render_frame(cx);
            let custom_header = w.find("header-name").bounds();
            let custom_row = w.find("row-name").bounds();
            assert_eq!(custom_header.left(), custom_row.left());
            assert_eq!(custom_header.size.width, custom_row.size.width);
            assert!(
                (header.size.width - custom_header.size.width - w.rem_size() * 7.5).abs() < px(1.)
            );
            let (fixed, _, _) = super::board_column_viewport(
                w.viewport_size().width,
                crate::UiPresentation::Desktop,
                0.,
                Some(15.),
                w,
            );
            for offset in [0., 2.75, 74.5] {
                let (lane, visible, _) = super::board_column_viewport(
                    w.rem_size() * 34.,
                    crate::UiPresentation::Desktop,
                    offset,
                    Some(50.),
                    w,
                );
                assert_eq!(lane, 20.);
                assert_eq!(visible, offset..offset + 11.125);
            }
            assert!(
                (w.find("header-status").bounds().left() - w.rem_size() * fixed).abs() <= px(1.)
            );
            assert_eq!(
                w.find("header-status").bounds().left(),
                w.find("row-status").bounds().left()
            );
            board.update(cx, |board, cx| {
                board.name_width = None;
                cx.notify();
            });
            w.render_frame(cx);
            w.click("search", cx);
            w.input("Review", cx);
            assert_eq!(board.read(cx).search.read(cx).value().as_ref(), "Review");
            board.update(cx, |board, cx| {
                board.disabled = true;
                cx.notify();
            });
            w.render_frame(cx);
            w.click("new-item", cx);
            assert_eq!(board.read(cx).added, 1);
        })
        .unwrap();
    }

    struct ViewRowHost {
        views: Rc<Cell<usize>>,
        adds: Rc<Cell<usize>>,
        can_add: bool,
    }

    impl Render for ViewRowHost {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let views = self.views.clone();
            let adds = self.adds.clone();
            div().flex().flex_col().size_full().child(
                BoardViewRow::new("Main table", crate::home::Palette::from_theme(cx))
                    .can_add(self.can_add)
                    .on_views(move |_: &mut Window, _: &mut App| {
                        views.set(views.get() + 1);
                    })
                    .on_add(move |_: &mut Window, _: &mut App| {
                        adds.set(adds.get() + 1);
                    }),
            )
        }
    }

    #[gpui_kit::test]
    fn mobile_view_row_opens_views_and_only_adds_when_editable(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let views = Rc::new(Cell::new(0));
        let adds = Rc::new(Cell::new(0));
        let counters = (views.clone(), adds.clone());
        let (window, host) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(420.), px(160.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|_| ViewRowHost {
                        views: counters.0.clone(),
                        adds: counters.1.clone(),
                        can_add: true,
                    })
                },
            )
            .unwrap()
        });
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("mobile-view-row").is_some());
            assert_eq!(w.find("mobile-view-name").label(), Some("Main table"));
            w.click("mobile-views-open", cx);
            assert_eq!(views.get(), 1);
            w.click("mobile-add-view", cx);
            assert_eq!(adds.get(), 1);
            host.update(cx, |host, cx| {
                host.can_add = false;
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.try_find("mobile-add-view").is_none());
            w.click("mobile-views-open", cx);
            assert_eq!(views.get(), 2);
        })
        .unwrap();
    }
}
