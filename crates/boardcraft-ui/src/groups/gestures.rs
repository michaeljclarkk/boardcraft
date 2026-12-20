//! Composition of stock Kit controls with the shared native/wasm drag state.
use super::columns::ColumnViewport;
use super::*;
use crate::BoardRow;
use gpui_kit::assets::IconName;
use gpui_kit::base::{ElementExt, TestTextExt};
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::component::{Sizable, WindowExt, button::ButtonVariants};
use gpui_kit::{
    AnyElement, AvailableSpace, Bounds, ContentMask, DispatchPhase, Element, ElementId, FontWeight,
    GlobalElementId, InspectorElementId, KeyDownEvent, LayoutId, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Style, TouchDragEvent, TouchPhase,
    canvas, point, px, relative, size,
};
use std::ops::Range;

#[derive(Clone, Copy)]
enum Band {
    Heading {
        group: usize,
        count: usize,
        subitems: usize,
    },
    Columns {
        group: usize,
        count: usize,
    },
    Item {
        group: usize,
        slot: usize,
        ordinal: usize,
        item: Option<Uuid>,
        editing: bool,
        subitem: bool,
        top_edge: bool,
    },
    SubitemHeader {
        group: usize,
        parent: Uuid,
    },
    AddSubitem {
        group: usize,
        parent: Uuid,
    },
    Add {
        group: usize,
        top_edge: bool,
    },
    Notice(usize),
    Summary(usize),
    /// The space between groups.
    Gap,
    /// An inset gap inside an expanded parent's subitem block. The thin tree
    /// trunk continues through it even when the parent has no subitems.
    SubitemGap {
        group: usize,
    },
}

struct GroupBands {
    group: usize,
    top: Pixels,
    bottom: Pixels,
    heading: Option<usize>,
    columns: Option<usize>,
}

struct BandSlot {
    band: Band,
    top: Pixels,
    height: Pixels,
}

impl BandSlot {
    fn bottom(&self) -> Pixels {
        self.top + self.height
    }
}

#[derive(Default)]
struct BoardBands {
    bands: Vec<BandSlot>,
    groups: Vec<GroupBands>,
    focused: Vec<usize>,
    height: Pixels,
}

impl BoardBands {
    fn push(&mut self, band: Band, height: Pixels) {
        self.bands.push(BandSlot {
            band,
            top: self.height,
            height,
        });
        self.height += height;
    }

    fn visible_range(&self, top: Pixels, bottom: Pixels) -> Range<usize> {
        let start = self.bands.partition_point(|slot| slot.bottom() <= top);
        let end = self.bands.partition_point(|slot| slot.bottom() <= bottom);
        // `end` is the band crossing the trailing edge; it paints the clipped
        // remainder. The next band is fully outside the viewport, and observing
        // its item would request a page the user cannot see.
        start..(end + 1).min(self.bands.len())
    }
}

/// The board's scroll surface supplies the resolved clip for both axes.
struct GroupViewport {
    table: Entity<Table>,
    plan: BoardBands,
    width: Pixels,
}

struct GroupFrame {
    clip: Bounds<Pixels>,
    body_clip: Bounds<Pixels>,
    body: Option<AnyElement>,
    focused: Vec<AnyElement>,
    headers: Vec<(AnyElement, Bounds<Pixels>)>,
    preview: Option<AnyElement>,
    group_drag: Rc<RefCell<HeadingDrag>>,
    row_drags: Vec<Rc<RefCell<HeadingDrag>>>,
}

impl GroupViewport {
    fn pinned_headers(&self, viewport_top: Pixels) -> [Option<(usize, Pixels)>; 2] {
        let next = self
            .plan
            .groups
            .partition_point(|group| group.bottom <= viewport_top);
        let Some(group) = self
            .plan
            .groups
            .get(next)
            .filter(|group| group.top < viewport_top)
        else {
            return [None, None];
        };
        let mut natural = group.top;
        let mut sticky = viewport_top;
        [group.heading, group.columns].map(|index| {
            let index = index?;
            let height = self.plan.bands[index].height;
            let origin = sticky.min(group.bottom - height);
            let pinned = (origin > natural).then_some((index, origin));
            natural += height;
            sticky += height;
            pinned
        })
    }
}

impl Element for GroupViewport {
    type RequestLayoutState = ();
    type PrepaintState = GroupFrame;

    fn id(&self) -> Option<ElementId> {
        Some("group-viewport".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let layout = window.request_layout(
            Style {
                size: size(relative(1.).into(), self.plan.height.into()),
                min_size: size(self.width.into(), self.plan.height.into()),
                flex_shrink: 0.,
                ..Style::default()
            },
            None,
            cx,
        );
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let viewport = window.content_mask().bounds;
        // The scroll owner includes the workspace gutter. Keep both drawing
        // and hit testing inside the stationary group rail as rows pan.
        let (inset, _) =
            crate::board_chrome::board_content_insets(self.table.read(cx).presentation);
        let mut clip = bounds.intersect(&viewport);
        let left = (viewport.left() + window.rem_size() * inset)
            .min(clip.right())
            .max(clip.left());
        clip.size.width = (clip.right() - left).max(px(0.));
        clip.origin.x = left;
        let (group_drag, row_drags, tracks, offset) = self.table.read_with(cx, |table, cx| {
            let offset = table.horizontal_offset(window);
            let tracks = table.column_viewport(viewport.size.width, offset, window, cx);
            let mut geometry = table.drag.borrow_mut();
            geometry.clear_layout();
            geometry.set_viewport(clip);
            for bands in &self.plan.groups {
                let group = &table.presented_groups()[bands.group];
                if let Some(section) = geometry.section_mut(group.id()) {
                    let origin = point(bounds.left(), bounds.top() + bands.top);
                    if let Some(index) = bands.heading {
                        section.set_heading(Bounds::new(
                            origin,
                            size(bounds.size.width, self.plan.bands[index].height),
                        ));
                    }
                    section.set_section(Bounds::new(
                        origin,
                        size(bounds.size.width, bands.bottom - bands.top),
                    ));
                }
            }
            let row_drags = table.row_drags.values().cloned().collect::<Vec<_>>();
            for drag in &row_drags {
                drag.borrow_mut().clear_layout();
            }
            (table.drag.clone(), row_drags, tracks, offset)
        });
        // Checking for outstanding writes scans retained editors. All rows in
        // this frame share the same drag permission.
        let drag_enabled = self.table.read(cx).row_drag_enabled(cx);
        let mut body_clip = clip;
        let mut headers = Vec::new();
        if clip.size.width > px(0.) && clip.size.height > px(0.) {
            for (index, y) in self
                .pinned_headers(clip.top() - bounds.top())
                .into_iter()
                .flatten()
            {
                let top = bounds.top() + y;
                let slot = &self.plan.bands[index];
                let height = slot.height;
                let mut header = self.table.update(cx, |table, cx| {
                    table.render_band(
                        slot.band,
                        height,
                        viewport.size.width,
                        offset,
                        &tracks,
                        drag_enabled,
                        cx,
                    )
                });
                // Keep the same identity and tab order as the natural list slots.
                // Clip the lower band and body so covered controls receive no hits.
                window.with_element_namespace("visible-bands", |window| {
                    window.with_content_mask(Some(ContentMask { bounds: body_clip }), |window| {
                        header.prepaint_as_root(
                            point(bounds.left(), top),
                            size(
                                AvailableSpace::Definite(bounds.size.width),
                                AvailableSpace::Definite(height),
                            ),
                            window,
                            cx,
                        );
                    });
                });
                headers.push((header, body_clip));
                body_clip = Bounds::from_corners(
                    point(
                        clip.left(),
                        (top + height).clamp(body_clip.top(), clip.bottom()),
                    ),
                    clip.bottom_right(),
                );
            }
        }
        for drag in &row_drags {
            drag.borrow_mut().set_viewport(body_clip);
        }

        let visible = if body_clip.size.height > px(0.) && body_clip.size.width > px(0.) {
            self.plan.visible_range(
                body_clip.top() - bounds.top(),
                body_clip.bottom() - bounds.top(),
            )
        } else {
            0..0
        };
        let bands = &self.plan.bands[visible.clone()];
        let body = bands.first().zip(bands.last()).map(|(first, last)| {
            let height = last.bottom() - first.top;
            // Each band has a definite height, so all visible rows can share one layout.
            let mut body = self.table.update(cx, |table, cx| {
                table.observe_visible_ordinals(
                    bands.iter().filter_map(|slot| match slot.band {
                        Band::Item { ordinal, .. } => Some(ordinal),
                        _ => None,
                    }),
                    window,
                    cx,
                );
                div()
                    .id("visible-bands")
                    .flex()
                    .flex_col()
                    .w(bounds.size.width)
                    .h(height)
                    .children(bands.iter().map(|slot| {
                        table.render_band(
                            slot.band,
                            slot.height,
                            viewport.size.width,
                            offset,
                            &tracks,
                            drag_enabled,
                            cx,
                        )
                    }))
                    .into_any_element()
            });
            window.with_content_mask(Some(ContentMask { bounds: body_clip }), |window| {
                body.prepaint_as_root(
                    point(bounds.left(), bounds.top() + first.top),
                    size(
                        AvailableSpace::Definite(bounds.size.width),
                        AvailableSpace::Definite(height),
                    ),
                    window,
                    cx,
                );
            });
            body
        });

        // A clipped editor stays in the dispatch tree while it owns focus.
        let mut focused = Vec::new();
        for &index in &self.plan.focused {
            if visible.contains(&index) {
                continue;
            }
            let slot = &self.plan.bands[index];
            let height = slot.height;
            let mut band = self.table.update(cx, |table, cx| {
                table.render_band(
                    slot.band,
                    height,
                    viewport.size.width,
                    offset,
                    &tracks,
                    drag_enabled,
                    cx,
                )
            });
            window.with_element_namespace("visible-bands", |window| {
                window.with_content_mask(Some(ContentMask { bounds: body_clip }), |window| {
                    band.prepaint_as_root(
                        point(bounds.left(), bounds.top() + slot.top),
                        size(
                            AvailableSpace::Definite(bounds.size.width),
                            AvailableSpace::Definite(height),
                        ),
                        window,
                        cx,
                    );
                });
            });
            focused.push(band);
        }

        let preview = self
            .table
            .read_with(cx, |table, cx| {
                let drag = table.drag.borrow();
                if let Some(id) = drag.moving_id() {
                    let group = table
                        .presented_groups()
                        .iter()
                        .find(|group| group.id() == id)?;
                    return Some((drag.pointer()?, format!("Moving {}", group.name()), false));
                }
                table.row_drags.values().find_map(|drag| {
                    let drag = drag.borrow();
                    let item = drag.moving_id()?.parse::<Uuid>().ok()?;
                    Some((drag.pointer()?, table.item_title(item, cx)?, true))
                })
            })
            .map(|(pointer, title, row)| {
                let theme = cx.theme();
                let mut preview = div()
                    .px_2()
                    .bg(theme.popover)
                    .when(row, |preview| {
                        preview
                            .min_w(gpui_kit::rems(11.25))
                            .max_w(gpui_kit::rems(26.25))
                            .px_4()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(theme.info)
                            .shadow_md()
                    })
                    .child(div().truncate().child(title))
                    .into_any_element();
                let origin = if row {
                    pointer + point(px(14.), px(12.))
                } else {
                    pointer
                };
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                    preview.prepaint_as_root(
                        origin,
                        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                        window,
                        cx,
                    );
                });
                preview
            });
        GroupFrame {
            clip,
            body_clip,
            body,
            focused,
            headers,
            preview,
            group_drag,
            row_drags,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        frame: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_element_namespace("visible-bands", |window| {
            for (header, clip) in &mut frame.headers {
                window.with_content_mask(Some(ContentMask { bounds: *clip }), |window| {
                    header.paint(window, cx);
                });
            }
        });
        window.with_content_mask(
            Some(ContentMask {
                bounds: frame.body_clip,
            }),
            |window| {
                if let Some(body) = &mut frame.body {
                    body.paint(window, cx);
                }
                window.with_element_namespace("visible-bands", |window| {
                    for band in &mut frame.focused {
                        band.paint(window, cx);
                    }
                });
                for drag in &frame.row_drags {
                    if let Some(mut marker) = drag.borrow().marker() {
                        marker.origin.y -= px(1.);
                        marker.size.height = px(3.);
                        window.paint_quad(gpui_kit::fill(marker, cx.theme().info));
                    }
                }
            },
        );
        window.with_content_mask(Some(ContentMask { bounds: frame.clip }), |window| {
            if let Some(preview) = &mut frame.preview {
                preview.paint(window, cx);
            }
            if let Some(marker) = frame.group_drag.borrow().marker() {
                window.paint_quad(gpui_kit::fill(marker, cx.theme().info));
            }
        });
    }
}

fn group_colour(colour: &str, cx: &App) -> gpui_kit::Hsla {
    colour
        .strip_prefix('#')
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .map(|rgb| gpui_kit::rgb(rgb).into())
        .unwrap_or(cx.theme().foreground)
}

fn selection_cell() -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .justify_end()
        .pr_2()
        .w(gpui_kit::rems(3.5))
        .flex_shrink_0()
}

impl Table {
    pub(super) fn is_filtering(&self) -> bool {
        if let Some(settings) = self
            .accepted_table_query
            .as_ref()
            .and_then(|query| query.settings.as_ref())
            .or_else(|| {
                self.read
                    .saved_view()
                    .and_then(|saved| saved.settings.as_ref())
            })
        {
            return !settings.search.is_empty()
                || !settings.filters.is_empty()
                || settings.filter_group.is_some()
                || !settings.group_ids.is_empty();
        }
        !self.result_search.is_empty() || self.view_filters != ViewFilters::default()
    }

    fn group_visible_ids(&self, index: usize, cx: &App) -> Vec<Uuid> {
        self.presented_groups()[index]
            .items()
            .iter()
            .filter(|item| {
                self.read.is_structure() || !self.is_filtering() || self.matches_search(item.id, cx)
            })
            .map(|item| item.id)
            .collect()
    }

    /// The accepted parent of a loaded row, if it is a subitem.
    fn parent_item(&self, item: Uuid, cx: &App) -> Option<Uuid> {
        self.rows
            .get(&item)
            .and_then(|row| row.read(cx).parent_item_id())
    }

    fn group_heading_counts(
        &self,
        index: usize,
        filtered: Option<&Vec<Uuid>>,
        cx: &App,
    ) -> (usize, usize) {
        let g = &self.presented_groups()[index];
        if let Some(filtered) = filtered {
            return filtered.iter().fold((0, 0), |(roots, subitems), id| {
                if self.parent_item(*id, cx).is_some() {
                    (roots, subitems + 1)
                } else {
                    (roots + 1, subitems)
                }
            });
        }
        if self.read.is_structure() {
            (g.root_count(), g.subitem_count())
        } else {
            (
                g.items()
                    .iter()
                    .filter(|item| item.parent_item_id.is_none())
                    .count(),
                g.items()
                    .iter()
                    .filter(|item| item.parent_item_id.is_some())
                    .count(),
            )
        }
    }

    fn select_visible_group(
        &mut self,
        group: &str,
        checked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self
            .presented_groups()
            .iter()
            .position(|read| read.id() == group)
        {
            self.select_group(group, self.group_visible_ids(index, cx), checked, w, cx);
        }
    }

    fn board_bands(&self, w: &Window, cx: &App) -> BoardBands {
        let mut board = BoardBands::default();
        let name_only = self.read.is_name_only();
        let touch = self.presentation.is_touch();
        let rem = w.rem_size();
        let row_height =
            rem * if touch { 2.75 } else { 2.25 } + if touch { px(1.) } else { px(0.) };
        let heading_height = rem * if touch { 2.75 } else { 2.375 };
        let columns_height = row_height + if touch { px(1.) } else { px(0.) };
        let local_filter = !self.read.is_structure() && self.is_filtering();
        let show_headings = !name_only && !self.table_is_flat(cx);
        let summary = self.has_column_summary();
        let focused: std::collections::HashSet<_> = self
            .rows
            .iter()
            .filter(|(_, row)| row.read(cx).is_editing())
            .map(|(item, _)| *item)
            .chain(
                self.columns
                    .text
                    .iter()
                    .filter(|(_, cell)| cell.read(cx).is_editing())
                    .map(|((_, item), _)| *item),
            )
            .chain(self.status.editing_items())
            .chain(self.mirror_slot(cx).map(|(_, item)| item))
            .collect();
        let mut ordinal = 0;
        for (group, g) in self.presented_groups().iter().enumerate() {
            let start = ordinal;
            ordinal += g.item_count();
            if !self.view_filters.group_ids.is_empty()
                && !self.view_filters.group_ids.iter().any(|id| id == g.id())
            {
                continue;
            }
            if !board.bands.is_empty() {
                board.push(Band::Gap, rem * if touch { 1.5 } else { 1.625 });
            }
            let top = board.height;
            let filtered = local_filter.then(|| self.group_visible_ids(group, cx));
            let count = filtered.as_ref().map_or(g.item_count(), Vec::len);
            let (root_count, subitem_count) =
                self.group_heading_counts(group, filtered.as_ref(), cx);
            let heading = show_headings.then(|| {
                let index = board.bands.len();
                board.push(
                    Band::Heading {
                        group,
                        count: root_count,
                        subitems: subitem_count,
                    },
                    heading_height,
                );
                index
            });
            let columns = (name_only || !self.folded(g.id(), g.is_collapsed())).then(|| {
                let index = board.bands.len();
                board.push(Band::Columns { group, count }, columns_height);
                let top_gap = rem * if touch { 0.75 } else { 1.0 };
                let bottom_gap = rem * if touch { 1.25 } else { 1.875 };
                let mut open_block: Option<Uuid> = None;
                for slot in 0..count {
                    let item = if self.read.is_structure() {
                        self.loaded_item(start + slot)
                    } else if let Some(filtered) = &filtered {
                        filtered.get(slot).copied()
                    } else {
                        g.items().get(slot).map(|item| item.id)
                    };
                    // Reserve the final row positions before cells arrive.
                    // Collapsed children occupy no height, even on a cold jump.
                    let parent = match item {
                        Some(id) => self.parent_item(id, cx),
                        None if self.read.is_structure() => self.read.preview_parent(start + slot),
                        None => None,
                    };
                    let top_edge = parent.is_none() && open_block.is_some();
                    if let Some(parent) = parent {
                        if !self.subitem_open.contains(&parent) {
                            continue;
                        }
                        if open_block != Some(parent) {
                            if let Some(previous) = open_block.take() {
                                board.push(
                                    Band::AddSubitem {
                                        group,
                                        parent: previous,
                                    },
                                    row_height,
                                );
                                board.push(Band::SubitemGap { group }, bottom_gap);
                            }
                            board.push(Band::SubitemHeader { group, parent }, row_height);
                            open_block = Some(parent);
                        }
                    } else {
                        if let Some(previous) = open_block.take() {
                            board.push(
                                Band::AddSubitem {
                                    group,
                                    parent: previous,
                                },
                                row_height,
                            );
                            board.push(Band::SubitemGap { group }, bottom_gap);
                        }
                    }
                    let editing = item.is_some_and(|item| focused.contains(&item));
                    if editing {
                        board.focused.push(board.bands.len());
                    }
                    board.push(
                        Band::Item {
                            group,
                            slot,
                            ordinal: start + slot,
                            item,
                            editing,
                            subitem: parent.is_some(),
                            top_edge,
                        },
                        row_height,
                    );
                    if parent.is_none()
                        && let Some(item) = item
                        && self.subitem_open.contains(&item)
                    {
                        board.push(Band::SubitemGap { group }, top_gap);
                        board.push(
                            Band::SubitemHeader {
                                group,
                                parent: item,
                            },
                            row_height,
                        );
                        open_block = Some(item);
                    }
                }
                let add_top_edge = open_block.is_some();
                if let Some(previous) = open_block.take() {
                    board.push(
                        Band::AddSubitem {
                            group,
                            parent: previous,
                        },
                        row_height,
                    );
                    board.push(Band::SubitemGap { group }, bottom_gap);
                }
                if let Some(entry) = self
                    .table_entry_group(g.id())
                    .and_then(|id| self.entries.get(&id))
                {
                    if entry.input.read(cx).focus_handle(cx).is_focused(w) {
                        board.focused.push(board.bands.len());
                    }
                    board.push(
                        Band::Add {
                            group,
                            top_edge: add_top_edge,
                        },
                        row_height,
                    );
                    if !entry.notice.is_empty() {
                        board.push(Band::Notice(group), row_height);
                    }
                }
                if summary {
                    board.push(Band::Summary(group), row_height);
                }
                index
            });
            board.groups.push(GroupBands {
                group,
                top,
                bottom: board.height,
                heading,
                columns,
            });
        }
        board
    }

    #[cfg(test)]
    pub(crate) fn row_window_position(&self, ordinal: usize) -> (Option<Uuid>, Pixels) {
        (self.loaded_item(ordinal), self.scroll.offset().y)
    }

    pub(super) fn render_groups(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let plan = self.board_bands(window, cx);
        let tracks = self.column_viewport(
            self.board_viewport.unwrap_or(window.viewport_size().width),
            0.,
            window,
            cx,
        );
        let viewport = GroupViewport {
            table: cx.entity(),
            plan,
            width: window.rem_size() * tracks.total_width(),
        };
        div()
            .id("physical-groups")
            .role(Role::Table)
            .aria_label(self.board_name.clone())
            .relative()
            .flex()
            .flex_col()
            .min_w(viewport.width)
            .child(viewport)
            .child(self.drag_events(cx))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn group_grid(
        &self,
        group: usize,
        offset: f32,
        height: Pixels,
        rail: bool,
        muted: bool,
        rail_top: bool,
        child: impl IntoElement,
        cx: &App,
    ) -> gpui_kit::Div {
        let name_only = self.read.is_name_only();
        let mut grid = div().w_full().h(height).flex_none().relative();
        if name_only {
            grid = grid.child(child);
        } else {
            // The 6px rail is a sibling of the content, never padding on the
            // grid itself: the tree gutter and connector use the same origin.
            grid = grid.child(
                div()
                    .w_full()
                    .h_full()
                    .pl(gpui_kit::rems(0.375))
                    .child(child),
            );
            if rail {
                let colour = group_colour(self.presented_groups()[group].colour(), cx);
                let mut strip = div()
                    .absolute()
                    .left(gpui_kit::rems(offset))
                    .top_0()
                    .bottom_0()
                    .w(gpui_kit::rems(0.375))
                    .bg(if muted { colour.opacity(0.5) } else { colour });
                if rail_top {
                    strip = strip.rounded_tl(gpui_kit::rems(0.375));
                }
                grid = grid.child(strip);
            }
        }
        grid
    }

    /// The open subitem block's frozen 32px gutter and 6px inner rail. The
    /// gutter carries the thin group trunk at x=2px; the rail is the group
    /// colour mixed 55% into the surface, matching the shared tree.
    fn tree_chrome(
        &self,
        group: usize,
        offset: f32,
        rail_id: Option<Uuid>,
        trunk: bool,
        cx: &App,
    ) -> Option<gpui_kit::Div> {
        if self.read.is_name_only() {
            return None;
        }
        let hue = group_colour(self.presented_groups()[group].colour(), cx);
        let surface = cx.theme().background;
        let rail = div()
            .absolute()
            .left(gpui_kit::rems(offset + 2.))
            .top_0()
            .bottom_0()
            .w(gpui_kit::rems(0.375))
            .bg(surface.blend(hue.opacity(0.55)));
        let rail: AnyElement = match rail_id {
            Some(parent) => rail
                .id(key(format!("subitem-rail-{parent}")))
                .test_support()
                .into_any_element(),
            None => rail.into_any_element(),
        };
        let mut chrome = div()
            .absolute()
            .left_0()
            .top_0()
            .right_0()
            .bottom_0()
            .child(rail);
        if trunk {
            chrome = chrome.child(
                div()
                    .absolute()
                    .left(gpui_kit::rems(offset))
                    .top_0()
                    .bottom_0()
                    .w(gpui_kit::rems(2.))
                    .bg(surface)
                    .child(
                        div()
                            .absolute()
                            .left(px(2.))
                            .top_0()
                            .bottom_0()
                            .w(px(1.))
                            .bg(hue),
                    ),
            );
        }
        Some(chrome)
    }

    /// The frozen 32 px gutter's 1 px trunk without the inner rail. Expanded
    /// blocks use the full tree chrome; the gap above and below continues only
    /// this trunk so it joins the parent row and the next row.
    fn tree_trunk(&self, group: usize, offset: f32, cx: &App) -> Option<AnyElement> {
        if self.read.is_name_only() {
            return None;
        }
        let hue = group_colour(self.presented_groups()[group].colour(), cx);
        let surface = cx.theme().background;
        Some(
            div()
                .absolute()
                .left_0()
                .top_0()
                .right_0()
                .bottom_0()
                .child(
                    div()
                        .absolute()
                        .left(gpui_kit::rems(offset))
                        .top_0()
                        .bottom_0()
                        .w(gpui_kit::rems(2.))
                        .bg(surface)
                        .child(
                            div()
                                .absolute()
                                .left(px(2.))
                                .top_0()
                                .bottom_0()
                                .w(px(1.))
                                .bg(hue),
                        ),
                )
                .into_any_element(),
        )
    }

    /// A subitem row's elbow from the trunk to the inner rail. The add row
    /// reuses it at 20% opacity.
    fn tree_connector(
        &self,
        group: usize,
        offset: f32,
        id: SharedString,
        opacity: f32,
        cx: &App,
    ) -> impl IntoElement {
        let hue = group_colour(self.presented_groups()[group].colour(), cx);
        div()
            .id(id)
            .test_support()
            .absolute()
            .left(gpui_kit::rems(offset + 0.125))
            .top_0()
            .w(gpui_kit::rems(1.875))
            .h(gpui_kit::rems(1.125))
            .border_l_1()
            .border_b_1()
            .border_color(hue)
            .rounded_bl(gpui_kit::rems(0.5))
            .opacity(opacity)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_band(
        &self,
        band: Band,
        height: Pixels,
        width: Pixels,
        offset: f32,
        tracks: &ColumnViewport,
        drag_enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match band {
            Band::Heading {
                group,
                count,
                subitems,
            } => self.render_group_heading(group, count, subitems, offset, height, cx),
            Band::Columns { group, count } => {
                self.render_group_columns(group, count, height, width, offset, tracks, cx)
            }
            Band::Item {
                group,
                slot,
                ordinal,
                item,
                editing,
                subitem,
                top_edge,
            } => {
                let id = self.presented_groups()[group].id();
                let row = if let Some((item, drag)) = item.zip(self.row_drags.get(id)) {
                    self.render_item_row(
                        item,
                        drag,
                        height,
                        width,
                        offset,
                        tracks,
                        editing,
                        subitem,
                        drag_enabled,
                        cx,
                    )
                } else {
                    self.render_loading_row(id, slot, ordinal, height, width, offset, tracks, cx)
                };
                let mut grid =
                    self.group_grid(group, offset, height, !subitem, false, false, row, cx);
                if top_edge {
                    grid = grid.child(
                        div()
                            .id(key(match item {
                                Some(item) => format!("root-item-top-border-{item}"),
                                None => format!("root-item-top-border-loading-{id}-{slot}"),
                            }))
                            .test_support()
                            .absolute()
                            .top_0()
                            .left(gpui_kit::rems(if self.read.is_name_only() {
                                0.
                            } else {
                                offset + 0.375
                            }))
                            .right_0()
                            .h(px(1.))
                            .border_t_1()
                            .border_color(cx.theme().border),
                    );
                }
                if subitem && let Some(item) = item {
                    if let Some(chrome) = self.tree_chrome(group, offset, None, true, cx) {
                        grid = grid.child(chrome);
                    }
                    grid = grid.child(self.tree_connector(
                        group,
                        offset,
                        key(format!("tree-connector-{item}")),
                        1.,
                        cx,
                    ));
                }
                grid.into_any_element()
            }
            Band::SubitemHeader { group, parent } => {
                self.render_subitem_columns(group, parent, height, width, offset, tracks, cx)
            }
            Band::AddSubitem { group, parent } => {
                self.render_add_subitem_row(group, parent, height, width, offset, tracks, cx)
            }
            Band::Add { group, top_edge } => {
                self.render_add_row(group, height, width, offset, tracks, top_edge, cx)
            }
            Band::Notice(group) => {
                let id = self.presented_groups()[group].id().to_owned();
                let entry = &self.entries[&id];
                self.group_grid(
                    group,
                    offset,
                    height,
                    true,
                    true,
                    false,
                    div()
                        .id(key(format!("add-notice-{id}")))
                        .relative()
                        .left(gpui_kit::rems(offset))
                        .w(width)
                        .h_full()
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child(div().min_w_0().child(status(entry.notice)))
                        .when(entry.retry, |row| {
                            row.child(
                                Button::new(key(format!("retry-create-{id}")))
                                    .small()
                                    .ghost()
                                    .label("Retry")
                                    .flex_shrink_0()
                                    .disabled(
                                        self.pending || self.host_busy || !self.read.is_editable(),
                                    )
                                    .on_click(
                                        cx.listener(move |t, _, w, cx| t.retry_create(&id, w, cx)),
                                    ),
                            )
                        }),
                    cx,
                )
                .into_any_element()
            }
            Band::Summary(group) => {
                let id = self.presented_groups()[group].id();
                let summary = self.column_summary(id, offset, width, tracks, cx);
                let body = div().w_full().h_full().flex().children(summary);
                self.group_grid(group, offset, height, true, true, false, body, cx)
                    .into_any_element()
            }
            Band::SubitemGap { group } => {
                let mut gap = div().h(height).w_full().flex_none().relative();
                if let Some(trunk) = self.tree_trunk(group, offset, cx) {
                    gap = gap.child(trunk);
                }
                gap.into_any_element()
            }
            Band::Gap => div().h(height).w_full().flex_none().into_any_element(),
        }
    }

    fn render_group_heading(
        &self,
        ix: usize,
        count: usize,
        subitems: usize,
        horizontal_offset: f32,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let g = &self.presented_groups()[ix];
        let id = g.id().to_owned();
        let name = g.name().to_owned();
        let hue = group_colour(g.colour(), cx);
        let collapsed = self.folded(g.id(), g.is_collapsed());
        let derived = self.table_is_derived(cx);
        let touch = self.presentation.is_touch();
        let mut header = div()
            .flex()
            .size_full()
            .items_center()
            .gap_1()
            .pl(gpui_kit::rems(0.375));
        let geometry = self.drag.clone();
        let gid = id.clone();
        header = header.on_prepaint(move |bounds, _, _| {
            if let Some(s) = geometry.borrow_mut().section_mut(&gid) {
                s.set_heading(bounds);
            }
        });
        let fold_id = id.clone();
        header =
            header.child(
                Button::new(key(format!("fold-{id}")))
                    .small()
                    .ghost()
                    .icon(if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .when(touch, |button| {
                        button
                            .large()
                            .min_h(gpui_kit::rems(2.75))
                            .min_w(gpui_kit::rems(2.75))
                    })
                    .accessibility_label(format!("Toggle {name}"))
                    .accessibility_id(id.clone())
                    .aria_expanded(!collapsed)
                    .disabled(self.busy())
                    .on_click(cx.listener(move |t, _, w, cx| {
                        t.fold(vec![fold_id.clone()], !collapsed, w, cx)
                    })),
            );
        let geometry = self.drag.clone();
        let gid = id.clone();
        let edit_id = id.clone();
        header = header.child(
            div()
                .on_prepaint(move |bounds, _, _| {
                    if let Some(s) = geometry.borrow_mut().section_mut(&gid) {
                        s.set_name(bounds);
                    }
                })
                .child(
                    Button::new(key(format!("heading-{id}")))
                        .small()
                        .ghost()
                        .accessibility_label(name.clone())
                        .child(div().text_lg().text_color(hue).child(name.clone()))
                        .accessibility_id(format!("heading-{id}"))
                        .disabled(self.busy() || !self.read.is_manageable() || derived)
                        .on_click(cx.listener(move |t, e: &gpui_kit::ClickEvent, w, cx| {
                            if e.click_count() == 2 || e.is_keyboard() {
                                t.open_editor(Kind::Group(Some(edit_id.clone())), w, cx);
                            }
                        })),
                ),
        );
        let mut count_label = match count {
            0 => "No Items".to_owned(),
            1 => "1 item".to_owned(),
            n => format!("{n} items"),
        };
        if subitems > 0 {
            count_label.push_str(&format!(" / {subitems} subitems"));
        }
        header = header.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(count_label),
        );
        let weak = cx.weak_entity();
        let menu_id = id.clone();
        let manageable = self.read.is_manageable();
        let busy = self.busy();
        let last = ix + 1 == self.presented_groups().len();
        header = header.child(
            Button::new(key(format!("group-menu-{id}")))
                .small()
                .ghost()
                .accessibility_label(format!("Group menu for {name}"))
                .icon(IconName::Ellipsis)
                .when(touch, |button| {
                    button
                        .large()
                        .min_h(gpui_kit::rems(2.75))
                        .min_w(gpui_kit::rems(2.75))
                })
                .accessibility_id(id.clone())
                .disabled(busy)
                .dropdown_menu(move |menu, _, _| {
                    let mut menu = menu;
                    for all in [false, true] {
                        let weak = weak.clone();
                        let id = menu_id.clone();
                        let label = match (collapsed, all) {
                            (true, false) => "Expand group",
                            (true, true) => "Expand all groups",
                            (false, false) => "Collapse group",
                            (false, true) => "Collapse all groups",
                        };
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                            let _ = weak.update(cx, |t, cx| {
                                let ids = if all {
                                    t.presented_groups()
                                        .iter()
                                        .map(|g| g.id().to_owned())
                                        .collect()
                                } else {
                                    vec![id.clone()]
                                };
                                t.fold(ids, !collapsed, w, cx);
                            });
                        }));
                    }
                    let select = weak.clone();
                    let selection_group = menu_id.clone();
                    menu = menu.item(
                        PopupMenuItem::new("Select all items in group")
                            .disabled(count == 0)
                            .on_click(move |_, w, cx| {
                                let _ = select.update(cx, |t, cx| {
                                    t.select_visible_group(&selection_group, true, w, cx)
                                });
                            }),
                    );
                    if derived {
                        return menu;
                    }
                    for label in ["Rename group", "Change group colour"] {
                        let weak = weak.clone();
                        let id = menu_id.clone();
                        menu = menu.item(PopupMenuItem::new(label).disabled(!manageable).on_click(
                            move |_, w, cx| {
                                let _ = weak.update(cx, |t, cx| {
                                    t.open_editor(Kind::Group(Some(id.clone())), w, cx)
                                });
                            },
                        ));
                    }
                    for (label, delta, enabled) in
                        [("Move group up", -1, ix > 0), ("Move group down", 1, !last)]
                    {
                        let weak = weak.clone();
                        let id = menu_id.clone();
                        menu = menu.item(
                            PopupMenuItem::new(label)
                                .disabled(!manageable || !enabled)
                                .on_click(move |_, w, cx| {
                                    let _ =
                                        weak.update(cx, |t, cx| t.group_order(&id, delta, w, cx));
                                }),
                        );
                    }
                    let archive_weak = weak.clone();
                    let id = menu_id.clone();
                    menu = menu.item(
                        PopupMenuItem::new("Archive group")
                            .disabled(!manageable)
                            .on_click(move |_, w, cx| {
                                let _ = archive_weak.update(cx, |t, cx| {
                                    t.submit(
                                        TableCommand::Group {
                                            id: id.clone(),
                                            board_revision: t.read.revision(),
                                            restore: false,
                                            delete: false,
                                            move_items_to_group_id: None,
                                        },
                                        None,
                                        w,
                                        cx,
                                    )
                                });
                            }),
                    );
                    let delete_weak = weak.clone();
                    let id = menu_id.clone();
                    let label_id = id.clone();
                    menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            div()
                                .id(key(format!("delete-group-{label_id}")))
                                .role(Role::MenuItem)
                                .aria_label("Delete group")
                                .test_support()
                                .text_color(cx.theme().danger)
                                .child("Delete group")
                        })
                        .disabled(!manageable)
                        .on_click(move |_, w, cx| {
                            let _ = delete_weak.update(cx, |t, cx| {
                                t.open_editor(Kind::DeleteGroup(id.clone()), w, cx)
                            });
                        }),
                    )
                }),
        );

        div()
            .id(key(format!("section-{id}")))
            .role(Role::Group)
            .aria_label(name)
            .test_support()
            .w_full()
            .h(height)
            .flex_none()
            .bg(cx.theme().background)
            .block_mouse_except_scroll()
            .relative()
            .left(gpui_kit::rems(horizontal_offset))
            .child(header)
            .into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn render_group_columns(
        &self,
        ix: usize,
        count: usize,
        height: Pixels,
        width: Pixels,
        horizontal_offset: f32,
        tracks: &ColumnViewport,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let g = &self.presented_groups()[ix];
        let id = g.id().to_owned();
        let name = g.name().to_owned();
        let name_only = self.read.is_name_only();
        let (selected, selectable) = self.selection_groups.get(&id).map_or_else(
            || {
                let selected = if self.selection.is_empty() {
                    0
                } else {
                    g.items()
                        .iter()
                        .filter(|item| self.selection.contains(&item.id))
                        .count()
                };
                (selected, count)
            },
            |members| {
                let selected = self
                    .selection
                    .iter()
                    .filter(|id| members.contains(id))
                    .count();
                (selected, members.len())
            },
        );
        let group = id.clone();
        self.group_grid(
            ix,
            horizontal_offset,
            height,
            true,
            false,
            true,
            div()
                .id(key(format!("columns-{id}")))
                .role(Role::Row)
                .test_support()
                .size_full()
                .relative()
                .bg(cx.theme().group_box)
                .block_mouse_except_scroll()
                .border_r_1()
                .border_color(cx.theme().border)
                .child(
                    BoardRow::new(
                        div()
                            .id(key(format!("name-header-{id}")))
                            .role(Role::ColumnHeader)
                            .test_support()
                            .flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .children(self.table_sort_controls(&id, "$name", "Item", cx))
                            .children(self.name_resize_handle(&id, cx))
                            .child("Item"),
                    )
                    .header()
                    .presentation(self.presentation)
                    .viewport_width(width)
                    .horizontal_offset(horizontal_offset)
                    .when(!name_only, |row| self.column_headers(row, &id, tracks, cx))
                    .when(!name_only, |row| {
                        row.leading(
                            selection_cell()
                                .id(key(format!("selection-header-{id}")))
                                .role(Role::ColumnHeader)
                                .child(
                                    Checkbox::new(key(format!("check-group-{id}")))
                                        .small()
                                        .accessibility_label(format!("Select all items in {name}"))
                                        .checked(selectable != 0 && selected == selectable)
                                        .indeterminate(selected > 0 && selected < selectable)
                                        .disabled(self.busy() || selectable == 0)
                                        .on_change(cx.listener(move |t, checked, w, cx| {
                                            t.select_visible_group(&group, *checked, w, cx)
                                        })),
                                ),
                        )
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .border_t_1()
                        .border_color(cx.theme().border),
                ),
            cx,
        )
        .into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn render_subitem_columns(
        &self,
        ix: usize,
        parent: Uuid,
        height: Pixels,
        width: Pixels,
        horizontal_offset: f32,
        tracks: &ColumnViewport,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = self.presented_groups()[ix].id().to_owned();
        let name_only = self.read.is_name_only();
        let mut grid = self.group_grid(
            ix,
            horizontal_offset,
            height,
            false,
            false,
            false,
            div()
                .id(key(format!("subitem-columns-{parent}")))
                .role(Role::Row)
                .test_support()
                .size_full()
                .relative()
                .bg(cx.theme().group_box)
                .block_mouse_except_scroll()
                .border_r_1()
                .border_color(cx.theme().border)
                .child(
                    BoardRow::new(
                        div()
                            .id(key(format!("subitem-name-header-{parent}")))
                            .role(Role::ColumnHeader)
                            .flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .child("Subitem"),
                    )
                    .header()
                    .presentation(self.presentation)
                    .viewport_width(width)
                    .horizontal_offset(horizontal_offset)
                    .name_indent(2.)
                    .when(!name_only, |row| self.column_headers(row, &id, tracks, cx)),
                )
                .child(
                    div()
                        .id(key(format!("subitem-top-border-{parent}")))
                        .test_support()
                        .absolute()
                        .top_0()
                        .left(gpui_kit::rems(if name_only {
                            0.
                        } else {
                            horizontal_offset + 2.
                        }))
                        .right_0()
                        .h(px(1.))
                        .border_t_1()
                        .border_color(cx.theme().border),
                ),
            cx,
        );
        if let Some(chrome) = self.tree_chrome(ix, horizontal_offset, Some(parent), true, cx) {
            grid = grid.child(chrome);
        }
        grid.into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn render_add_subitem_row(
        &self,
        ix: usize,
        parent: Uuid,
        height: Pixels,
        width: Pixels,
        horizontal_offset: f32,
        tracks: &ColumnViewport,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self
            .rows
            .get(&parent)
            .map_or_else(String::new, |row| row.read(cx).accepted_title().to_owned());
        let input = self
            .subitem_entries
            .get(&parent)
            .map(|entry| entry.input.clone());
        let notice = self
            .subitem_entries
            .get(&parent)
            .map(|entry| entry.notice)
            .unwrap_or("");
        let cell = match input {
            Some(input) => div()
                .id(key(format!("add-subitem-cell-{parent}")))
                .role(Role::Cell)
                .flex()
                .items_center()
                .flex_1()
                .min_w_0()
                .pl_2()
                .child(
                    Input::new(&input)
                        .id(key(format!("add-subitem-input-{parent}")))
                        .small()
                        .bordered(false)
                        .flex_1()
                        .min_w_0()
                        .aria_label(format!("Add subitem to {title}"))
                        .disabled(
                            self.busy()
                                || !self.read.is_editable()
                                || self.subitem_entries[&parent].saving,
                        ),
                )
                .when(!notice.is_empty(), |cell| {
                    cell.child(div().text_sm().text_color(cx.theme().danger).child(notice))
                }),
            None => div()
                .id(key(format!("add-subitem-cell-{parent}")))
                .role(Role::Cell)
                .flex()
                .items_center()
                .pl_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("+ Add subitem"),
        };
        let mut grid = self.group_grid(
            ix,
            horizontal_offset,
            height,
            false,
            false,
            false,
            div()
                .id(key(format!("add-subitem-{parent}")))
                .role(Role::Row)
                .test_support()
                .relative()
                .border_r_1()
                .border_color(cx.theme().border)
                .child(
                    BoardRow::new(cell)
                        .leading(
                            selection_cell()
                                .id(key(format!("add-subitem-selection-{parent}")))
                                .role(Role::Cell)
                                .child(
                                    Checkbox::new(key(format!("add-subitem-check-{parent}")))
                                        .small()
                                        .checked(false)
                                        .disabled(true)
                                        .accessibility_label(format!("New subitem of {title}")),
                                ),
                        )
                        .presentation(self.presentation)
                        .viewport_width(width)
                        .horizontal_offset(horizontal_offset)
                        .name_indent(2.)
                        .map(|row| self.blank_column_cells(row, tracks)),
                ),
            cx,
        );
        if let Some(chrome) = self.tree_chrome(ix, horizontal_offset, None, true, cx) {
            grid = grid.child(chrome);
        }
        if !self.read.is_name_only() {
            grid = grid.child(self.tree_connector(
                ix,
                horizontal_offset,
                key(format!("tree-connector-add-{parent}")),
                0.2,
                cx,
            ));
        }
        grid.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_add_row(
        &self,
        ix: usize,
        height: Pixels,
        width: Pixels,
        horizontal_offset: f32,
        tracks: &ColumnViewport,
        top_edge: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let g = &self.presented_groups()[ix];
        let Some(id) = self.table_entry_group(g.id()) else {
            return div().into_any_element();
        };
        let name = g.name();
        let entry = &self.entries[&id];
        let disabled = entry.saving
            || self.queued_entries.contains(&id)
            || self.busy()
            || !self.read.is_editable();
        let group = id.clone();
        let cancel_id = id.clone();
        self.group_grid(
            ix,
            horizontal_offset,
            height,
            true,
            true,
            false,
            div()
                .id(key(format!("add-row-{id}")))
                .test_support()
                .role(Role::Row)
                .border_r_1()
                .border_color(cx.theme().border)
                .capture_key_down(
                    cx.listener(move |t, event: &gpui_kit::KeyDownEvent, w, cx| {
                        if event.keystroke.key == "escape" && !t.busy() {
                            t.discard_create(&cancel_id, w, cx);
                            cx.stop_propagation();
                        }
                    }),
                )
                .child(
                    BoardRow::new(
                        div()
                            .id(key(format!("add-cell-{id}")))
                            .role(Role::Cell)
                            .flex()
                            .items_center()
                            .flex_1()
                            .min_w_0()
                            .child(
                                Input::new(&entry.input)
                                    .id(key(format!("add-input-{id}")))
                                    .small()
                                    .bordered(false)
                                    .flex_1()
                                    .min_w_0()
                                    .aria_label(format!("Add item to {name}"))
                                    .disabled(disabled),
                            )
                            .when(!entry.input.read(cx).value().is_empty(), |cell| {
                                cell.child(
                                    Button::new(key(format!("create-{id}")))
                                        .small()
                                        .ghost()
                                        .label("Add")
                                        .accessibility_id(id.clone())
                                        .disabled(disabled)
                                        .on_click(
                                            cx.listener(move |t, _, w, cx| t.create(&group, w, cx)),
                                        ),
                                )
                            }),
                    )
                    .presentation(self.presentation)
                    .viewport_width(width)
                    .horizontal_offset(horizontal_offset)
                    .map(|row| self.blank_column_cells(row, tracks)),
                ),
            cx,
        )
        .when(top_edge, |grid| {
            grid.child(
                div()
                    .id(key(format!("add-item-top-border-{id}")))
                    .test_support()
                    .absolute()
                    .top_0()
                    .left(gpui_kit::rems(if self.read.is_name_only() {
                        0.
                    } else {
                        horizontal_offset + 0.375
                    }))
                    .right_0()
                    .h(px(1.))
                    .border_t_1()
                    .border_color(cx.theme().border),
            )
        })
        .into_any_element()
    }
    fn horizontal_offset(&self, window: &Window) -> f32 {
        (-self.scroll.offset().x).clamp(px(0.), self.scroll.max_offset().x) / window.rem_size()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn render_loading_row(
        &self,
        group: &str,
        index: usize,
        ordinal: usize,
        row_height: Pixels,
        width: Pixels,
        horizontal_offset: f32,
        tracks: &ColumnViewport,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self.read.preview_title(ordinal);
        // Stable across repaints and independent of how quickly pages arrive.
        let bar_width = 100 + ((ordinal as u32).wrapping_mul(0x9e37_79b9) >> 25);
        let name = div()
            .id(("loading-item", index))
            .role(Role::Cell)
            .test_support()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .px(gpui_kit::px(10.))
            .child(
                div()
                    .h(gpui_kit::px(7.))
                    .w(gpui_kit::px(bar_width as f32))
                    .max_w_full()
                    .bg(cx.theme().foreground.opacity(0.08)),
            );
        div()
            .id(key(format!("loading-row-{group}-{index}")))
            .role(Role::Row)
            .aria_label(title.unwrap_or("Loading item").to_owned())
            .test_support()
            .h(row_height)
            .w_full()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                self.blank_column_cells(
                    BoardRow::new(name)
                        .leading(
                            selection_cell().child(
                                div()
                                    .size_4()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(cx.theme().border),
                            ),
                        )
                        .presentation(self.presentation)
                        .viewport_width(width)
                        .horizontal_offset(horizontal_offset),
                    tracks,
                ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_item_row(
        &self,
        item_id: Uuid,
        drag: &Rc<RefCell<HeadingDrag>>,
        row_height: Pixels,
        width: Pixels,
        horizontal_offset: f32,
        tracks: &ColumnViewport,
        editing: bool,
        subitem: bool,
        drag_enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name_only = self.read.is_name_only();
        let touch = self.presentation.is_touch();
        let expanded = self.subitem_open.contains(&item_id);
        let Some(name_row) = self.rows.get(&item_id) else {
            return div().h(row_height).into_any_element();
        };
        let title = name_row.read(cx).accepted_title().to_owned();
        let update_count = name_row.read(cx).update_count();
        let subitem_count = self.item_subitem_count(item_id, cx);
        let checked = self.selection.contains(&item_id);
        let hover = if checked {
            cx.theme().list_active
        } else {
            cx.theme().list_hover
        };
        let geometry = drag.clone();
        let rid = item_id.to_string();
        let moving = geometry.borrow().moving_id() == Some(rid.as_str());
        let row = div()
            .w_full()
            .h(row_height)
            .id(key(format!("row-{item_id}")))
            .group("board-item")
            .test_support()
            .role(Role::Row)
            .relative()
            .border_r_1()
            .when(moving, |row| row.opacity(0.4))
            .hover(move |s| s.bg(hover))
            .bg(if checked {
                cx.theme().list_active
            } else {
                cx.theme().background
            })
            .on_prepaint(move |bounds, _, _| {
                if let Some(s) = geometry.borrow_mut().section_mut(&rid) {
                    s.set_heading(bounds);
                    s.set_section(bounds);
                }
            });
        let geometry = drag.clone();
        let rid = item_id.to_string();
        let grip = div()
            .when(!touch && !checked && !moving, |grip| {
                grip.opacity(0.25)
                    .group_hover("board-item", |style| style.opacity(1.))
            })
            .on_prepaint(move |bounds, _, _| {
                if let Some(s) = geometry.borrow_mut().section_mut(&rid) {
                    s.set_grip(bounds);
                }
            })
            .child(
                Button::new(key(format!("grip-{item_id}")))
                    .small()
                    .ghost()
                    .icon(IconName::GripVertical)
                    .accessibility_label(format!("Drag {title}"))
                    .accessibility_id(format!("grip-{item_id}"))
                    .disabled(!drag_enabled || (checked && self.selection.len() > 1)),
            );
        let leading = selection_cell()
            .id(key(format!("selection-cell-{item_id}")))
            .role(Role::Cell)
            .child(grip)
            .child(
                Checkbox::new(key(format!("check-{item_id}")))
                    .small()
                    .accessibility_label(format!("Select {title}"))
                    .checked(checked)
                    .disabled(self.busy())
                    .on_change(cx.listener(move |t, checked, w, cx| {
                        t.select_row(item_id, *checked, w.modifiers().shift, w, cx)
                    }))
                    // The Kit activates an ordinary checkbox without modifiers.
                    .on_key_down(cx.listener(move |t, event: &KeyDownEvent, w, cx| {
                        let key = &event.keystroke;
                        if key.key == "space" && key.modifiers == Modifiers::shift() {
                            w.prevent_default();
                            if !event.is_held {
                                t.select_row(item_id, !checked, !t.presentation.is_touch(), w, cx);
                            }
                        }
                    })),
            );
        let weak = cx.weak_entity();
        let editable = self.read.is_editable();
        let manageable = self.read.is_manageable();
        let options_title = title.clone();
        let updates_title = title.clone();
        let geometry = drag.clone();
        let rid = item_id.to_string();
        row.child(
            BoardRow::new(
                div()
                    .id(key(format!("name-cell-{item_id}")))
                    .role(Role::Cell)
                    .test_support()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .pr_1()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .when(!editing, |name| {
                                name.on_prepaint(move |bounds, _, _| {
                                    if let Some(section) = geometry.borrow_mut().section_mut(&rid) {
                                        section.set_name(bounds);
                                    }
                                })
                            })
                            .when(!subitem && !name_only, |name| {
                                name.child(
                                    Button::new(key(format!("subitems-{item_id}")))
                                        .small()
                                        .ghost()
                                        .icon(if expanded {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        })
                                        .when(subitem_count > 0, |button| {
                                            button
                                                .child(
                                                    div()
                                                        .id(key(format!("subitem-count-{item_id}")))
                                                        .test_support()
                                                        .h(gpui_kit::rems(1.))
                                                        .flex_shrink_0()
                                                        .flex()
                                                        .items_center()
                                                        .px(px(4.))
                                                        .rounded(px(3.))
                                                        .bg(cx.theme().group_box)
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(subitem_count.to_string()),
                                                )
                                                .tooltip(format!("{subitem_count} subitems"))
                                        })
                                        .accessibility_label(format!("Toggle subitems for {title}"))
                                        .accessibility_id(format!("subitems-{item_id}"))
                                        .aria_expanded(expanded)
                                        .disabled(self.busy())
                                        .on_click(cx.listener(move |t, _, w, cx| {
                                            t.toggle_subitems(item_id, w, cx)
                                        })),
                                )
                            })
                            .child(name_row.clone()),
                    )
                    .children((!name_only).then(|| {
                        let ring = cx.theme().ring;
                        let hover_fg = cx.theme().accent_foreground;
                        let hover_bg: gpui_kit::Background = cx.theme().tokens.accent.into();
                        let hover_bg = if cx.theme().mode.is_dark() {
                            hover_bg.opacity(0.5)
                        } else {
                            hover_bg
                        };
                        let active_bg: gpui_kit::Background =
                            cx.theme().tokens.button_active.into();
                        let disabled_fg = cx.theme().muted_foreground.opacity(0.5);
                        let disabled = self.exact_commands_blocked(cx);
                        let mut bubble = div()
                            .id(key(format!("updates-bubble-{item_id}")))
                            .test_support()
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .child(
                                canvas(
                                    |_, _, _| (),
                                    |bounds, _, window, _| {
                                        // Paint the Updates glyph through GPUI on every host;
                                        // Android's SVG adapter does not paint these row icons.
                                        let unit = bounds.size.width / 20.;
                                        let at = |x, y| bounds.origin + point(unit * x, unit * y);
                                        let mut bubble = gpui_kit::PathBuilder::stroke(unit * 1.5);
                                        bubble.move_to(at(14.8, 8.2));
                                        bubble.cubic_bezier_to(
                                            at(8.2, 1.6),
                                            at(14.8, 4.55),
                                            at(11.85, 1.6),
                                        );
                                        bubble.cubic_bezier_to(
                                            at(1.6, 8.2),
                                            at(4.55, 1.6),
                                            at(1.6, 4.55),
                                        );
                                        bubble.cubic_bezier_to(
                                            at(3.1, 12.4),
                                            at(1.6, 9.8),
                                            at(2.15, 11.25),
                                        );
                                        bubble.line_to(at(1.9, 16.4));
                                        bubble.line_to(at(5.9, 14.45));
                                        bubble.cubic_bezier_to(
                                            at(14.8, 8.2),
                                            at(10.2, 15.8),
                                            at(14.8, 12.5),
                                        );
                                        bubble.close();
                                        bubble.move_to(at(16.7, 7.9));
                                        bubble.cubic_bezier_to(
                                            at(17.0, 15.1),
                                            at(19.7, 9.6),
                                            at(19.3, 13.0),
                                        );
                                        bubble.line_to(at(18.1, 18.2));
                                        bubble.line_to(at(14.9, 16.9));
                                        bubble.cubic_bezier_to(
                                            at(10.7, 17.1),
                                            at(13.5, 17.6),
                                            at(12.1, 17.6),
                                        );
                                        if let Ok(path) = bubble.build() {
                                            window.paint_path(path, window.text_style().color);
                                        }
                                    },
                                )
                                .size(px(20.)),
                            );
                        if update_count > 0 {
                            // The product's `.conversation-count` bubble: a
                            // 13px pill hung from the icon's lower-right edge.
                            bubble = bubble.child(
                                div()
                                    .id(key(format!("updates-count-{item_id}")))
                                    .test_support()
                                    .test_text(update_count.to_string())
                                    .absolute()
                                    .left(px(13.))
                                    .top(px(11.))
                                    .min_w(px(13.))
                                    .h(px(13.))
                                    .px(px(2.))
                                    .rounded(px(7.))
                                    .bg(cx.theme().muted_foreground)
                                    .text_color(cx.theme().background)
                                    .text_size(px(10.))
                                    .line_height(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_center()
                                    .child(update_count.to_string()),
                            );
                        }
                        gpui_kit::base::Button::new(key(format!("item-updates-{item_id}")))
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .when(touch, |button| {
                                button
                                    .min_h(gpui_kit::rems(2.75))
                                    .min_w(gpui_kit::rems(2.75))
                            })
                            .when(!touch, |button| button.w(px(34.)).h(px(24.)))
                            .rounded(cx.theme().radius)
                            .text_color(cx.theme().secondary_foreground)
                            .hover(move |style| style.bg(hover_bg).text_color(hover_fg))
                            .active(move |style| style.bg(active_bg))
                            .focus_visible(move |style| style.border_1().border_color(ring))
                            .when(disabled, |button| button.text_color(disabled_fg))
                            .accessibility_label(format!("Open updates for {title}"))
                            .accessibility_id(format!("updates-{item_id}"))
                            .aria_description(format!("{update_count} updates"))
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new("Open updates")
                                    .build(window, cx)
                            })
                            .disabled(disabled)
                            .child(bubble)
                            .on_click(cx.listener(move |table, _, _, cx| {
                                cx.emit(OpenUpdates {
                                    board: table.board,
                                    item: item_id,
                                    title: updates_title.clone(),
                                });
                            }))
                    })),
            )
            .presentation(self.presentation)
            .viewport_width(width)
            .horizontal_offset(horizontal_offset)
            .item_selected(checked)
            .name_indent(if subitem { 2. } else { 0. })
            .when(!name_only, |row| {
                self.column_cells(row.leading(leading), tracks, item_id, &title, editing, cx)
            }),
        )
        .context_menu(move |menu, _, cx| {
            if name_only {
                return menu;
            }
            if let Some(owner) = weak.upgrade() {
                let table = owner.read(cx);
                if !table.exact_commands_blocked(cx) {
                    return table.item_options(
                        menu,
                        weak.clone(),
                        item_id,
                        options_title.clone(),
                        subitem,
                        editable,
                        manageable,
                        None,
                    );
                }
            }
            menu
        })
        .into_any_element()
    }

    /// The application shows `item.subitemCount` beside the parent's chevron.
    /// The structure read carries the same per-parent total, so this is a
    /// constant-time lookup rather than a scan of every loaded row.
    fn item_subitem_count(&self, item: Uuid, cx: &App) -> usize {
        let mut had_counts = false;
        for group in self.presented_groups() {
            if group.has_subitem_counts() {
                had_counts = true;
                let count = group.subitem_count_for(item);
                if count > 0 {
                    return count;
                }
            }
        }
        if had_counts {
            return 0;
        }
        // Older hosts (and small GPUI test applications) do not carry the per-parent
        // totals. Count accepted loaded rows instead of scanning every ordinal.
        self.rows
            .values()
            .filter(|row| row.read(cx).parent_item_id() == Some(item))
            .count()
    }

    /// The row menu expands the block and moves focus into its add field.
    pub(super) fn open_subitem_entry(
        &mut self,
        parent: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || !self.read.is_editable() {
            return;
        }
        self.ensure_subitem_entry(parent, w, cx);
        self.subitem_open.insert(parent);
        if let Some(entry) = self.subitem_entries.get(&parent) {
            entry.input.update(cx, |input, cx| input.focus(w, cx));
        }
        if self.map_view.is_some() {
            self.open_visual_subitem_entry(parent, w, cx);
        }
        cx.notify();
    }

    /// One item through the existing batch editor; the previous selection is
    /// restored so the menu does not turn a single action into a selection.
    pub(super) fn edit_item_selection(
        &mut self,
        item: Uuid,
        kind: Kind,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        let previous = std::mem::replace(&mut self.selection, vec![item]);
        self.open_editor(kind, w, cx);
        self.selection = previous;
    }

    pub(super) fn export_item(&mut self, item: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.exporting_selection {
            return;
        }
        let previous = std::mem::replace(&mut self.selection, vec![item]);
        self.export_selection(w, cx);
        self.selection = previous;
    }

    /// A dialog owns the pointer. Any heading or row drag still held from the
    /// click that opened it must not keep consuming moves or the release.
    fn cancel_pointer_drags(&mut self) {
        self.drag.borrow_mut().cancel();
        for drag in self.row_drags.values() {
            drag.borrow_mut().cancel();
        }
    }

    fn row_drag_enabled(&self, cx: &App) -> bool {
        self.read.is_editable()
            && self.table_manual_order(cx)
            && !self.read.is_name_only()
            && (self.accepted_table_query.is_some()
                || (self.result_search.is_empty() && self.view_filters == ViewFilters::default()))
            && self.recovery.is_none()
            && self.mirror_slot(cx).is_none()
            && !self.exact_commands_blocked(cx)
    }

    fn press_row_drag(
        &self,
        position: Point<Pixels>,
        touch: bool,
        cx: &App,
    ) -> Option<Rc<RefCell<HeadingDrag>>> {
        if !self.row_drag_enabled(cx)
            || self.drag.borrow().is_held()
            || self.row_drags.values().any(|drag| drag.borrow().is_held())
        {
            return None;
        }
        for group in self.presented_groups() {
            if self.folded(group.id(), group.is_collapsed()) {
                continue;
            }
            let Some(drag) = self.row_drags.get(group.id()) else {
                continue;
            };
            let mut state = drag.borrow_mut();
            state.press_row(position, touch);
            if let Some(item) = state.source_id().and_then(|id| id.parse::<Uuid>().ok()) {
                if self.selection.len() > 1 && self.selection.contains(&item) {
                    state.cancel();
                    return None;
                }
                return Some(drag.clone());
            }
        }
        None
    }

    fn release_row_drag(
        &self,
        position: Point<Pixels>,
        touch_start: Option<Point<Pixels>>,
        cx: &App,
    ) -> (Option<TableCommand>, bool) {
        let allowed = self.row_drag_enabled(cx);
        let mut command = None;
        let mut suppress_click = false;
        for (group, drag) in &self.row_drags {
            let mut drag = drag.borrow_mut();
            if touch_start.map_or_else(|| drag.held_by_mouse(), |start| drag.held_by_touch(start)) {
                let source = drag.source_id().and_then(|id| id.parse::<Uuid>().ok());
                let edge = drag.release_edge(position);
                if allowed
                    && let (Some(id), Some((anchor, after))) = (source, edge)
                    && let Ok(anchor) = anchor.parse::<Uuid>()
                    && let Some(item) = self
                        .presented_groups()
                        .iter()
                        .find(|g| g.id() == group)
                        .and_then(|g| g.items().iter().find(|row| row.id == id))
                {
                    command = Some(TableCommand::Reorder {
                        id,
                        command: ItemReorder::new(
                            Uuid::new_v4(),
                            group,
                            anchor,
                            after,
                            self.read.revision(),
                            item.revision,
                        ),
                    });
                }
            }
            if !drag.is_held() {
                suppress_click |= drag.consume_click();
            }
        }
        (command, suppress_click)
    }

    fn drag_events(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, _, w, _| {
                let weak = view.clone();
                w.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                    if phase != DispatchPhase::Capture
                        || e.button != MouseButton::Left
                        || w.last_input_was_touch()
                    {
                        return;
                    }
                    // A dialog paints above the board, but this window-level
                    // listener still receives the press. Starting a heading or
                    // row drag here would swallow the dialog button's click.
                    if w.has_active_dialog(cx) {
                        return;
                    }
                    let _ = weak.update(cx, |t, cx| {
                        if t.exact_commands_blocked(cx)
                            || t.recovery.is_some()
                            || t.mirror_slot(cx).is_some()
                        {
                            return;
                        }
                        if t.read.is_manageable()
                            && !t.table_is_derived(cx)
                            && !t.table_is_flat(cx)
                            && t.view_filters == ViewFilters::default()
                        {
                            t.drag.borrow_mut().press(e.position);
                        }
                        if t.drag.borrow().is_held() {
                            t.focus.focus(w, cx);
                            t.scroll_held_drag(t.drag.clone(), w, cx);
                        } else if let Some(drag) = t.press_row_drag(e.position, false, cx) {
                            t.scroll_held_drag(drag, w, cx);
                        }
                    });
                });
                let weak = view.clone();
                w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    // A dialog paints above the board but this window-level
                    // listener still receives pointer moves. A held heading or
                    // row drag must not consume the dialog's hover or click.
                    if w.has_active_dialog(cx) {
                        let _ = weak.update(cx, |t, _| t.cancel_pointer_drags());
                        return;
                    }
                    let _ = weak.update(cx, |t, cx| {
                        if t.columns.resize.is_some() {
                            if e.pressed_button == Some(MouseButton::Left) {
                                t.move_column_resize(e.position.x, w.rem_size(), cx);
                            } else {
                                t.finish_column_resize(w, cx);
                            }
                            cx.stop_propagation();
                            return;
                        }
                        for drag in std::iter::once(&t.drag).chain(t.row_drags.values()) {
                            let mut drag = drag.borrow_mut();
                            if drag.held_by_mouse() {
                                if e.pressed_button == Some(MouseButton::Left) {
                                    drag.move_pointer(e.position);
                                } else {
                                    drag.cancel();
                                }
                                if drag.is_active() {
                                    t.focus.focus(w, cx);
                                    cx.stop_propagation();
                                }
                                cx.notify();
                            }
                        }
                    });
                });
                let weak = view.clone();
                w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase != DispatchPhase::Capture || e.button != MouseButton::Left {
                        return;
                    }
                    // The press handler already ignores a dialog. Releasing a
                    // stale drag here would stop this click from reaching the
                    // dialog's button, so cancel the drags and leave the event
                    // to normal dispatch.
                    if w.has_active_dialog(cx) {
                        let _ = weak.update(cx, |t, _| t.cancel_pointer_drags());
                        return;
                    }
                    let _ = weak.update(cx, |t, cx| {
                        if t.columns.resize.is_some() {
                            if t.finish_column_resize(w, cx) {
                                cx.stop_propagation();
                            }
                            return;
                        }
                        let order = t.drag.borrow_mut().release(e.position);
                        if t.drag.borrow_mut().consume_click() {
                            cx.stop_propagation();
                        }
                        let command = order.map(|ids| {
                            // Hidden physical groups keep their slots; a view's
                            // visible headings are only a subset of board order.
                            let moved: std::collections::HashSet<_> =
                                ids.iter().map(ToString::to_string).collect();
                            let mut visible = ids.iter().map(ToString::to_string);
                            let ids = t
                                .read
                                .groups()
                                .iter()
                                .map(|group| {
                                    if moved.contains(group.id()) {
                                        visible.next().expect("visible group order is complete")
                                    } else {
                                        group.id().to_owned()
                                    }
                                })
                                .collect();
                            TableCommand::GroupOrder {
                                board_revision: t.read.revision(),
                                ids,
                            }
                        });
                        let (row, suppress_click) = t.release_row_drag(e.position, None, cx);
                        if suppress_click {
                            cx.stop_propagation();
                        }
                        if let Some(command) = command.or(row) {
                            t.submit(command, None, w, cx);
                        }
                        cx.notify();
                    });
                });
                let weak = view.clone();
                w.on_mouse_event(move |e: &TouchDragEvent, phase, w, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    let _ = weak.update(cx, |t, cx| {
                        if e.phase == TouchPhase::Started {
                            if !w.default_prevented()
                                && let Some(drag) = t.press_row_drag(e.start_position, true, cx)
                            {
                                w.prevent_default();
                                cx.stop_propagation();
                                t.scroll_held_drag(drag, w, cx);
                            }
                            return;
                        }
                        let drag = t
                            .row_drags
                            .values()
                            .find(|drag| drag.borrow().held_by_touch(e.start_position));
                        let Some(drag) = drag else { return };
                        match e.phase {
                            TouchPhase::Moved => {
                                let mut drag = drag.borrow_mut();
                                drag.move_pointer(e.position);
                                if drag.is_active() {
                                    t.focus.focus(w, cx);
                                }
                            }
                            TouchPhase::Ended => {
                                if let (Some(command), _) =
                                    t.release_row_drag(e.position, Some(e.start_position), cx)
                                {
                                    t.submit(command, None, w, cx);
                                }
                            }
                            TouchPhase::Cancelled => {
                                let mut drag = drag.borrow_mut();
                                drag.cancel();
                                drag.consume_click();
                            }
                            TouchPhase::Started => unreachable!(),
                        }
                        cx.stop_propagation();
                        cx.notify();
                    });
                });
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }
    fn scroll_held_drag(
        &self,
        drag: Rc<RefCell<HeadingDrag>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let generation = drag.borrow().generation();
        let start = cx.background_executor().now();
        let table = cx.weak_entity();
        w.on_next_frame(move |w, cx| {
            let _ = table.update(cx, |t, cx| {
                if !drag.borrow().is_held() || generation != drag.borrow().generation() {
                    return;
                }
                if !w.is_window_active() || t.exact_commands_blocked(cx) {
                    drag.borrow_mut().cancel();
                    cx.notify();
                    return;
                }
                let velocity = drag.borrow().scroll_velocity();
                if velocity != 0.0 {
                    let seconds = cx
                        .background_executor()
                        .now()
                        .duration_since(start)
                        .as_secs_f32()
                        .min(0.05);
                    let offset = t.scroll.offset();
                    let y = (offset.y - gpui_kit::px(velocity * seconds))
                        .clamp(-t.scroll.max_offset().y, gpui_kit::px(0.));
                    t.scroll.set_offset(gpui_kit::point(offset.x, y));
                    cx.notify();
                }
                t.scroll_held_drag(drag, w, cx);
            });
        });
    }
}

#[cfg(test)]
mod band_tests {
    use super::*;

    fn item(ordinal: usize) -> Band {
        Band::Item {
            group: ordinal / 100,
            slot: ordinal,
            ordinal,
            item: None,
            editing: false,
            subitem: false,
            top_edge: false,
        }
    }

    #[test]
    fn a_viewport_inside_the_next_heading_does_not_observe_its_items() {
        let mut plan = BoardBands::default();
        for ordinal in 0..3 {
            plan.push(item(ordinal), px(36.));
        }
        plan.push(Band::Gap, px(26.));
        plan.push(
            Band::Heading {
                group: 1,
                count: 1,
                subitems: 0,
            },
            px(38.),
        );
        plan.push(item(3), px(36.));

        // Rows end at 108, the gap at 134 and the next heading at 172; the
        // trailing edge sits 10px inside that heading.
        let range = plan.visible_range(px(0.), px(144.));
        let ordinals: Vec<_> = plan.bands[range]
            .iter()
            .filter_map(|slot| match slot.band {
                Band::Item { ordinal, .. } => Some(ordinal),
                _ => None,
            })
            .collect();
        assert_eq!(
            ordinals,
            [0, 1, 2],
            "the clipped heading paints, but the item below it is not observed"
        );
    }

    #[test]
    fn the_band_crossing_the_trailing_edge_still_paints() {
        let mut plan = BoardBands::default();
        for ordinal in 0..3 {
            plan.push(item(ordinal), px(36.));
        }
        // The trailing edge sits 10px inside the third row.
        let range = plan.visible_range(px(0.), px(82.));
        let ordinals: Vec<_> = plan.bands[range]
            .iter()
            .filter_map(|slot| match slot.band {
                Band::Item { ordinal, .. } => Some(ordinal),
                _ => None,
            })
            .collect();
        assert_eq!(ordinals, [0, 1, 2]);
    }
}
