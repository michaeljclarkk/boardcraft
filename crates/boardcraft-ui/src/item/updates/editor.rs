//! The update editor's native paragraph presentation. Sized runs share their
//! measured glyph geometry with pointer, caret, selection and platform IME.
//! Text/token editing remains in the retained Kit TextareaState.
use super::composer;
use super::{Mark, MarkKind, Mention, Updates};
use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    App, AvailableSpace, Bounds, Context, Element, ElementId, Entity, EntityInputHandler,
    Focusable, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ShapedLine, SharedString, Style,
    TextAlign, TextRun, UTF16Selection, Window, point, px, size,
};
use std::{ops::Range, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Position {
    pub block: Uuid,
    pub offset: usize,
}

pub(super) struct Composition {
    pub original: Range<usize>,
    pub remembered: bool,
}

// IME commits arrive from Kit as a whole-buffer edit. Keep the actual original
// replacement boundary so repeated text does not move the edit to another run.
pub(super) fn composition_edit(
    old: &str,
    new: &str,
    original: Range<usize>,
) -> (Range<usize>, usize) {
    let mut start = original.start.min(old.len());
    while !old.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = original.end.min(old.len()).max(start);
    while !old.is_char_boundary(end) {
        end += 1;
    }
    let original = start..end;
    let prefix = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum::<usize>()
        .min(original.start);
    let suffix = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix.min(new.len())..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum::<usize>()
        .min(old.len().saturating_sub(original.end));
    let end = old.len() - suffix;
    (prefix..end, new.len().saturating_sub(prefix + suffix))
}

struct DocumentBlock {
    id: Uuid,
    text: String,
    start: usize,
    length: usize,
}

struct DocumentText {
    text: String,
    blocks: Vec<DocumentBlock>,
}

impl DocumentText {
    fn position(&self, offset: usize, right: bool) -> Option<Position> {
        let block = self
            .blocks
            .iter()
            .find(|block| offset <= block.start + block.length)
            .or_else(|| self.blocks.last())?;
        Some(Position {
            block: block.id,
            offset: utf16_byte(&block.text, offset.saturating_sub(block.start), right),
        })
    }

    fn offset(&self, position: Position) -> Option<usize> {
        let block = self
            .blocks
            .iter()
            .find(|block| block.id == position.block)?;
        Some(block.start + block.text.get(..position.offset)?.encode_utf16().count())
    }

    fn block(&self, id: Uuid) -> Option<&DocumentBlock> {
        self.blocks.iter().find(|block| block.id == id)
    }
}

#[derive(Clone)]
struct Piece {
    bytes: Range<usize>,
    line: ShapedLine,
    font_size: Pixels,
    run: TextRun,
    origin: Point<Pixels>,
    height: Pixels,
    row_top: Pixels,
    row_height: Pixels,
}

#[derive(Clone, Default)]
pub(super) struct Geometry {
    pieces: Vec<Piece>,
    pub bounds: Bounds<Pixels>,
    length: usize,
    height: Pixels,
    tail: Point<Pixels>,
    tail_height: Pixels,
    graphemes: Vec<usize>,
    tokens: Vec<Range<usize>>,
}

impl Geometry {
    pub(super) fn height(&self) -> Pixels {
        self.height
    }

    pub(super) fn text_bounds(&self) -> Vec<Bounds<Pixels>> {
        self.pieces
            .iter()
            .map(|piece| {
                Bounds::new(
                    self.bounds.origin + piece.origin,
                    size(piece.line.width(), piece.height),
                )
            })
            .collect()
    }

    pub(super) fn range_bounds(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        self.pieces
            .iter()
            .filter_map(|piece| {
                let start = piece.bytes.start.max(range.start);
                let end = piece.bytes.end.min(range.end);
                if start >= end {
                    return None;
                }
                let x = piece.line.x_for_index(start - piece.bytes.start);
                let end_x = piece.line.x_for_index(end - piece.bytes.start);
                Some(Bounds::new(
                    self.bounds.origin + piece.origin + point(x, px(0.)),
                    size(end_x - x, piece.height),
                ))
            })
            .collect()
    }

    pub(super) fn selection_pieces(
        &self,
        text: &str,
    ) -> Vec<(SharedString, Pixels, TextRun, Bounds<Pixels>)> {
        self.pieces
            .iter()
            .map(|piece| {
                (
                    SharedString::from(text[piece.bytes.clone()].to_owned()),
                    piece.font_size,
                    piece.run.clone(),
                    Bounds::new(
                        self.bounds.origin + piece.origin,
                        size(piece.line.width(), piece.height),
                    ),
                )
            })
            .collect()
    }

    pub(super) fn paint_background(&self, window: &mut Window, cx: &mut App) {
        for piece in &self.pieces {
            let _ = piece.line.paint_background(
                self.bounds.origin + piece.origin,
                piece.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }

    pub(super) fn paint_foreground(&self, window: &mut Window, cx: &mut App) {
        for piece in &self.pieces {
            let _ = piece.line.paint(
                self.bounds.origin + piece.origin,
                piece.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }

    fn snap(&self, offset: usize, position: Point<Pixels>) -> usize {
        let (before, after) = if let Some(token) = self
            .tokens
            .iter()
            .find(|token| token.start < offset && offset < token.end)
        {
            (token.start, token.end)
        } else {
            let next = self
                .graphemes
                .partition_point(|boundary| *boundary < offset);
            if self.graphemes.get(next) == Some(&offset) {
                return offset;
            }
            (
                next.checked_sub(1)
                    .and_then(|index| self.graphemes.get(index))
                    .copied()
                    .unwrap_or(0),
                self.graphemes.get(next).copied().unwrap_or(self.length),
            )
        };
        let distance = |offset| {
            let point = self.caret(offset).center();
            f32::from((point.x - position.x).abs()) + f32::from((point.y - position.y).abs())
        };
        if distance(before) <= distance(after) {
            before
        } else {
            after
        }
    }

    pub(super) fn index(&self, position: Point<Pixels>) -> usize {
        let absolute = position;
        let position = position - self.bounds.origin;
        if self
            .pieces
            .last()
            .is_some_and(|piece| self.tail.y > piece.row_top && position.y >= self.tail.y)
        {
            return self.length;
        }
        let row = self.pieces.iter().min_by(|left, right| {
            let distance = |piece: &Piece| {
                let center = piece.row_top + piece.row_height / 2.;
                f32::from((position.y - center).abs())
            };
            distance(left).total_cmp(&distance(right))
        });
        let Some(row) = row else {
            return 0;
        };
        let mut pieces: Vec<_> = self
            .pieces
            .iter()
            .filter(|piece| piece.row_top == row.row_top)
            .collect();
        pieces
            .sort_by(|left, right| f32::from(left.origin.x).total_cmp(&f32::from(right.origin.x)));
        for piece in &pieces {
            if position.x <= piece.origin.x + piece.line.width() {
                return self.snap(
                    piece.bytes.start + piece.line.closest_index_for_x(position.x - piece.origin.x),
                    absolute,
                );
            }
        }
        self.snap(
            pieces.last().map_or(self.length, |piece| piece.bytes.end),
            absolute,
        )
    }

    pub(super) fn caret(&self, offset: usize) -> Bounds<Pixels> {
        if offset == self.length {
            return Bounds::new(
                self.bounds.origin + self.tail,
                size(px(1.), self.tail_height),
            );
        }
        let piece = self
            .pieces
            .iter()
            .find(|piece| piece.bytes.start <= offset && offset < piece.bytes.end)
            .or_else(|| {
                self.pieces
                    .iter()
                    .rev()
                    .find(|piece| piece.bytes.end <= offset)
            });
        if let Some(piece) = piece {
            let at = offset
                .saturating_sub(piece.bytes.start)
                .min(piece.line.len());
            Bounds::new(
                self.bounds.origin + piece.origin + point(piece.line.x_for_index(at), px(0.)),
                size(px(1.), piece.height),
            )
        } else {
            Bounds::new(self.bounds.origin, size(px(1.), px(21.)))
        }
    }

    pub(super) fn selected(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        self.pieces
            .iter()
            .filter_map(|piece| {
                let start = piece.bytes.start.max(range.start);
                let end = piece.bytes.end.min(range.end);
                if start >= end {
                    return None;
                }
                let x = piece.line.x_for_index(start - piece.bytes.start);
                let end_x = piece.line.x_for_index(end - piece.bytes.start);
                Some(Bounds::new(
                    self.bounds.origin + point(piece.origin.x + x, piece.row_top),
                    size(end_x - x, piece.row_height),
                ))
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
pub(super) struct ParagraphStyle {
    pub font_size: Pixels,
    pub bold: bool,
    pub code: bool,
    pub rtl: bool,
    pub alignment: TextAlign,
}

pub(super) fn shape_text(
    text: &str,
    marks: &[Mark],
    mentions: &[Mention],
    style: ParagraphStyle,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Geometry {
    ParagraphShape {
        text,
        marks,
        mentions,
        font_size: style.font_size,
        bold: style.bold,
        code: style.code,
        rtl: style.rtl,
        alignment: style.alignment,
    }
    .shape(width, window, cx)
}

struct ParagraphShape<'a> {
    text: &'a str,
    marks: &'a [Mark],
    mentions: &'a [Mention],
    font_size: Pixels,
    bold: bool,
    code: bool,
    rtl: bool,
    alignment: TextAlign,
}

#[derive(Clone)]
pub(super) struct Paragraph {
    pub owner: Entity<Updates>,
    pub key: String,
    pub generation: Uuid,
    pub id: Uuid,
    pub text: String,
    pub placeholder: Option<String>,
    pub marks: Vec<Mark>,
    pub mentions: Vec<Mention>,
    pub font_size: Pixels,
    pub bold: bool,
    pub code: bool,
    pub rtl: bool,
    pub alignment: TextAlign,
    pub active: bool,
    pub disabled: bool,
}

impl Paragraph {
    fn shape(&self, width: Pixels, window: &mut Window, cx: &mut App) -> Geometry {
        shape_text(
            &self.text,
            &self.marks,
            &self.mentions,
            ParagraphStyle {
                font_size: self.font_size,
                bold: self.bold,
                code: self.code,
                rtl: self.rtl,
                alignment: self.alignment,
            },
            width,
            window,
            cx,
        )
    }
}

impl ParagraphShape<'_> {
    fn shape(&self, width: Pixels, window: &mut Window, cx: &mut App) -> Geometry {
        let mut bounds = vec![0, self.text.len()];
        for mark in self
            .marks
            .iter()
            .filter(|mark| mark.kind != MarkKind::AcceptedText)
        {
            bounds.extend([mark.start, mark.end]);
        }
        for mention in self.mentions {
            bounds.extend([mention.start, mention.end]);
        }
        let graphemes: Vec<_> = self
            .text
            .grapheme_indices(true)
            .map(|(offset, _)| offset)
            .chain(std::iter::once(self.text.len()))
            .collect();
        for (i, grapheme) in self.text.grapheme_indices(true) {
            if grapheme.chars().all(char::is_whitespace) {
                bounds.extend([i, i + grapheme.len()]);
            }
        }
        bounds.retain(|i| graphemes.binary_search(i).is_ok());
        bounds.sort_unstable();
        bounds.dedup();
        let mut pieces: Vec<Piece> = Vec::new();
        let mut x = px(0.);
        let mut y = px(0.);
        let mut row_height = self.font_size * 1.5;
        let mut row_start = 0;
        let finish =
            |pieces: &mut Vec<Piece>, row_start, x: Pixels, y: Pixels, row_height: Pixels| {
                let shift = match self.alignment {
                    TextAlign::Center => (width - x).max(px(0.)) / 2.,
                    TextAlign::Right => (width - x).max(px(0.)),
                    _ => px(0.),
                };
                let baseline = pieces[row_start..]
                    .iter()
                    .map(|piece| {
                        piece.line.ascent
                            + (piece.height - piece.line.ascent - piece.line.descent) / 2.
                    })
                    .fold(px(0.), Pixels::max);
                for piece in &mut pieces[row_start..] {
                    piece.origin.x = shift
                        + if self.rtl {
                            x - piece.origin.x - piece.line.width()
                        } else {
                            piece.origin.x
                        };
                    let piece_baseline = piece.line.ascent
                        + (piece.height - piece.line.ascent - piece.line.descent) / 2.;
                    piece.origin.y = y + baseline - piece_baseline;
                    piece.row_top = y;
                    piece.row_height = row_height;
                }
            };
        for pair in bounds.windows(2) {
            let range = pair[0]..pair[1];
            let text = &self.text[range.clone()];
            if text == "\n" || text == "\r\n" {
                finish(&mut pieces, row_start, x, y, row_height);
                y += row_height;
                x = px(0.);
                row_start = pieces.len();
                row_height = self.font_size * 1.5;
                continue;
            }
            let mut font = window.text_style().font();
            if self.code {
                font.family = "monospace".into();
            }
            if self.bold {
                font.weight = gpui_kit::FontWeight::BOLD;
            }
            let mut run = TextRun {
                len: text.len(),
                font,
                color: window.text_style().color,
                ..Default::default()
            };
            let mut font_size = self.font_size;
            for mark in self
                .marks
                .iter()
                .filter(|mark| mark.start <= range.start && mark.end >= range.end)
            {
                if let MarkKind::Size(value) = mark.kind {
                    font_size = px(f32::from(value));
                }
                let style = mark.kind.style(cx.theme().primary, cx.theme().muted);
                if let Some(weight) = style.font_weight {
                    run.font.weight = weight;
                }
                if let Some(style) = style.font_style {
                    run.font.style = style;
                }
                if let Some(color) = style.color {
                    run.color = color;
                }
                run.background_color = style.background_color.or(run.background_color);
                run.underline = style.underline.or(run.underline);
                run.strikethrough = style.strikethrough.or(run.strikethrough);
            }
            if self
                .mentions
                .iter()
                .any(|mention| mention.start <= range.start && mention.end >= range.end)
            {
                run.color = cx.theme().primary;
                run.background_color = Some(cx.theme().muted);
            }
            let line = window.text_system().shape_line(
                SharedString::from(text.to_owned()),
                font_size,
                &[run.clone()],
                None,
            );
            let height = font_size * 1.5;
            let mut fragments = Vec::new();
            if line.width() > width {
                let mut cursor = line.cursor();
                let mut start = 0;
                let mut previous = 0;
                for end in text
                    .grapheme_indices(true)
                    .skip(1)
                    .map(|(offset, _)| offset)
                    .chain(std::iter::once(text.len()))
                {
                    if previous > start && line.x_for_index(end) - line.x_for_index(start) > width {
                        fragments.push((start..previous, cursor.take_until(previous)));
                        start = previous;
                    }
                    previous = end;
                }
                if start < text.len() {
                    fragments.push((start..text.len(), cursor.take_until(text.len())));
                }
            } else {
                fragments.push((0..text.len(), line));
            }
            for (fragment, line) in fragments {
                if x > px(0.) && x + line.width() > width {
                    finish(&mut pieces, row_start, x, y, row_height);
                    y += row_height;
                    x = px(0.);
                    row_start = pieces.len();
                    row_height = self.font_size * 1.5;
                }
                row_height = row_height.max(height);
                pieces.push(Piece {
                    bytes: range.start + fragment.start..range.start + fragment.end,
                    font_size,
                    run: TextRun {
                        len: fragment.len(),
                        ..run.clone()
                    },
                    origin: point(x, y),
                    height,
                    line,
                    row_top: y,
                    row_height,
                });
                x += pieces.last().unwrap().line.width();
            }
        }
        finish(&mut pieces, row_start, x, y, row_height);
        let tail = if self.rtl && !self.text.ends_with('\n') {
            pieces.last().map_or(point(width, y), |piece| {
                piece.origin + point(piece.line.x_for_index(piece.line.len()), px(0.))
            })
        } else {
            point(
                x + match self.alignment {
                    TextAlign::Center => (width - x).max(px(0.)) / 2.,
                    TextAlign::Right => (width - x).max(px(0.)),
                    _ => px(0.),
                },
                y,
            )
        };
        Geometry {
            pieces,
            length: self.text.len(),
            height: y + row_height,
            tail,
            tail_height: row_height,
            graphemes,
            tokens: self
                .mentions
                .iter()
                .map(|mention| mention.start..mention.end)
                .collect(),
            ..Default::default()
        }
    }
}

impl Element for Paragraph {
    type RequestLayoutState = ();
    type PrepaintState = (Rc<Geometry>, Hitbox);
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
        let style = Style {
            flex_grow: 1.,
            ..Default::default()
        };
        (
            window.request_measured_layout(style, move |known, available, window, cx| {
                let width = known.width.unwrap_or_else(|| match available.width {
                    AvailableSpace::Definite(width) => width,
                    _ => px(600.),
                });
                let geometry = paragraph.shape(width.max(px(1.)), window, cx);
                size(width, geometry.height.max(px(21.)))
            }),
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
        let mut geometry = self.shape(bounds.size.width.max(px(1.)), window, cx);
        geometry.bounds = bounds;
        let geometry = Rc::new(geometry);
        self.owner.update(cx, |view, _| {
            view.block_geometries.insert(self.id, geometry.clone());
        });
        if self.active {
            self.owner
                .update(cx, |view, _| view.editor_geometry = Some(geometry.clone()));
        }
        (
            geometry,
            window.insert_hitbox(bounds, HitboxBehavior::Normal),
        )
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (geometry, hitbox) = state;
        let (selection, reversed, focused, document_selected) = {
            let view = self.owner.read(cx);
            let input = view
                .controls
                .get(&self.key)
                .map(|control| &control.input)
                .unwrap_or(&view.input)
                .read(cx);
            let focus = input.focus_handle(cx);
            (
                input.selected_range(),
                input.is_selection_reversed(),
                focus.is_focused(window),
                (view.editor == self.key)
                    .then(|| view.document_selection_range(self.id))
                    .flatten(),
            )
        };
        if self.text.is_empty() {
            if let Some(placeholder) = &self.placeholder {
                let line = window.text_system().shape_line(
                    placeholder.clone().into(),
                    self.font_size,
                    &[TextRun {
                        len: placeholder.len(),
                        font: window.text_style().font(),
                        color: cx.theme().muted_foreground,
                        ..Default::default()
                    }],
                    None,
                );
                let _ = line.paint(
                    bounds.origin,
                    self.font_size * 1.5,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
        geometry.paint_background(window, cx);
        if self.active || document_selected.is_some() {
            for selected in geometry.selected(
                document_selected
                    .clone()
                    .unwrap_or_else(|| selection.clone()),
            ) {
                window.paint_quad(gpui_kit::fill(selected, cx.theme().selection));
            }
        }
        geometry.paint_foreground(window, cx);
        if self.active
            && document_selected.is_none()
            && focused
            && selection.is_empty()
            && !self.disabled
        {
            window.paint_quad(gpui_kit::fill(
                geometry.caret(if reversed {
                    selection.start
                } else {
                    selection.end
                }),
                cx.theme().foreground,
            ));
        }
        let owner = self.owner.clone();
        let key = self.key.clone();
        let generation = self.generation;
        let id = self.id;
        let disabled = self.disabled;
        let geometry = geometry.clone();
        let mouse_geometry = geometry.clone();
        let text = self.text.clone();
        let drag_hitbox = hitbox.clone();
        let hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if !phase.bubble()
                || !hitbox.is_hovered(window)
                || event.button != MouseButton::Left
                || disabled
            {
                return;
            }
            let offset = mouse_geometry.index(event.position);
            owner.update(cx, |view, cx| {
                if !view
                    .drafts
                    .get(&key)
                    .is_some_and(|draft| draft.id == generation)
                {
                    return;
                }
                if view.editor != key {
                    view.activate_composer(&key, window, cx);
                }
                view.finish_composition(window, cx);
                view.active_marks.clear();
                if let Some(history) = view.histories.get_mut(&view.editor) {
                    history.typing = None;
                }
                let was_active = view
                    .drafts
                    .get(&view.editor)
                    .and_then(|draft| draft.document.as_ref())
                    .is_some_and(|document| document.active == id);
                if event.modifiers.shift && !was_active {
                    let current = view.drafts[&view.editor].document.as_ref().unwrap().active;
                    let anchor = view
                        .editor_selection
                        .map(|selection| selection.0)
                        .unwrap_or_else(|| {
                            let input = view.input.read(cx);
                            let range = input.selected_range();
                            Position {
                                block: current,
                                offset: if input.is_selection_reversed() {
                                    range.end
                                } else {
                                    range.start
                                },
                            }
                        });
                    view.editor_selection = Some((anchor, Position { block: id, offset }));
                    view.editor_drag_anchor = Some(anchor);
                    cx.notify();
                    return;
                }
                if !was_active {
                    view.select_block(id, window, cx);
                }
                let anchor = if event.modifiers.shift && was_active {
                    let input = view.input.read(cx);
                    let range = input.selected_range();
                    if input.is_selection_reversed() {
                        range.end
                    } else {
                        range.start
                    }
                } else {
                    offset
                };
                view.editor_selection = None;
                view.editor_drag_anchor = Some(Position {
                    block: id,
                    offset: anchor,
                });
                view.input.update(cx, |input, cx| {
                    let selected = if event.click_count >= 3 {
                        0..text.len()
                    } else if event.click_count == 2 {
                        let at = offset.min(text.len());
                        let mut start = at;
                        let mut end = at;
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
                        let selected_kind = text[at..]
                            .graphemes(true)
                            .next()
                            .or_else(|| text[..at].graphemes(true).next_back())
                            .map(kind);
                        while let Some((index, grapheme)) =
                            text[..start].grapheme_indices(true).next_back()
                        {
                            if Some(kind(grapheme)) != selected_kind {
                                break;
                            }
                            start = index;
                        }
                        while let Some(grapheme) = text[end..].graphemes(true).next() {
                            if Some(kind(grapheme)) != selected_kind {
                                break;
                            }
                            end += grapheme.len();
                        }
                        start..end
                    } else {
                        anchor.min(offset)..anchor.max(offset)
                    };
                    input.set_selected_range_with_direction(selected, offset < anchor, cx);
                    input.focus(window, cx);
                });
                let selected = view.input.read(cx).selected_range();
                if !selected.is_empty() {
                    let start = Position {
                        block: id,
                        offset: selected.start,
                    };
                    let end = Position {
                        block: id,
                        offset: selected.end,
                    };
                    view.editor_selection = Some(if view.input.read(cx).is_selection_reversed() {
                        (end, start)
                    } else {
                        (start, end)
                    });
                }
                view.notify_document_selection(window, cx);
                view.session.request_virtual_keyboard(window);
                cx.notify();
            });
            cx.stop_propagation();
        });
        let owner = self.owner.clone();
        let key = self.key.clone();
        let id = self.id;
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if !phase.bubble() || !event.dragging() || !drag_hitbox.is_hovered(window) || disabled {
                return;
            }
            let offset = geometry.index(event.position);
            owner.update(cx, |view, cx| {
                if view.editor != key
                    || !view
                        .drafts
                        .get(&key)
                        .is_some_and(|draft| draft.id == generation)
                {
                    return;
                }
                if let Some(anchor) = view.editor_drag_anchor {
                    if anchor.block != id {
                        view.editor_selection = Some((anchor, Position { block: id, offset }));
                    } else {
                        view.editor_selection = None;
                        view.input.update(cx, |input, cx| {
                            input.set_selected_range_with_direction(
                                anchor.offset.min(offset)..anchor.offset.max(offset),
                                offset < anchor.offset,
                                cx,
                            )
                        });
                    }
                    cx.notify();
                    view.notify_document_selection(window, cx);
                }
            });
        });
        let owner = self.owner.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase.bubble() && event.button == MouseButton::Left {
                owner.update(cx, |view, _| view.editor_drag_anchor = None);
            }
        });
    }
}

impl Updates {
    pub(super) fn copy_content(
        &mut self,
        cut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<crate::session::ClipboardPaste> {
        if !self.expanded || !self.rich_presentation() || !self.input_focused(window, cx) {
            self.prepared_copy = None;
            return None;
        }
        let selection = self.selected_text_range(false, window, cx)?;
        if cut {
            let prepared = self.prepared_copy.take()?;
            if self.writing
                || !self.can_write()
                || prepared.key != self.editor
                || self.drafts.get(&self.editor).is_none_or(|draft| {
                    draft.id != prepared.generation || draft.source() != prepared.source
                })
                || selection.range != prepared.selection
                || selection.reversed != prepared.reversed
            {
                return None;
            }
            if !self.replace_document_selection("", window, cx) {
                self.input
                    .update(cx, |input, cx| input.replace("", window, cx));
            }
            return Some(prepared.payload);
        }
        if selection.range.is_empty() {
            self.prepared_copy = None;
            return None;
        }
        let draft = self.drafts.get(&self.editor)?;
        if draft.body != self.input.read(cx).value().as_ref() {
            return None;
        }
        let mut document = draft.document.clone()?;
        document.commit(&draft.body, &draft.marks, &draft.mentions);
        let (start, end) = self
            .ordered_selection()
            .map(|(start, end)| ((start.block, start.offset), (end.block, end.offset)))
            .unwrap_or_else(|| {
                let range = self.input.read(cx).selected_range();
                ((document.active, range.start), (document.active, range.end))
            });
        let slice = document.clipboard_slice(start, end)?;
        let payload = crate::session::ClipboardPaste {
            text: slice.text,
            html: Some(slice.html),
            ..Default::default()
        };
        self.prepared_copy = Some(super::PreparedCopy {
            key: self.editor.clone(),
            generation: draft.id,
            source: draft.source(),
            selection: selection.range,
            reversed: selection.reversed,
            payload: payload.clone(),
        });
        Some(payload)
    }
    pub(super) fn native_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        })
    }
    pub(super) fn finish_composition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.editor.clone();
        let Some(composition) = self
            .controls
            .get_mut(&key)
            .and_then(|control| control.composition.take())
        else {
            return;
        };
        let text = self.input.read(cx).value().to_string();
        let Some(draft) = self.drafts.get(&key) else {
            return;
        };
        let (range, inserted) = composition_edit(&draft.body, &text, composition.original);
        if !composition.remembered && draft.body != text {
            self.remember(Some(range.clone()), cx);
        }
        let marks = self.active_marks.clone();
        let draft = self.drafts.get_mut(&key).unwrap();
        composer::adjust(&mut draft.marks, range.clone(), inserted);
        for kind in marks.into_iter().filter(|kind| kind.accepts_new_text()) {
            if inserted > 0 {
                draft.marks.push(Mark {
                    start: range.start,
                    end: range.start + inserted,
                    kind,
                });
            }
        }
        composer::compact(&mut draft.marks);
        draft.body = text.clone();
        draft.accepted_source = None;
        draft.accepted_format = None;
        draft.mentions = self
            .input
            .read(cx)
            .tokens()
            .iter()
            .filter_map(|span| {
                Some(Mention {
                    start: span.range().start,
                    end: span.range().end,
                    id: span.token().id().to_string(),
                    label: span.token().text().to_string(),
                })
            })
            .collect();
        self.controls.get_mut(&key).unwrap().committed_composition = Some(text);
        self.input
            .update(cx, |input, cx| input.unmark_text(window, cx));
        self.persist(cx);
    }
    fn native_document(&self, key: &str, cx: &App) -> Option<DocumentText> {
        let draft = self.drafts.get(key)?;
        let document = draft.document.as_ref()?;
        let mut text = String::new();
        let mut blocks = Vec::new();
        let mut start = 0;
        for (id, _) in document.blocks() {
            let content = if id == document.active {
                self.controls
                    .get(key)
                    .filter(|control| control.generation == draft.id)
                    .map(|control| control.input.read(cx).value().to_string())
                    .unwrap_or_else(|| draft.body.clone())
            } else {
                document.content(id)?.0
            };
            if !blocks.is_empty() {
                text.push('\n');
                start += 1;
            }
            let length = content.encode_utf16().count();
            text.push_str(&content);
            blocks.push(DocumentBlock {
                id,
                text: content,
                start,
                length,
            });
            start += length;
        }
        Some(DocumentText { text, blocks })
    }

    pub(super) fn document_value(&self, key: &str, cx: &App) -> String {
        self.native_document(key, cx)
            .map(|document| document.text)
            .unwrap_or_else(|| {
                self.drafts
                    .get(key)
                    .map(|draft| draft.body.clone())
                    .unwrap_or_default()
            })
    }

    pub(super) fn document_point(
        &self,
        key: &str,
        point: Point<Pixels>,
        cx: &App,
    ) -> Option<Position> {
        let document = self.native_document(key, cx)?;
        let distance = |bounds: Bounds<Pixels>| {
            f32::from(
                (bounds.top() - point.y).max(px(0.)) + (point.y - bounds.bottom()).max(px(0.)),
            ) * 10000.
                + f32::from(
                    (bounds.left() - point.x).max(px(0.)) + (point.x - bounds.right()).max(px(0.)),
                )
        };
        document
            .blocks
            .iter()
            .filter_map(|block| {
                self.block_geometries
                    .get(&block.id)
                    .map(|geometry| (block.id, geometry))
            })
            .min_by(|(_, left), (_, right)| {
                distance(left.bounds).total_cmp(&distance(right.bounds))
            })
            .map(|(block, geometry)| Position {
                block,
                offset: geometry.index(point),
            })
    }

    pub(super) fn replace_editor_value(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember(None, cx);
        let source = composer::literal_document(text);
        let mut document = super::structured::Document::new(&source);
        if let Some((id, _)) = document.blocks().last() {
            document.select(*id);
        }
        let draft = self.drafts.get_mut(&self.editor).unwrap();
        (draft.body, draft.marks, draft.mentions) = document.active_content();
        let caret = draft.body.len();
        draft.document = Some(document);
        draft.rich = true;
        draft.accepted_source = None;
        draft.accepted_format = None;
        draft.attachments.clear();
        self.editor_selection = None;
        self.editor_drag_anchor = None;
        self.active_marks.clear();
        self.sync_input(window, cx);
        self.input
            .update(cx, |input, cx| input.set_selected_range(caret..caret, cx));
        self.persist(cx);
        cx.notify();
    }

    pub(super) fn select_document_position(
        &mut self,
        position: Position,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_composition(window, cx);
        let Some(document) = self
            .drafts
            .get(&self.editor)
            .and_then(|draft| draft.document.as_ref())
        else {
            return;
        };
        let active = document.active;
        let input = self.input.read(cx);
        let range = input.selected_range();
        let anchor = self
            .editor_selection
            .map(|selection| selection.0)
            .unwrap_or(Position {
                block: active,
                offset: if input.is_selection_reversed() {
                    range.end
                } else {
                    range.start
                },
            });
        let anchor = if shift { anchor } else { position };
        self.active_marks.clear();
        if let Some(history) = self.histories.get_mut(&self.editor) {
            history.typing = None;
        }
        if shift && anchor.block != position.block {
            self.editor_selection = Some((anchor, position));
        } else {
            if position.block != active {
                self.select_block(position.block, window, cx);
            }
            self.editor_selection = None;
            self.input.update(cx, |input, cx| {
                input.set_selected_range_with_direction(
                    anchor.offset.min(position.offset)..anchor.offset.max(position.offset),
                    position.offset < anchor.offset,
                    cx,
                )
            });
        }
        self.editor_drag_anchor = Some(anchor);
        self.input.update(cx, |input, cx| input.focus(window, cx));
        self.notify_document_selection(window, cx);
        cx.notify();
    }

    pub(super) fn editor_action(
        &mut self,
        key: &str,
        secondary: bool,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.input_focused(window, cx) || key == "enter" && self.native_composing(window, cx) {
            cx.propagate();
            return;
        }
        if secondary
            && (key == "v" && self.rich_paste_events.is_some()
                || matches!(key, "c" | "x") && self.rich_copy_events.is_some())
        {
            // GPUI bubble actions are consumed before their listener runs.
            // Restore propagation as well as leaving the raw key uncancelled,
            // so the browser can deliver its real clipboard event.
            cx.propagate();
            return;
        }
        let key = format!(
            "{}{}{key}",
            if secondary { "ctrl-" } else { "" },
            if shift { "shift-" } else { "" }
        );
        let event = gpui_kit::KeyDownEvent {
            keystroke: gpui_kit::Keystroke::parse_with_os(&key, cx.platform_info().os)
                .expect("editor action key"),
            is_held: false,
            prefer_character_input: false,
        };
        self.editor_key(&event, window, cx);
    }
    fn move_editor(
        &mut self,
        key: &str,
        secondary: bool,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(key, "left" | "right" | "up" | "down" | "home" | "end") {
            return false;
        }
        if let Some(history) = self.histories.get_mut(&self.editor) {
            history.typing = None;
        }
        self.active_marks.clear();
        let mut blocks = self.editor_blocks();
        let Some(draft) = self.drafts.get(&self.editor) else {
            return false;
        };
        let Some(document) = &draft.document else {
            return false;
        };
        let active = document.active;
        let input = self.input.read(cx);
        let range = input.selected_range();
        let reversed = input.is_selection_reversed();
        let current = Position {
            block: active,
            offset: if reversed { range.start } else { range.end },
        };
        let local_anchor = Position {
            block: active,
            offset: if reversed { range.end } else { range.start },
        };
        let (anchor, head) = self.editor_selection.unwrap_or((local_anchor, current));
        let Some(index) = blocks.iter().position(|(id, _)| *id == head.block) else {
            return false;
        };
        let (text, tokens) = if head.block == active {
            (
                input.value().to_string(),
                input
                    .tokens()
                    .iter()
                    .map(|span| span.range())
                    .collect::<Vec<_>>(),
            )
        } else {
            let (text, _, mentions) = document.content(head.block).unwrap();
            (
                text,
                mentions
                    .into_iter()
                    .map(|mention| mention.start..mention.end)
                    .collect(),
            )
        };
        for (id, length) in &mut blocks {
            if *id == active {
                *length = input.value().len();
            }
        }
        let previous = |offset| previous_boundary(&text, offset, &tokens);
        let next = |offset| next_boundary(&text, offset, &tokens);
        let mut target = head;
        if !shift && self.editor_selection.is_some() && matches!(key, "left" | "right") {
            let (start, end) = self.ordered_selection().unwrap();
            target = if key == "left" { start } else { end };
        } else if secondary && matches!(key, "home" | "end") {
            let (id, length) = if key == "home" {
                blocks[0]
            } else {
                *blocks.last().unwrap()
            };
            target = Position {
                block: id,
                offset: if key == "home" { 0 } else { length },
            };
        } else if matches!(key, "left" | "right") {
            let reverse = key == "left";
            if !shift && anchor.block == head.block && anchor.offset != head.offset {
                target.offset = if reverse {
                    anchor.offset.min(head.offset)
                } else {
                    anchor.offset.max(head.offset)
                };
            } else if reverse && head.offset == 0 && index > 0 {
                target = Position {
                    block: blocks[index - 1].0,
                    offset: blocks[index - 1].1,
                };
            } else if !reverse && head.offset == text.len() && index + 1 < blocks.len() {
                target = Position {
                    block: blocks[index + 1].0,
                    offset: 0,
                };
            } else if secondary {
                let mut offset = head.offset;
                let mut seen = false;
                while if reverse {
                    offset > 0
                } else {
                    offset < text.len()
                } {
                    let at = if reverse { previous(offset) } else { offset };
                    let ch = text[at..].chars().next().unwrap();
                    if seen && ch.is_whitespace() {
                        break;
                    }
                    seen |= !ch.is_whitespace();
                    offset = if reverse { at } else { next(offset) };
                }
                target.offset = offset;
            } else {
                target.offset = if reverse {
                    previous(head.offset)
                } else {
                    next(head.offset)
                };
            }
        } else if let Some(geometry) = self.block_geometries.get(&head.block) {
            let caret = geometry.caret(head.offset);
            if matches!(key, "home" | "end") {
                target.offset = geometry.index(point(
                    if key == "home" {
                        geometry.bounds.left()
                    } else {
                        geometry.bounds.right()
                    },
                    caret.center().y,
                ));
            } else {
                let y = caret.center().y + caret.size.height * if key == "up" { -1. } else { 1. };
                let neighbor = if y < geometry.bounds.top() && index > 0 {
                    Some(index - 1)
                } else if y >= geometry.bounds.bottom() && index + 1 < blocks.len() {
                    Some(index + 1)
                } else {
                    None
                };
                if let Some(neighbor) = neighbor {
                    if let Some(next) = self.block_geometries.get(&blocks[neighbor].0) {
                        target = Position {
                            block: blocks[neighbor].0,
                            offset: next.index(point(
                                caret.left(),
                                if key == "up" {
                                    next.bounds.bottom() - px(1.)
                                } else {
                                    next.bounds.top() + px(1.)
                                },
                            )),
                        };
                    }
                } else {
                    target.offset = geometry.index(point(caret.left(), y));
                }
            }
        }
        if shift && anchor.block != target.block {
            self.editor_selection = Some((anchor, target));
        } else {
            if target.block != active {
                self.select_block(target.block, window, cx);
            }
            self.editor_selection = None;
            self.input.update(cx, |input, cx| {
                if shift {
                    input.set_selected_range_with_direction(
                        anchor.offset.min(target.offset)..anchor.offset.max(target.offset),
                        target.offset < anchor.offset,
                        cx,
                    );
                } else {
                    input.set_selected_range(target.offset..target.offset, cx);
                }
            });
        }
        cx.notify();
        true
    }

    fn editor_blocks(&self) -> Vec<(Uuid, usize)> {
        let Some(draft) = self.drafts.get(&self.editor) else {
            return Vec::new();
        };
        let Some(document) = &draft.document else {
            return Vec::new();
        };
        let mut blocks = document.blocks();
        for (id, length) in &mut blocks {
            if *id == document.active {
                *length = draft.body.len();
            }
        }
        blocks
    }

    fn ordered_selection(&self) -> Option<(Position, Position)> {
        let (anchor, head) = self.editor_selection?;
        if anchor == head {
            return None;
        }
        let blocks = self.editor_blocks();
        let a = blocks.iter().position(|(id, _)| *id == anchor.block)?;
        let b = blocks.iter().position(|(id, _)| *id == head.block)?;
        Some(if (a, anchor.offset) <= (b, head.offset) {
            (anchor, head)
        } else {
            (head, anchor)
        })
    }

    fn document_selection_range(&self, id: Uuid) -> Option<Range<usize>> {
        let (start, end) = self.ordered_selection()?;
        let blocks = self.editor_blocks();
        let first = blocks.iter().position(|(id, _)| *id == start.block)?;
        let last = blocks.iter().position(|(id, _)| *id == end.block)?;
        let index = blocks.iter().position(|(key, _)| *key == id)?;
        (first <= index && index <= last).then(|| {
            (if index == first { start.offset } else { 0 })..(if index == last {
                end.offset
            } else {
                blocks[index].1
            })
        })
    }

    pub(super) fn replace_document_selection(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((start, end)) = self.ordered_selection() else {
            return false;
        };
        self.remember(None, cx);
        let draft = self.drafts.get_mut(&self.editor).unwrap();
        let document = draft.document.as_mut().unwrap();
        document.commit(&draft.body, &draft.marks, &draft.mentions);
        let inherited = if self.active_marks.is_empty() {
            document.marks_across((start.block, start.offset), (end.block, end.offset))
        } else {
            self.active_marks.clone()
        };
        if !document.replace_blocks(
            (start.block, start.offset),
            (end.block, end.offset),
            text,
            &inherited,
        ) {
            return false;
        }
        (draft.body, draft.marks, draft.mentions) = document.active_content();
        draft.accepted_source = None;
        draft.accepted_format = None;
        self.editor_selection = None;
        self.active_marks = inherited;
        self.sync_input(window, cx);
        let caret = start.offset + text.len();
        self.input
            .update(cx, |input, cx| input.set_selected_range(caret..caret, cx));
        if !text.is_empty() {
            let history = self.histories.entry(self.editor.clone()).or_default();
            history.typing = Some(super::TypingRun {
                block: Some(start.block),
                caret,
                deletion: false,
                marks: self.active_marks.clone(),
                time: web_time::Instant::now(),
            });
        }
        self.persist(cx);
        cx.notify();
        true
    }

    pub(super) fn format_document_selection(
        &mut self,
        kind: Option<MarkKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ordered_selection().is_none() {
            return false;
        }
        let ranges: Vec<_> = self
            .editor_blocks()
            .into_iter()
            .filter_map(|(id, _)| Some((id, self.document_selection_range(id)?)))
            .collect();
        self.remember(None, cx);
        let draft = self.drafts.get_mut(&self.editor).unwrap();
        let document = draft.document.as_mut().unwrap();
        document.commit(&draft.body, &draft.marks, &draft.mentions);
        let active = document.active;
        let single_block = ranges.len() == 1;
        for (id, range) in ranges {
            if let Some((text, mut marks, mentions)) = document.content(id) {
                if let Some(kind) = kind.clone().filter(|_| single_block) {
                    super::composer::toggle(&mut marks, range, kind);
                } else {
                    super::composer::apply(&mut marks, range, kind.clone());
                }
                document.select(id);
                document.commit(&text, &marks, &mentions);
            }
        }
        document.select(active);
        (draft.body, draft.marks, draft.mentions) = document.active_content();
        draft.accepted_source = None;
        draft.accepted_format = None;
        self.sync_input(window, cx);
        self.persist(cx);
        cx.notify();
        true
    }

    pub(super) fn editor_key(
        &mut self,
        event: &gpui_kit::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing || !self.can_write() || !self.input_focused(window, cx) {
            return;
        }
        let input = self.input.read(cx);
        let text = input.value().to_string();
        let range = input.selected_range();
        let tokens: Vec<_> = input.tokens().iter().map(|span| span.range()).collect();
        let reversed = input.is_selection_reversed();
        let head = if reversed { range.start } else { range.end };
        let anchor = if reversed { range.end } else { range.start };
        let normalized_key = event.keystroke.key.to_lowercase();
        let key = normalized_key.as_str();
        if key == "enter" && self.native_composing(window, cx) {
            return;
        }
        let secondary = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        let shift = event.keystroke.modifiers.shift;
        if secondary && matches!(key, "c" | "x") {
            if self.rich_copy_events.is_some() {
                return;
            }
            if let Some(payload) = self.copy_content(false, window, cx) {
                if self.session.write_rich_clipboard(&payload, cx) && key == "x" {
                    self.copy_content(true, window, cx);
                }
                self.prepared_copy = None;
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if key == "v" && secondary {
            if self.rich_paste_events.is_some() {
                // The browser's actual paste event owns HTML and files. Let
                // it run; cancelling keydown suppresses that OS event.
                return;
            }
            if let Some(paste) = self.session.read_rich_clipboard(cx.background_executor()) {
                if self.paste_content(paste, window, cx) {
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
            }
        }
        if self.move_editor(key, secondary, shift, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        let previous = |offset| previous_boundary(&text, offset, &tokens);
        let next = |offset| next_boundary(&text, offset, &tokens);
        let word = |mut offset: usize, reverse: bool| {
            let mut seen_word = false;
            loop {
                if reverse && offset == 0 || !reverse && offset == text.len() {
                    break;
                }
                let index = if reverse { previous(offset) } else { offset };
                let ch = text[index..].chars().next().unwrap();
                if seen_word && ch.is_whitespace() {
                    break;
                }
                seen_word |= !ch.is_whitespace();
                offset = if reverse { index } else { next(offset) };
            }
            offset
        };
        let mut target = None;
        match key {
            "tab" => {
                if shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            }
            "z" | "я" | "y" if secondary => self.restore_history(key == "y" || shift, window, cx),
            "a" if secondary => {
                let blocks = self.editor_blocks();
                if blocks.len() > 1 {
                    self.editor_selection = Some((
                        Position {
                            block: blocks[0].0,
                            offset: 0,
                        },
                        Position {
                            block: blocks.last().unwrap().0,
                            offset: blocks.last().unwrap().1,
                        },
                    ));
                }
                self.input
                    .update(cx, |input, cx| input.set_selected_range(0..text.len(), cx));
            }
            "v" if secondary => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    if !self.replace_document_selection(&text, window, cx) {
                        self.input
                            .update(cx, |input, cx| input.replace(text, window, cx));
                    }
                }
            }
            "left" => {
                target = Some(if !shift && !range.is_empty() {
                    range.start
                } else if secondary {
                    word(head, true)
                } else {
                    previous(head)
                })
            }
            "right" => {
                target = Some(if !shift && !range.is_empty() {
                    range.end
                } else if secondary {
                    word(head, false)
                } else {
                    next(head)
                })
            }
            "home" | "end" => {
                target = Some(if secondary {
                    if key == "home" { 0 } else { text.len() }
                } else if let Some(geometry) = &self.editor_geometry {
                    let caret = geometry.caret(head);
                    geometry.index(point(
                        if key == "home" {
                            geometry.bounds.left()
                        } else {
                            geometry.bounds.right()
                        },
                        caret.center().y,
                    ))
                } else if key == "home" {
                    0
                } else {
                    text.len()
                });
            }
            "up" | "down" => {
                if let Some(geometry) = &self.editor_geometry {
                    let caret = geometry.caret(head);
                    target = Some(geometry.index(point(
                        caret.left(),
                        caret.center().y + caret.size.height * if key == "up" { -1. } else { 1. },
                    )));
                }
            }
            "backspace" | "delete" => {
                if self.replace_document_selection("", window, cx) {
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if key == "backspace" && range.is_empty() && self.rich_presentation() {
                    if let Some(token) = tokens.iter().find(|token| token.end == head).cloned() {
                        if self.drafts[&self.editor].body != text {
                            let key = self.editor.clone();
                            let generation = self.drafts[&key].id;
                            cx.defer_in(window, move |view, window, cx| {
                                if view.editor == key
                                    && view
                                        .drafts
                                        .get(&key)
                                        .is_some_and(|draft| draft.id == generation)
                                {
                                    view.editor_action("backspace", false, false, window, cx);
                                }
                            });
                        } else {
                            self.remember(Some(range.clone()), cx);
                            let draft = self.drafts.get_mut(&self.editor).unwrap();
                            composer::adjust(&mut draft.marks, token.clone(), 1);
                            let removed = token.len() - 1;
                            draft.mentions.retain_mut(|mention| {
                                if mention.end <= token.start {
                                    true
                                } else if mention.start >= token.end {
                                    mention.start -= removed;
                                    mention.end -= removed;
                                    true
                                } else {
                                    false
                                }
                            });
                            draft.body.replace_range(token.clone(), "@");
                            draft.accepted_source = None;
                            draft.accepted_format = None;
                            self.sync_input(window, cx);
                            self.input.update(cx, |input, cx| {
                                input.set_selected_range(token.start + 1..token.start + 1, cx)
                            });
                            self.update_mention_query(cx);
                            self.persist(cx);
                            cx.notify();
                        }
                        cx.stop_propagation();
                        window.prevent_default();
                        return;
                    }
                }
                let deletion = if !range.is_empty() {
                    range
                } else if key == "backspace" {
                    (if secondary {
                        word(head, true)
                    } else {
                        previous(head)
                    })..head
                } else {
                    head..(if secondary {
                        word(head, false)
                    } else {
                        next(head)
                    })
                };
                self.input.update(cx, |input, cx| {
                    input.set_selected_range(deletion, cx);
                    input.replace("", window, cx);
                });
            }
            "enter" if shift => {
                self.input
                    .update(cx, |input, cx| input.replace("\n", window, cx));
            }
            _ => return,
        }
        if let Some(target) = target {
            self.input.update(cx, |input, cx| {
                if shift {
                    input.set_selected_range_with_direction(
                        anchor.min(target)..anchor.max(target),
                        target < anchor,
                        cx,
                    );
                } else {
                    input.set_selected_range(target..target, cx);
                }
            });
        }
        cx.notify();
        cx.stop_propagation();
        window.prevent_default();
    }
}

fn previous_boundary(text: &str, offset: usize, tokens: &[Range<usize>]) -> usize {
    if let Some(token) = tokens
        .iter()
        .find(|token| token.start < offset && offset <= token.end)
    {
        return token.start;
    }
    text.grapheme_indices(true)
        .map(|(index, _)| index)
        .take_while(|index| *index < offset)
        .last()
        .unwrap_or(0)
}

fn next_boundary(text: &str, offset: usize, tokens: &[Range<usize>]) -> usize {
    if let Some(token) = tokens
        .iter()
        .find(|token| token.start <= offset && offset < token.end)
    {
        return token.end;
    }
    text.grapheme_indices(true)
        .map(|(index, _)| index)
        .find(|index| *index > offset)
        .unwrap_or(text.len())
}

fn byte_offset(text: &str, utf16: usize) -> usize {
    utf16_byte(text, utf16, true)
}

fn utf16_byte(text: &str, utf16: usize, right: bool) -> usize {
    let mut units = 0;
    for (offset, ch) in text.char_indices() {
        if units >= utf16 {
            return offset;
        }
        if units < utf16 && utf16 < units + ch.len_utf16() {
            return if right {
                offset + ch.len_utf8()
            } else {
                offset
            };
        }
        units += ch.len_utf16();
    }
    text.len()
}

impl EntityInputHandler for Updates {
    fn paste(
        &mut self,
        item: gpui_kit::ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paste = self
            .session
            .read_rich_clipboard(cx.background_executor())
            .unwrap_or_else(|| crate::session::ClipboardPaste {
                text: item.text().unwrap_or_default(),
                ..Default::default()
            });
        self.paste_content(paste, window, cx);
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if let Some(document) = self.native_document(&self.editor, cx) {
            let start = utf16_byte(&document.text, range.start, false);
            let end = utf16_byte(&document.text, range.end, true).max(start);
            *adjusted = Some(
                document.text[..start].encode_utf16().count()
                    ..document.text[..end].encode_utf16().count(),
            );
            return Some(document.text[start..end].to_owned());
        }
        self.input.update(cx, |input, cx| {
            input.text_for_range(range, adjusted, window, cx)
        })
    }
    fn selected_text_range(
        &mut self,
        ignore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if let Some(document) = self.native_document(&self.editor, cx) {
            if let Some((anchor, head)) = self.editor_selection {
                let anchor = document.offset(anchor)?;
                let head = document.offset(head)?;
                return Some(UTF16Selection {
                    range: anchor.min(head)..anchor.max(head),
                    reversed: head < anchor,
                });
            }
            let input = self.input.read(cx);
            let range = input.selected_range();
            let active = self.drafts[&self.editor].document.as_ref()?.active;
            let start = document.offset(Position {
                block: active,
                offset: range.start,
            })?;
            let end = document.offset(Position {
                block: active,
                offset: range.end,
            })?;
            return Some(UTF16Selection {
                range: start..end,
                reversed: input.is_selection_reversed(),
            });
        }
        self.input.update(cx, |input, cx| {
            input.selected_text_range(ignore, window, cx)
        })
    }
    fn marked_text_range(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let range = self
            .input
            .update(cx, |input, cx| input.marked_text_range(window, cx))?;
        let prefix = self
            .native_document(&self.editor, cx)
            .and_then(|document| {
                document
                    .block(self.drafts[&self.editor].document.as_ref()?.active)
                    .map(|block| block.start)
            })
            .unwrap_or(0);
        Some(prefix + range.start..prefix + range.end)
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition(window, cx);
        self.input
            .update(cx, |input, cx| input.unmark_text(window, cx));
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing || !self.can_write() {
            return;
        }
        let mut local_range = range.clone();
        if let Some(range) = range {
            if let Some(document) = self.native_document(&self.editor, cx) {
                let Some(start) = document.position(range.start, false) else {
                    return;
                };
                let Some(end) = document.position(range.end, true) else {
                    return;
                };
                if start.block != end.block {
                    self.editor_selection = Some((start, end));
                } else {
                    if self.drafts[&self.editor]
                        .document
                        .as_ref()
                        .is_some_and(|doc| doc.active != start.block)
                    {
                        self.select_block(start.block, window, cx);
                    }
                    self.editor_selection = None;
                    let prefix = document.block(start.block).map_or(0, |block| block.start);
                    local_range =
                        Some(range.start.saturating_sub(prefix)..range.end.saturating_sub(prefix));
                }
            }
        }
        if self.replace_document_selection(text, window, cx) {
            return;
        }
        if text=="\n" && self.drafts.get(&self.editor).and_then(|draft|draft.document.as_ref()).is_some_and(|document|!matches!(document.active_node(),super::structured::Node::Text{tag,..}if tag=="pre")) {
            if let Some(range)=local_range {self.input.update(cx,|input,cx|input.set_selected_text_range(range,window,cx));}
            self.split_block(window,cx);
            return;
        }
        self.input.update(cx, |input, cx| {
            input.replace_text_in_range(local_range, text, window, cx)
        });
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing || !self.can_write() {
            return;
        }
        let mut local_range = range.clone();
        if let Some(range) = range {
            if let Some(document) = self.native_document(&self.editor, cx) {
                let Some(start) = document.position(range.start, false) else {
                    return;
                };
                let Some(end) = document.position(range.end, true) else {
                    return;
                };
                if start.block != end.block {
                    self.editor_selection = Some((start, end));
                    local_range = None;
                } else {
                    if self.drafts[&self.editor]
                        .document
                        .as_ref()
                        .is_some_and(|doc| doc.active != start.block)
                    {
                        self.select_block(start.block, window, cx);
                    }
                    self.editor_selection = None;
                    let prefix = document.block(start.block).map_or(0, |block| block.start);
                    local_range =
                        Some(range.start.saturating_sub(prefix)..range.end.saturating_sub(prefix));
                }
            }
        }
        let remembered = self.replace_document_selection("", window, cx);
        if self
            .controls
            .get(&self.editor)
            .is_some_and(|control| control.composition.is_none())
        {
            let value = self.input.read(cx).value();
            let original = local_range
                .as_ref()
                .map(|range| {
                    utf16_byte(&value, range.start, false)..utf16_byte(&value, range.end, true)
                })
                .unwrap_or_else(|| self.input.read(cx).selected_range());
            self.controls.get_mut(&self.editor).unwrap().composition = Some(Composition {
                original,
                remembered,
            });
        }
        self.input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(local_range, text, selection, window, cx)
        });
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(document) = self.native_document(&self.editor, cx) {
            let position = document.position(range.start, false)?;
            return Some(
                self.block_geometries
                    .get(&position.block)?
                    .caret(position.offset),
            );
        }
        let text = self.input.read(cx).value();
        Some(
            self.editor_geometry
                .as_ref()?
                .caret(byte_offset(&text, range.start)),
        )
    }
    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        if let Some(document) = self.native_document(&self.editor, cx) {
            return document
                .blocks
                .iter()
                .flat_map(|block| {
                    let start = range.start.max(block.start);
                    let end = range.end.min(block.start + block.length);
                    if start >= end {
                        return Vec::new();
                    }
                    self.block_geometries
                        .get(&block.id)
                        .map(|geometry| {
                            geometry.selected(
                                utf16_byte(&block.text, start - block.start, false)
                                    ..utf16_byte(&block.text, end - block.start, true),
                            )
                        })
                        .unwrap_or_default()
                })
                .collect();
        }
        let text = self.input.read(cx).value();
        self.editor_geometry
            .as_ref()
            .map_or_else(Vec::new, |geometry| {
                geometry.selected(byte_offset(&text, range.start)..byte_offset(&text, range.end))
            })
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if let Some(document) = self.native_document(&self.editor, cx) {
            let position = self.document_point(&self.editor, point, cx)?;
            return document.offset(position);
        }
        let text = self.input.read(cx).value();
        let offset = self.editor_geometry.as_ref()?.index(point);
        Some(text[..offset.min(text.len())].encode_utf16().count())
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(document) = self.native_document(&self.editor, cx) {
            let previous = self.selected_text_range(false, window, cx);
            let Some(start) = document.position(range.start.min(range.end), false) else {
                return;
            };
            let Some(end) = document.position(range.start.max(range.end), true) else {
                return;
            };
            let global = document.offset(start).unwrap()..document.offset(end).unwrap();
            let reversed = previous.is_some_and(|previous| {
                if global == previous.range {
                    previous.reversed
                } else if !global.is_empty() && global.end == previous.range.start {
                    true
                } else if !global.is_empty() && global.start == previous.range.end {
                    false
                } else {
                    !global.is_empty()
                        && global.start != previous.range.start
                        && global.end == previous.range.end
                }
            });
            let head = if reversed { start } else { end };
            if self.drafts[&self.editor]
                .document
                .as_ref()
                .is_some_and(|doc| doc.active != head.block)
            {
                self.select_block(head.block, window, cx);
            }
            if start.block == end.block {
                self.editor_selection = None;
                self.input.update(cx, |input, cx| {
                    input.set_selected_range_with_direction(start.offset..end.offset, reversed, cx)
                });
            } else {
                self.editor_selection = Some(if reversed { (end, start) } else { (start, end) });
                self.input.update(cx, |input, cx| {
                    input.set_selected_range(head.offset..head.offset, cx)
                });
            }
            self.active_marks.clear();
            self.editor_drag_anchor = None;
            cx.notify();
            return;
        }
        self.input.update(cx, |input, cx| {
            input.set_selected_text_range(range, window, cx)
        });
        self.editor_selection = None;
        cx.notify();
    }
    fn text_length_utf16(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        if let Some(document) = self.native_document(&self.editor, cx) {
            return Some(document.text.encode_utf16().count());
        }
        self.input
            .update(cx, |input, cx| input.text_length_utf16(window, cx))
    }
    fn accepts_text_input(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.expanded
            && !self.writing
            && self.can_write()
            && self.input.read(cx).focus_handle(cx).is_focused(window)
    }
    fn text_input_configuration(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::TextInputConfiguration {
        self.input.read(cx).text_input_configuration()
    }
}
