//! Accepted update bodies share the editor's measured rich text. They never
//! register editable input or mutate a composer draft.
use super::{Updates, UpdatesEvent, composer, editor, structured};
use boardcraft_mobile_edit_client::{ConversationPost, FileEntry};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Context, Element, ElementId, GlobalElementId,
    HitboxBehavior, InspectorElementId, InteractiveElement, IntoElement, LayoutId, LongPressEvent,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, StyledText, Subscription, TestSupportExt,
    TextAlign, TextStyleRefinement, TouchDragEvent, TouchPhase, WeakEntity, Window,
    base::{
        ElementExt, TextSelectionCoverage, TextSelectionHandle, TextSelectionRegistration,
        TextSelectionRun, TextSelectionSnapshot, TouchHandleLayout,
    },
    component::{
        ActiveTheme,
        button::{Button, ButtonVariants},
        spinner::Spinner,
        text::TextView,
    },
    div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

type SharedFrame = Rc<RefCell<Option<Rc<SelectionState>>>>;

#[derive(Clone, Copy, Default)]
enum SelectionUnit {
    #[default]
    Character,
    Word,
    Paragraph,
}

fn word_range(text: &str, offset: usize) -> Range<usize> {
    let offset = offset.min(text.len());
    let kind = |grapheme: &str| {
        let ch = grapheme.chars().next().unwrap_or(' ');
        if ch.is_alphanumeric() || ch == '_' {
            0
        } else if ch.is_whitespace() {
            1
        } else {
            2
        }
    };
    let selected = text[offset..]
        .graphemes(true)
        .next()
        .or_else(|| text[..offset].graphemes(true).next_back())
        .map(kind);
    let (mut start, mut end) = (offset, offset);
    while let Some((at, grapheme)) = text[..start].grapheme_indices(true).next_back() {
        if Some(kind(grapheme)) != selected {
            break;
        }
        start = at;
    }
    while let Some(grapheme) = text[end..].graphemes(true).next() {
        if Some(kind(grapheme)) != selected {
            break;
        }
        end += grapheme.len();
    }
    start..end
}

struct PaintedParagraph {
    range: Range<usize>,
    geometry: Rc<editor::Geometry>,
}

struct SelectionState {
    selection: TextSelectionHandle,
    _refresh: Subscription,
    source: RefCell<String>,
    bounds: RefCell<Bounds<Pixels>>,
    paragraphs: RefCell<Vec<PaintedParagraph>>,
    runs: RefCell<Vec<TextSelectionRun>>,
    unit: Cell<SelectionUnit>,
}

impl SelectionState {
    fn at(&self, point: Point<Pixels>) -> usize {
        let paragraphs = self.paragraphs.borrow();
        let nearest = paragraphs.iter().min_by(|a, b| {
            let distance = |paragraph: &PaintedParagraph| {
                let bounds = paragraph.geometry.bounds;
                let dx = (bounds.left() - point.x)
                    .max(point.x - bounds.right())
                    .max(px(0.));
                let dy = (bounds.top() - point.y)
                    .max(point.y - bounds.bottom())
                    .max(px(0.));
                f32::from(dy) * 10000. + f32::from(dx)
            };
            distance(a).total_cmp(&distance(b))
        });
        nearest.map_or(0, |paragraph| {
            paragraph.range.start + paragraph.geometry.index(point)
        })
    }

    fn selected(&self, snapshot: TextSelectionSnapshot) -> Range<usize> {
        let origin = self.bounds.borrow().origin;
        let (anchor, cursor) = snapshot.window_points().map_or_else(
            || {
                (
                    origin + snapshot.anchor().content_point(),
                    origin + snapshot.cursor().content_point(),
                )
            },
            |points| (points.anchor(), points.cursor()),
        );
        let a = self.at(anchor);
        let b = self.at(cursor);
        if snapshot.coverage() == TextSelectionCoverage::Full {
            return 0..self.source.borrow().len();
        }
        let range = match snapshot.coverage() {
            TextSelectionCoverage::Full => 0..self.source.borrow().len(),
            TextSelectionCoverage::FromStart => 0..a.max(b),
            TextSelectionCoverage::ToEnd => a.min(b)..self.source.borrow().len(),
            TextSelectionCoverage::Bounded => a.min(b)..a.max(b),
        };
        match self.unit.get() {
            SelectionUnit::Character => range,
            SelectionUnit::Word => {
                let source = self.source.borrow();
                let last = source[..range.end]
                    .grapheme_indices(true)
                    .next_back()
                    .map_or(range.start, |(offset, _)| offset)
                    .max(range.start);
                word_range(&source, range.start).start..word_range(&source, last).end
            }
            SelectionUnit::Paragraph => {
                let paragraphs = self.paragraphs.borrow();
                let start = paragraphs
                    .iter()
                    .find(|p| p.range.end >= range.start)
                    .map_or(range.start, |p| p.range.start);
                let end = paragraphs
                    .iter()
                    .rev()
                    .find(|p| p.range.start <= range.end.saturating_sub(1))
                    .map_or(range.end, |p| p.range.end);
                start..end
            }
        }
    }

    fn caret(&self, offset: usize) -> Bounds<Pixels> {
        let paragraphs = self.paragraphs.borrow();
        let paragraph = paragraphs
            .iter()
            .find(|paragraph| offset <= paragraph.range.end)
            .or_else(|| paragraphs.last());
        paragraph.map_or_else(
            || *self.bounds.borrow(),
            |paragraph| {
                paragraph.geometry.caret(
                    offset
                        .saturating_sub(paragraph.range.start)
                        .min(paragraph.range.len()),
                )
            },
        )
    }
}

struct AcceptedBody {
    id: SharedString,
    content: AnyElement,
    source: String,
    frame: SharedFrame,
}

impl Element for AcceptedBody {
    type RequestLayoutState = ();
    type PrepaintState = (Rc<SelectionState>, TouchHandleLayout);

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone().into())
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
        (self.content.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let state = window.with_element_state(
            id.expect("accepted body has an id"),
            |state: Option<Rc<SelectionState>>, window| {
                let state = state.unwrap_or_else(|| {
                    let selection = TextSelectionHandle::new("", cx);
                    let state = Rc::new(SelectionState {
                        _refresh: selection.refresh_window_on_change(window, cx),
                        selection,
                        source: RefCell::new(String::new()),
                        bounds: RefCell::new(bounds),
                        paragraphs: RefCell::new(Vec::new()),
                        runs: RefCell::new(Vec::new()),
                        unit: Cell::new(SelectionUnit::Character),
                    });
                    let weak = Rc::downgrade(&state);
                    state.selection.copy_with(
                        move |cx| {
                            let Some(state) = weak.upgrade() else {
                                return String::new();
                            };
                            let Some(snapshot) = state.selection.snapshot(cx) else {
                                return String::new();
                            };
                            let range = state.selected(snapshot);
                            let text = state.source.borrow().get(range).unwrap_or("").to_owned();
                            text
                        },
                        cx,
                    );
                    state
                });
                (state.clone(), state)
            },
        );
        if *state.source.borrow() != self.source && state.selection.snapshot(cx).is_some() {
            gpui_kit::base::TextSelection::clear(window, cx);
            state.unit.set(SelectionUnit::Character);
        }
        *state.source.borrow_mut() = self.source.clone();
        *state.bounds.borrow_mut() = bounds;
        state.paragraphs.borrow_mut().clear();
        state.runs.borrow_mut().clear();
        *self.frame.borrow_mut() = Some(state.clone());
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.content.prepaint(window, cx);
        let text_bounds = state
            .paragraphs
            .borrow()
            .iter()
            .flat_map(|paragraph| paragraph.geometry.text_bounds())
            .collect();
        let mut registration = TextSelectionRegistration::new(hitbox, bounds)
            .with_text_bounds(text_bounds)
            .with_rendered_element(&state.selection, window, cx);
        if let Some(snapshot) = state.selection.snapshot(cx) {
            let range = state.selected(snapshot);
            registration =
                registration.with_selection_edges(state.caret(range.start), state.caret(range.end));
        }
        state.selection.register(registration, window, cx);
        let handles = state.selection.prepaint_touch_handles(window, cx);
        (state, handles)
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        state.0.selection.update_runs(&state.0.runs.borrow(), cx);
        self.content.paint(window, cx);
        state
            .0
            .selection
            .paint_touch_handles(&state.1, cx.theme().primary, window, cx);
        // Keep Kit's gesture capture and cross-view selection, while projecting
        // word/paragraph units onto complete text across styled run boundaries.
        let selection = state.0.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
            if !phase.capture() || event.button != MouseButton::Left {
                return;
            }
            let unit = if selection.bounds.borrow().contains(&event.position) {
                match event.click_count {
                    2 => SelectionUnit::Word,
                    3.. => SelectionUnit::Paragraph,
                    _ => SelectionUnit::Character,
                }
            } else {
                SelectionUnit::Character
            };
            selection.unit.set(unit);
        });
        let selection = state.0.clone();
        window.on_mouse_event(move |event: &LongPressEvent, phase, _, _| {
            if phase.capture()
                && event.phase == TouchPhase::Started
                && selection.bounds.borrow().contains(&event.start_position)
            {
                selection.unit.set(SelectionUnit::Word);
            }
        });
        let selection = state.0.clone();
        window.on_mouse_event(move |event: &TouchDragEvent, phase, _, _| {
            if phase.capture() && event.phase == TouchPhase::Started {
                // Taking a touch handle returns to exact character boundaries.
                selection.unit.set(SelectionUnit::Character);
            }
        });
    }
}

#[derive(Clone)]
struct AcceptedParagraph {
    text: String,
    marks: Vec<composer::Mark>,
    mentions: Vec<composer::Mention>,
    style: editor::ParagraphStyle,
    range: Range<usize>,
    frame: SharedFrame,
}

impl Element for AcceptedParagraph {
    type RequestLayoutState = ();
    type PrepaintState = (Rc<editor::Geometry>, Vec<AnyElement>);
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let paragraph = self.clone();
        (
            window.request_measured_layout(
                gpui_kit::Style::default(),
                move |known, available, window, cx| {
                    let width = known
                        .width
                        .unwrap_or_else(|| match available.width {
                            AvailableSpace::Definite(width) => width,
                            _ => px(600.),
                        })
                        .max(px(1.));
                    let geometry = editor::shape_text(
                        &paragraph.text,
                        &paragraph.marks,
                        &paragraph.mentions,
                        paragraph.style,
                        width,
                        window,
                        cx,
                    );
                    size(
                        width,
                        geometry.height().max(paragraph.style.font_size * 1.5),
                    )
                },
            ),
            (),
        )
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
        let mut geometry = editor::shape_text(
            &self.text,
            &self.marks,
            &self.mentions,
            self.style,
            bounds.size.width.max(px(1.)),
            window,
            cx,
        );
        geometry.bounds = bounds;
        let geometry = Rc::new(geometry);
        if let Some(state) = self.frame.borrow().as_ref() {
            state.paragraphs.borrow_mut().push(PaintedParagraph {
                range: self.range.clone(),
                geometry: geometry.clone(),
            });
            // Kit's selection adapter receives the same fonts, sizes and measured
            // origins used by the shared glyph painter, including mixed-size runs.
            for (index, (text, font_size, run, bounds)) in geometry
                .selection_pieces(&self.text)
                .into_iter()
                .enumerate()
            {
                let mut styled = StyledText::new(text.clone()).with_runs(vec![run]);
                window.with_text_style(
                    Some(TextStyleRefinement {
                        font_size: Some(font_size.into()),
                        line_height: Some((font_size * 1.5).into()),
                        ..Default::default()
                    }),
                    |window| {
                        let (layout, _) = styled.request_layout(None, None, window, cx);
                        window.compute_layout(
                            layout,
                            size(
                                AvailableSpace::Definite(bounds.size.width.max(px(1.))),
                                AvailableSpace::Definite(bounds.size.height),
                            ),
                            cx,
                        );
                        styled.prepaint(None, None, bounds, &mut (), window, cx);
                    },
                );
                state.runs.borrow_mut().push(
                    TextSelectionRun::new(text, styled.layout().clone(), bounds)
                        .with_document_order(((self.range.start as u64) << 16) + index as u64),
                );
            }
        }
        let mut links = Vec::new();
        for (index, mark) in self.marks.iter().enumerate() {
            let composer::MarkKind::Link(url) = &mark.kind else {
                continue;
            };
            for (piece, bounds) in geometry
                .range_bounds(mark.start..mark.end)
                .into_iter()
                .enumerate()
            {
                if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
                    continue;
                }
                let target = url.clone();
                let tooltip = url.clone();
                let frame = self.frame.clone();
                let label = self.text.get(mark.start..mark.end).unwrap_or("").to_owned();
                let mut link = div()
                    .id(SharedString::from(format!("accepted-link-{index}-{piece}")))
                    .w(bounds.size.width)
                    .h(bounds.size.height)
                    .cursor_pointer()
                    .role(gpui_kit::Role::Link)
                    .aria_label(label)
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())
                            .build(window, cx)
                    })
                    .on_click(move |_, _, cx| {
                        let selected = frame
                            .borrow()
                            .as_ref()
                            .and_then(|frame| {
                                frame
                                    .selection
                                    .snapshot(cx)
                                    .map(|snapshot| !frame.selected(snapshot).is_empty())
                            })
                            .unwrap_or(false);
                        if !selected {
                            cx.open_url(&target);
                            cx.stop_propagation();
                        }
                    })
                    .into_any_element();
                link.layout_as_root(
                    size(
                        AvailableSpace::Definite(bounds.size.width),
                        AvailableSpace::Definite(bounds.size.height),
                    ),
                    window,
                    cx,
                );
                link.prepaint_at(bounds.origin, window, cx);
                links.push(link);
            }
        }
        (geometry, links)
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (geometry, links) = state;
        geometry.paint_background(window, cx);
        if let Some(frame) = self.frame.borrow().as_ref()
            && let Some(snapshot) = frame.selection.snapshot(cx)
        {
            let selection = frame.selected(snapshot);
            let local = selection
                .start
                .max(self.range.start)
                .saturating_sub(self.range.start)
                ..selection
                    .end
                    .min(self.range.end)
                    .saturating_sub(self.range.start);
            if local.start < local.end {
                for bounds in geometry.selected(local) {
                    window.paint_quad(gpui_kit::fill(bounds, cx.theme().selection));
                }
            }
        }
        geometry.paint_foreground(window, cx);
        for link in links {
            link.paint(window, cx);
        }
    }
}

struct Builder {
    frame: SharedFrame,
    source: String,
    has_paragraph: bool,
    separator: &'static str,
    next_id: usize,
    id: SharedString,
}

impl Builder {
    fn paragraph(
        &mut self,
        text: String,
        marks: Vec<composer::Mark>,
        mentions: Vec<composer::Mention>,
        style: editor::ParagraphStyle,
    ) -> AnyElement {
        if self.has_paragraph {
            self.source.push_str(self.separator);
        }
        self.has_paragraph = true;
        self.separator = "\n";
        let start = self.source.len();
        self.source.push_str(&text);
        let id = self.next_id;
        self.next_id += 1;
        div()
            .id(SharedString::from(format!("{}-paragraph-{id}", self.id)))
            .test_support()
            .role(gpui_kit::Role::Paragraph)
            .aria_label(text.clone())
            .w_full()
            .min_w_0()
            .cursor_text()
            .child(AcceptedParagraph {
                text,
                marks,
                mentions,
                style,
                range: start..self.source.len(),
                frame: self.frame.clone(),
            })
            .into_any_element()
    }
}

fn paragraph_style(tag: &str, attrs: &str, native: bool, header: bool) -> editor::ParagraphStyle {
    let opening = format!("{tag}{attrs}");
    let rtl = composer::attribute(&opening, "dir") == Some("rtl");
    let mut alignment = if rtl {
        TextAlign::Right
    } else if header {
        TextAlign::Center
    } else {
        TextAlign::Left
    };
    for style in composer::attribute(&opening, "style")
        .unwrap_or("")
        .split(';')
    {
        if let Some(("text-align", value)) = style
            .split_once(':')
            .map(|(key, value)| (key.trim(), value.trim()))
        {
            alignment = match value {
                "center" => TextAlign::Center,
                "right" => TextAlign::Right,
                _ => TextAlign::Left,
            };
        }
    }
    editor::ParagraphStyle {
        font_size: px(match (native, tag) {
            (true, "h1") => 22.,
            (true, "h2") => 19.,
            (true, "h3") => 17.,
            (false, "h1") => 28.,
            (false, "h2") => 24.,
            (false, "h3") => 20.,
            (true, _) => 16.,
            _ => 14.,
        }),
        bold: header || matches!(tag, "h1" | "h2" | "h3"),
        code: tag == "pre" && !native,
        rtl,
        alignment,
    }
}

fn image_markers(source: &str, files: &[FileEntry]) -> Vec<(Range<usize>, FileEntry)> {
    let mut images = Vec::new();
    let mut cursor = 0;
    while let Some(start) = source[cursor..].find('<') {
        let start = cursor + start;
        let Some(end) = structured::tag_end(&source[start..]) else {
            break;
        };
        let end = start + end + 1;
        let opening = &source[start..end];
        let tag = opening[1..]
            .split(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/')
            .next()
            .unwrap_or("");
        if tag.eq_ignore_ascii_case("img")
            && let Some(id) = composer::attribute(opening, "data-reference-attachment")
                .and_then(|value| value.parse::<Uuid>().ok())
            && let Some(file) = files.iter().find(|file| file.id == id)
        {
            images.push((start..end, file.clone()));
        }
        cursor = end;
    }
    images
}

pub(super) fn without_attachment_links(source: &str, files: &[FileEntry]) -> String {
    let mut result = String::new();
    let mut remaining = source;
    while let Some(start) = remaining.find("<a ") {
        result.push_str(&remaining[..start]);
        remaining = &remaining[start..];
        let Some(end) = structured::tag_end(remaining) else {
            break;
        };
        let opening = &remaining[..=end];
        remaining = &remaining[end + 1..];
        if let Some(id) = composer::attribute(opening, "data-reference-attachment")
            .and_then(|value| value.parse::<Uuid>().ok())
            && files.iter().any(|file| file.id == id)
            && let Some((_, tail)) = remaining.split_once("</a>")
        {
            remaining = tail;
        } else {
            result.push_str(opening);
        }
    }
    result.push_str(remaining);
    result
}

fn native_source(source: &str, files: &[FileEntry]) -> String {
    let images = image_markers(source, files);
    if images.is_empty() {
        return structured::Document::native_display(source);
    }
    let mut prefix = "\u{e000}owned-image-".to_owned();
    while source.contains(&prefix) {
        prefix.push('-');
    }
    let mut projected = String::new();
    let mut cursor = 0;
    for (index, (range, _)) in images.iter().enumerate() {
        projected.push_str(&source[cursor..range.start]);
        projected.push_str(&format!("{prefix}{index}\u{e001}"));
        cursor = range.end;
    }
    projected.push_str(&source[cursor..]);
    projected = structured::Document::native_display(&projected);
    for (index, (range, _)) in images.iter().enumerate() {
        projected = projected.replace(&format!("{prefix}{index}\u{e001}"), &source[range.clone()]);
    }
    projected
}

fn sliced_marks(marks: &[composer::Mark], range: Range<usize>) -> Vec<composer::Mark> {
    marks
        .iter()
        .filter_map(|mark| {
            let start = mark.start.max(range.start);
            let end = mark.end.min(range.end);
            (start < end).then(|| composer::Mark {
                start: start - range.start,
                end: end - range.start,
                kind: mark.kind.clone(),
            })
        })
        .collect()
}

fn sliced_mentions(mentions: &[composer::Mention], range: Range<usize>) -> Vec<composer::Mention> {
    mentions
        .iter()
        .filter(|mention| mention.start >= range.start && mention.end <= range.end)
        .map(|mention| composer::Mention {
            start: mention.start - range.start,
            end: mention.end - range.start,
            ..mention.clone()
        })
        .collect()
}

fn container(tag: &str, children: Vec<AnyElement>, cx: &App) -> AnyElement {
    let mut view = div().flex().min_w_0().w_full();
    view = if tag == "tr" {
        view.flex_row().items_stretch()
    } else {
        view.flex_col()
    };
    if tag == "blockquote" {
        view = view.border_l_2().border_color(cx.theme().border).pl_3();
    }
    view.children(children).into_any_element()
}

impl Updates {
    pub(super) fn accepted_body(
        &self,
        id: SharedString,
        post: &ConversationPost,
        native: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(source) = post
            .html
            .as_deref()
            .or_else(|| (post.body_format != "markdown").then_some(post.body.as_str()))
        else {
            return TextView::markdown(id, post.body.clone())
                .style(super::post_text_style(native, cx))
                .selectable(true)
                .into_any_element();
        };
        let source = without_attachment_links(source, &post.files);
        let source = if native {
            native_source(&source, &post.files)
        } else {
            source
        };
        let document = structured::Document::new(&source);
        let frame = Rc::new(RefCell::new(None));
        let mut builder = Builder {
            frame: frame.clone(),
            source: String::new(),
            has_paragraph: false,
            separator: "\n",
            next_id: 0,
            id: id.clone(),
        };
        let children = document
            .nodes
            .iter()
            .map(|node| self.accepted_node(node, post, native, false, &mut builder, cx))
            .collect::<Vec<_>>();
        let mut content = div()
            .flex()
            .flex_col()
            .gap(px(if native { 8. } else { 10. }))
            .w_full()
            .min_w_0()
            .children(children);
        if native {
            content = content.font_family("Open Sans");
        }
        AcceptedBody {
            id,
            source: builder.source,
            frame,
            content: content.into_any_element(),
        }
        .into_any_element()
    }

    fn accepted_node(
        &self,
        node: &structured::Node,
        post: &ConversationPost,
        native: bool,
        header: bool,
        builder: &mut Builder,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            structured::Node::Text {
                tag, attrs, inner, ..
            } => {
                let (text, marks, mentions) = composer::from_html(inner);
                let body = builder.paragraph(
                    text,
                    marks,
                    mentions,
                    paragraph_style(tag, attrs, native, header),
                );
                if tag == "pre" {
                    div()
                        .bg(cx.theme().muted)
                        .rounded_lg()
                        .p_2()
                        .child(body)
                        .into_any_element()
                } else {
                    body
                }
            }
            structured::Node::Container {
                tag,
                attrs,
                children,
            } => {
                if tag == "table" {
                    let layout = structured::table_layout(children);
                    let mut row = None;
                    let content = layout
                        .cells
                        .iter()
                        .map(|cell| {
                            builder.separator = if row == Some(cell.row) { "\t" } else { "\n" };
                            row = Some(cell.row);
                            self.accepted_node(cell.node, post, native, header, builder, cx)
                        })
                        .collect();
                    return super::table_surface(&layout, content, cx);
                }
                if matches!(tag.as_str(), "ul" | "ol") {
                    let task = composer::attribute(&format!("{tag}{attrs}"), "data-type")
                        == Some("taskList");
                    let start = composer::attribute(&format!("{tag}{attrs}"), "start")
                        .and_then(|value| value.parse::<i64>().ok())
                        .unwrap_or(1);
                    let rows = children.iter().enumerate().map(|(index, child)| {
                        let checked = matches!(child, structured::Node::Container { attrs, .. }
                            if composer::attribute(&format!("li{attrs}"), "data-checked") == Some("true"));
                        let marker = if task { if checked { "☑".to_owned() } else { "☐".to_owned() } }
                            else if tag == "ol" { format!("{}.", start + index as i64) } else { "•".to_owned() };
                        let body = self.accepted_node(child, post, native, header, builder, cx);
                        div().flex().gap_2().w_full().min_w_0()
                            .child(div().min_w(px(22.)).text_right().child(marker)).child(body).into_any_element()
                    }).collect();
                    return container("ul", rows, cx);
                }
                let mut content = Vec::new();
                for (index, child) in children.iter().enumerate() {
                    if tag == "tr" && index > 0 {
                        builder.separator = "\t";
                    }
                    content.push(self.accepted_node(
                        child,
                        post,
                        native,
                        header || tag == "th",
                        builder,
                        cx,
                    ));
                }
                container(tag, content, cx)
            }
            structured::Node::Atom(source) => {
                let images = image_markers(source, &post.files);
                if !images.is_empty() {
                    let (text, marks, mentions) = composer::from_html(source);
                    let end = structured::tag_end(source).unwrap_or(0);
                    let opening = source.get(1..end).unwrap_or("");
                    let tag = opening.split_whitespace().next().unwrap_or("p");
                    let attrs = opening.get(tag.len()..).unwrap_or("");
                    let style = paragraph_style(tag, attrs, native, header);
                    let mut content = Vec::new();
                    let mut cursor = 0;
                    for (range, file) in images {
                        let offset = composer::from_html(&source[..range.start])
                            .0
                            .len()
                            .min(text.len());
                        if offset > cursor {
                            content.push(builder.paragraph(
                                text[cursor..offset].to_owned(),
                                sliced_marks(&marks, cursor..offset),
                                sliced_mentions(&mentions, cursor..offset),
                                style,
                            ));
                        }
                        let media_key =
                            SharedString::from(format!("{}-image-{}", builder.id, builder.next_id));
                        builder.next_id += 1;
                        content.push(self.accepted_image(media_key, &source[range], file, cx));
                        cursor = offset;
                    }
                    if cursor < text.len() {
                        content.push(builder.paragraph(
                            text[cursor..].to_owned(),
                            sliced_marks(&marks, cursor..text.len()),
                            sliced_mentions(&mentions, cursor..text.len()),
                            style,
                        ));
                    }
                    return div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .w_full()
                        .min_w_0()
                        .children(content)
                        .into_any_element();
                }
                if source.trim_start().starts_with("<hr") {
                    return div()
                        .h(px(1.))
                        .my_2()
                        .w_full()
                        .bg(cx.theme().border)
                        .into_any_element();
                }
                let id = SharedString::from(format!("{}-atom-{}", builder.id, builder.next_id));
                builder.next_id += 1;
                TextView::html(id, source.clone())
                    .style(super::post_text_style(native, cx))
                    .selectable(true)
                    .into_any_element()
            }
        }
    }

    pub(super) fn post_attachments(
        &self,
        post: &ConversationPost,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let embedded = image_markers(post.html.as_deref().unwrap_or(&post.body), &post.files);
        let editing = self
            .drafts
            .get(&self.editor)
            .filter(|draft| {
                self.rich_presentation() && self.expanded && draft.editing && draft.id == post.id
            })
            .and_then(|draft| draft.document.as_ref())
            .map(|document| document.media_ids())
            .unwrap_or_default();
        post.files
            .iter()
            .filter(|file| !editing.contains(&file.id))
            .filter(|file| !embedded.iter().any(|(_, image)| image.id == file.id))
            .map(|file| {
                if file.content_type.starts_with("image/") {
                    self.accepted_image(
                        format!("update-file-{}-{}", post.id, file.id).into(),
                        "",
                        file.clone(),
                        cx,
                    )
                } else {
                    self.accepted_document(file, cx)
                }
            })
            .collect()
    }

    fn load_document(&mut self, file: FileEntry, window: &mut Window, cx: &mut Context<Self>) {
        let id = file.id;
        if self.documents.contains_key(&id)
            || self.media_tasks.contains_key(&id)
            || !self.page.as_ref().is_some_and(|page| {
                page.posts
                    .iter()
                    .any(|post| post.files.iter().any(|f| f.id == id))
            })
        {
            return;
        }
        let (session, board, item, actor) =
            (self.session.clone(), self.board, self.item, self.actor);
        let executor = cx.background_executor().clone();
        let svg = cx.svg_renderer();
        self.media_tasks.insert(
            id,
            cx.spawn_in(window, async move |owner, cx| {
                let sample = match crate::session::read_item_file(
                    &session, board, item, id, &executor,
                )
                .await
                {
                    Ok(bytes) => {
                        executor
                            .spawn(async move {
                                crate::groups::files::document_sample(&file, bytes, svg)
                            })
                            .await
                    }
                    Err(_) => crate::groups::files::InlineDocument::Note(
                        "Preview unavailable. Open the attachment to retry.".into(),
                    ),
                };
                _ = owner.update(cx, |view, cx| {
                    if view.actor == actor {
                        view.documents.insert(id, sample);
                        view.media_tasks.remove(&id);
                        cx.notify();
                    }
                });
            }),
        );
    }

    pub(super) fn accepted_document(&self, file: &FileEntry, cx: &mut Context<Self>) -> AnyElement {
        use crate::groups::files::{InlineDocument, format_file_size, inline_document};
        let id = file.id;
        let mut body = div()
            .id(SharedString::from(format!("inline-document-{id}")))
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap_2()
            .p_2();
        let mut hint = "Click to preview".to_owned();
        match self.documents.get(&id) {
            Some(InlineDocument::Page(image, count)) => {
                hint = format!("1 / {count} · Click to preview");
                body = body.child(
                    gpui_kit::img(image.clone())
                        .w_full()
                        .h(px(295.))
                        .object_fit(gpui_kit::ObjectFit::Contain),
                );
            }
            Some(InlineDocument::Text(text)) => {
                let excerpt = text.chars().take(4096).collect::<String>();
                body = body.child(
                    div()
                        .w_full()
                        .max_h(px(208.))
                        .overflow_hidden()
                        .whitespace_normal()
                        .text_sm()
                        .child(excerpt),
                );
            }
            Some(InlineDocument::Note(note)) => body = body.child(note.clone()),
            None if inline_document(file) => {
                body = body.child(Spinner::new());
                if !self.media_tasks.contains_key(&id) {
                    let owner = cx.weak_entity();
                    let pending = file.clone();
                    body = body.on_prepaint(move |bounds, w, _| {
                        let visible = bounds.intersect(&w.content_mask().bounds);
                        if visible.size.width <= px(0.) || visible.size.height <= px(0.) {
                            return;
                        }
                        let owner = owner.clone();
                        let file = pending.clone();
                        w.on_next_frame(move |w, cx| {
                            _ = owner.update(cx, |view, cx| view.load_document(file, w, cx));
                        });
                    });
                }
            }
            None => {}
        }
        let file = file.clone();
        let caption = div()
            .flex()
            .items_center()
            .gap_2()
            .child(super::paperclip(26.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(file.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{} · {hint}", format_file_size(file.size))),
                    ),
            )
            .child("↗");
        Button::new(SharedString::from(format!(
            "update-file-{}-{id}",
            file.post_id.unwrap_or_default()
        )))
        .outline()
        .h_auto()
        .w_full()
        .min_w_0()
        .accessibility_label(format!("Open attachment {}", file.name))
        .child(body.child(caption))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(UpdatesEvent::OpenFile(file.clone()))))
        .into_any_element()
    }

    fn accepted_image(
        &self,
        key: SharedString,
        source: &str,
        file: FileEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = file.id;
        let width = composer::attribute(source, "width")
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(480.)
            .clamp(1., 1200.);
        let mut media = div()
            .id(key.clone())
            .test_support()
            .w(px(width))
            .max_w_full()
            .min_w_0();
        if let Some(Some((image, ratio))) = self.media_images.get(&id) {
            media = media.aspect_ratio(*ratio).child(
                gpui_kit::img(image.clone())
                    .w_full()
                    .h_full()
                    .object_fit(gpui_kit::ObjectFit::Contain)
                    .rounded_lg(),
            );
        } else if self.media_tasks.contains_key(&id) || !self.media_images.contains_key(&id) {
            media = media.min_h(px(48.)).child(Spinner::new());
        } else {
            media = media.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Image preview unavailable"),
            );
        }
        if !self.media_images.contains_key(&id) && !self.media_tasks.contains_key(&id) {
            let owner: WeakEntity<Self> = cx.entity().downgrade();
            let pending = file.clone();
            media = media.on_prepaint(move |bounds, window, _| {
                let visible = bounds.intersect(&window.content_mask().bounds);
                if visible.size.width <= px(0.) || visible.size.height <= px(0.) {
                    return;
                }
                let owner = owner.clone();
                let file = pending.clone();
                window.on_next_frame(move |window, cx| {
                    let _ =
                        owner.update(cx, |view, cx| view.ensure_accepted_image(file, window, cx));
                });
            });
        }
        let label = format!("Open attachment {}", file.name);
        Button::new(SharedString::from(format!("{key}-open")))
            .ghost()
            .p_0()
            .h_auto()
            .w_auto()
            .max_w_full()
            .accessibility_label(label)
            .child(media)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(UpdatesEvent::OpenFile(file.clone()))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{
        AnyWindowHandle, AppContext, Entity, Render, TestAppContext, WindowBounds, WindowOptions,
        point,
    };

    struct Probe {
        updates: Entity<Updates>,
        post: ConversationPost,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let body = self.updates.update(cx, |updates, cx| {
                updates.accepted_body("accepted-probe".into(), &self.post, false, cx)
            });
            div().p_4().w(px(600.)).child(body)
        }
    }

    fn visit(source: &str, cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.update(gpui_kit::init);
        let source = source.to_owned();
        let (window, _) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Point::default(),
                        size(px(640.), px(700.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    let updates = cx.new(|cx| {
                        Updates::new(
                            crate::session::Session::unavailable(),
                            Uuid::from_u128(1),
                            Uuid::from_u128(2),
                            window,
                            cx,
                        )
                    });
                    cx.new(|_| Probe {
                        updates,
                        post: ConversationPost {
                            id: Uuid::from_u128(3),
                            parent_id: None,
                            author_id: Uuid::from_u128(4),
                            author_name: "Author".into(),
                            body: source.clone(),
                            html: Some(source),
                            body_format: "editor".into(),
                            mention_ids: Vec::new(),
                            files: Vec::new(),
                            created_at: String::new(),
                            edited: false,
                            pinned: false,
                            can_edit: false,
                            historical: false,
                            reactions: Vec::new(),
                            reply_count: 0,
                        },
                    })
                },
            )
            .unwrap()
        });
        cx.run_until_parked();
        window
    }

    #[gpui_kit::test]
    fn accepted_sizes_and_cross_paragraph_selection_use_the_same_glyph_geometry(
        cx: &mut TestAppContext,
    ) {
        let window = visit(
            "<p>Normal <span style=\"font-size:28px\">Huge</span></p><p>Next</p><table><tr><td><p>A</p></td><td><p>B</p></td></tr></table>",
            cx,
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let first = window.find("accepted-probe-paragraph-0").bounds();
            let second = window.find("accepted-probe-paragraph-1").bounds();
            assert_eq!(first.size.height, px(42.));
            assert_eq!(second.size.height, px(21.));
            let start = point(first.left() + px(0.5), first.top() + px(21.));
            let last_cell = window.find("accepted-probe-paragraph-3").bounds();
            let end = point(last_cell.left() + px(30.), last_cell.top() + px(10.));
            window.drag(start, end, cx);
            window.render_frame(cx);
            assert_eq!(
                gpui_kit::base::TextSelection::selected_text(window, cx),
                "Normal Huge\nNext\nA\tB"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn aligned_link_only_opens_from_its_actual_glyph_target(cx: &mut TestAppContext) {
        let window = visit(
            "<p style=\"text-align:center\"><a href=\"https://example.invalid/update\">Centered link</a></p>",
            cx,
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click_at("accepted-probe-paragraph-0", point(px(5.), px(10.)), cx);
        })
        .unwrap();
        assert_eq!(cx.opened_url(), None);
        cx.update_window(window, |_, window, cx| {
            window.click("accepted-probe-paragraph-0", cx);
        })
        .unwrap();
        assert_eq!(
            cx.opened_url(),
            Some("https://example.invalid/update".to_owned())
        );
    }

    #[gpui_kit::test]
    fn accepted_multi_click_selects_complete_words_and_paragraphs_across_style_boundaries(
        cx: &mut TestAppContext,
    ) {
        let window = visit(
            "<p><strong>co</strong><span style=\"font-size:28px\">operate</span> again</p>",
            cx,
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let options = gpui_kit::test::ClickOptions::new().with_offset(point(px(5.), px(28.)));
            window.click_with_options("accepted-probe-paragraph-0", options.with_count(2), cx);
            assert_eq!(
                gpui_kit::base::TextSelection::selected_text(window, cx),
                "cooperate"
            );
            window.click_with_options("accepted-probe-paragraph-0", options.with_count(3), cx);
            assert_eq!(
                gpui_kit::base::TextSelection::selected_text(window, cx),
                "cooperate again"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn accepted_empty_table_cells_keep_all_three_columns_and_three_rows(cx: &mut TestAppContext) {
        let row = "<tr><td><p></p></td><td><p></p></td><td><p></p></td></tr>";
        let window = visit(
            &format!("<table><tbody>{row}{row}{row}</tbody></table>"),
            cx,
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let cells = (0..9)
                .map(|index| {
                    window
                        .find(SharedString::from(format!(
                            "accepted-probe-paragraph-{index}"
                        )))
                        .bounds()
                })
                .collect::<Vec<_>>();
            assert!(
                cells
                    .iter()
                    .all(|cell| cell.size.width > px(100.) && cell.size.height >= px(21.))
            );
            assert!((cells[0].size.width - cells[1].size.width).abs() < px(1.));
            assert!((cells[1].size.width - cells[2].size.width).abs() < px(1.));
            assert!(cells[0].left() < cells[1].left() && cells[1].left() < cells[2].left());
            assert_eq!(cells[0].top(), cells[2].top());
            assert!(cells[3].top() - cells[0].top() >= px(34.));
            assert!(cells[6].top() - cells[3].top() >= px(34.));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn accepted_merged_table_columns_align_with_the_following_three_cell_row(
        cx: &mut TestAppContext,
    ) {
        let window = visit(
            "<table><tbody><tr><th colspan=\"2\"><p>A</p></th><th><p>B</p></th></tr><tr><td><p>C</p></td><td><p>D</p></td><td><p>E</p></td></tr></tbody></table>",
            cx,
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let cells = (0..5)
                .map(|index| {
                    window
                        .find(SharedString::from(format!(
                            "accepted-probe-paragraph-{index}"
                        )))
                        .bounds()
                })
                .collect::<Vec<_>>();
            assert_eq!(cells[0].left(), cells[2].left());
            assert_eq!(cells[1].left(), cells[4].left());
            let unit = cells[3].left() - cells[2].left();
            assert!((cells[1].left() - cells[0].left() - unit * 2.).abs() < px(1.));
            assert!(cells[2].top() > cells[0].top());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn accepted_rowspan_and_fixed_column_widths_share_table_placement(cx: &mut TestAppContext) {
        let window = visit(
            "<table><tbody><tr><td rowspan=\"2\" colwidth=\"120\"><p>A</p></td><td colwidth=\"240\"><p>B</p></td></tr><tr><td><p>C</p></td></tr></tbody></table>",
            cx,
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let a = window.find("accepted-probe-paragraph-0").bounds();
            let b = window.find("accepted-probe-paragraph-1").bounds();
            let c = window.find("accepted-probe-paragraph-2").bounds();
            assert!((b.left() - a.left() - px(120.)).abs() < px(1.));
            assert_eq!(b.left(), c.left());
            assert!((b.size.width - a.size.width - px(120.)).abs() < px(1.));
            assert!(c.top() > b.top());
        })
        .unwrap();
    }

    #[test]
    fn splitting_an_inline_owned_image_preserves_surrounding_size_and_mention_ranges() {
        let source = "<p><span style=\"font-size:28px\">Before <img data-reference-attachment=\"00000000-0000-0000-0000-000000000021\"> after</span></p>";
        let file = FileEntry::new(
            Uuid::from_u128(33),
            "image.png".into(),
            1,
            "image/png".into(),
            Uuid::from_u128(1),
            String::new(),
            Some(Uuid::from_u128(2)),
            true,
        );
        let images = image_markers(source, &[file]);
        assert_eq!(images.len(), 1);
        let (text, marks, _) = composer::from_html(source);
        let offset = composer::from_html(&source[..images[0].0.start]).0.len();
        assert_eq!(&text[..offset], "Before ");
        assert_eq!(&text[offset..], " after");
        assert!(
            sliced_marks(&marks, offset..text.len())
                .iter()
                .any(|mark| mark.kind == composer::MarkKind::Size(28) && mark.start == 0)
        );
    }

    #[test]
    fn native_projection_preserves_owned_images_and_keeps_its_existing_typography_rules() {
        let id = Uuid::from_u128(33);
        let file = FileEntry::new(
            id,
            "image.png".into(),
            1,
            "image/png".into(),
            Uuid::from_u128(1),
            String::new(),
            Some(Uuid::from_u128(2)),
            true,
        );
        let source = format!(
            "<p>Before <span style=\"font-size:28px\">Huge</span><img data-reference-attachment=\"{id}\"> After</p>"
        );
        let projection = native_source(&source, &[file]);
        assert!(projection.contains(&format!("<img data-reference-attachment=\"{id}\">")));
        assert!(projection.contains("Before Huge"));
        assert!(projection.contains(" After"));
        assert!(!projection.contains("font-size"));
    }
}
