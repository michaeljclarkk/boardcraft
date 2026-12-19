//! Bounded, inert text presentations derived from one unchanged attachment.
use super::*;
use gpui_kit::base::text::{
    MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextViewStyle,
    editor_host::{self, BlockNode, FlowPosition, InlineNode, Paragraph, RenderContext, Table},
    markdown_ast,
};
use std::cell::RefCell;

mod json;

use gpui_kit::base::{
    TextSelectionHandle, TextSelectionRegistration, TextSelectionRun, TouchHandleLayout,
};
use gpui_kit::{
    Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, LayoutId,
    StyledText,
};

/// CSV cells keep their own line wrapping but participate in a single
/// document selection. Plain SelectableText doesn't register caret edges,
/// so the touch layer has no points at which to place its handles.
struct CellText {
    id: ElementId,
    touch_width: Option<Pixels>,
    value: SharedString,
    styled: StyledText,
    order: u64,
}

impl Element for CellText {
    type RequestLayoutState = TextSelectionHandle;
    type PrepaintState = (Hitbox, TouchHandleLayout);
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, TextSelectionHandle) {
        let handle = w.with_element_state(
            id.unwrap(),
            |retained: Option<(TextSelectionHandle, Subscription)>, w| {
                let state = retained.unwrap_or_else(|| {
                    let handle = TextSelectionHandle::new(self.value.clone(), cx);
                    let refresh = handle.refresh_window_on_change(w, cx);
                    (handle, refresh)
                });
                (state.0.clone(), state)
            },
        );
        (self.styled.request_layout(id, inspector, w, cx).0, handle)
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        handle: &mut TextSelectionHandle,
        w: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled.prepaint(id, inspector, bounds, &mut (), w, cx);
        // A finger on the handle sits below the text baseline. Include the
        // cell padding in the hit target while keeping glyph offsets intact.
        let target = self.touch_width.map_or(bounds, |width| {
            Bounds::new(
                bounds.origin - point(px(8.), px(8.)),
                size(width, bounds.size.height + px(17.)),
            )
        });
        let hit = w.insert_hitbox(target, HitboxBehavior::Normal);
        (hit, handle.prepaint_touch_handles(w, cx))
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        handle: &mut TextSelectionHandle,
        state: &mut Self::PrepaintState,
        w: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let registration = TextSelectionRegistration::new(state.0.clone(), bounds)
            .with_document_order(self.order)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(handle, w, cx);
        handle.register(registration, w, cx);
        let projection = handle.update_runs(
            &[
                TextSelectionRun::new(self.value.clone(), layout.clone(), bounds)
                    .with_document_order(self.order),
            ],
            cx,
        );
        if let Some(Some(range)) = projection.ranges().first()
            && let Some(start) = layout.position_for_index(range.start)
            && let Some(end) = layout.position_for_index(range.end)
        {
            let height = layout.line_height();
            let caret = size(px(0.), height);
            let registration = TextSelectionRegistration::new(state.0.clone(), bounds)
                .with_document_order(self.order)
                .with_text_bounds(vec![bounds])
                .with_rendered_element(handle, w, cx)
                .with_selection_edges(Bounds::new(start, caret), Bounds::new(end, caret));
            handle.register(registration, w, cx);
            let mut y = start.y;
            while y <= end.y && height > px(0.) {
                let left = if y == start.y { start.x } else { bounds.left() };
                let right = if y + height > end.y {
                    end.x
                } else {
                    bounds.right()
                };
                w.paint_quad(gpui_kit::fill(
                    Bounds::new(point(left, y), size((right - left).max(px(0.)), height)),
                    cx.theme().selection,
                ));
                y += height;
            }
        }
        self.styled
            .paint(id, inspector, bounds, &mut (), &mut (), w, cx);
        handle.paint_touch_handles(&state.1, gpui_kit::rgb(0x459cff).into(), w, cx);
    }
}

const ROWS: usize = 200;
const COLUMNS: usize = 50;
const CELL: usize = 4096;
const RENDERED: usize = 2 * 1024 * 1024;
const MARKDOWN: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Plain,
    Csv,
    Tsv,
    Json,
    Markdown,
}

pub(super) fn format(name: &str, mime: &str) -> Format {
    match normalize_content_type(mime).as_str() {
        "text/csv" => Format::Csv,
        "text/tab-separated-values" => Format::Tsv,
        "application/json" => Format::Json,
        "text/markdown" | "text/x-markdown" => Format::Markdown,
        "" | "application/octet-stream" | "text/plain" => match extension(name).as_str() {
            "csv" => Format::Csv,
            "tsv" => Format::Tsv,
            "json" => Format::Json,
            "md" | "markdown" => Format::Markdown,
            _ => Format::Plain,
        },
        _ => Format::Plain,
    }
}

#[derive(Debug)]
pub(super) struct Csv {
    rows: Vec<Vec<String>>,
    total_rows: usize,
    columns: usize,
    clipped: usize,
    native_limit: bool,
    desktop_limit: bool,
}

#[derive(Clone, Copy, Debug)]
enum CsvError {
    Quotes(usize, usize),
    Limit,
}

fn escaped_len(text: &str, native: bool) -> usize {
    text.chars()
        .map(|ch| match ch {
            '&' => 5,
            '<' | '>' => 4,
            '"' => 6,
            '\'' => 5,
            _ if native && (('\u{a0}'..='\u{ff}').contains(&ch) || ch as u32 > 0xffff) => {
                3 + (ch as u32).to_string().len()
            }
            _ => ch.len_utf8(),
        })
        .sum()
}

fn csv(text: &str, delimiter: char) -> Result<Csv, CsvError> {
    let mut result = Csv {
        rows: Vec::new(),
        total_rows: 0,
        columns: 0,
        clipped: 0,
        native_limit: false,
        desktop_limit: false,
    };
    let (mut row, mut field) = (Vec::new(), String::new());
    let (mut column, mut length) = (0, 0);
    let (mut quoted, mut closed, mut started) = (false, false, false);
    let mut chars = text.chars().peekable();
    let finish_field = |result: &mut Csv,
                        row: &mut Vec<String>,
                        field: &mut String,
                        length: &mut usize,
                        column: &mut usize| {
        if result.total_rows < ROWS && *column < COLUMNS {
            if *length > CELL {
                field.push('…');
                result.clipped += 1;
            }
            row.push(std::mem::take(field));
        } else {
            field.clear();
        }
        *length = 0;
        *column += 1;
    };
    let finish_row = |result: &mut Csv, row: &mut Vec<String>, column: &mut usize| {
        if result.total_rows < ROWS {
            result.rows.push(std::mem::take(row));
        }
        result.total_rows += 1;
        result.columns = result.columns.max(*column);
        *column = 0;
    };
    while let Some(ch) = chars.next() {
        let append = if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    true
                } else {
                    quoted = false;
                    closed = true;
                    false
                }
            } else {
                true
            }
        } else if ch == delimiter {
            finish_field(&mut result, &mut row, &mut field, &mut length, &mut column);
            closed = false;
            started = true;
            false
        } else if ch == '\r' || ch == '\n' {
            finish_field(&mut result, &mut row, &mut field, &mut length, &mut column);
            finish_row(&mut result, &mut row, &mut column);
            closed = false;
            started = false;
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            false
        } else if closed {
            return Err(CsvError::Quotes(result.total_rows + 1, column + 1));
        } else if ch == '"' {
            if length != 0 {
                return Err(CsvError::Quotes(result.total_rows + 1, column + 1));
            }
            quoted = true;
            started = true;
            false
        } else {
            true
        };
        if append {
            started = true;
            length += ch.len_utf16();
            if length <= CELL {
                field.push(ch);
            }
        }
    }
    if quoted {
        return Err(CsvError::Quotes(result.total_rows + 1, column + 1));
    }
    if started || closed || length != 0 || column != 0 {
        finish_field(&mut result, &mut row, &mut field, &mut length, &mut column);
        finish_row(&mut result, &mut row, &mut column);
    }
    let columns = result.columns.min(COLUMNS);
    for native in [true, false] {
        let mut bytes =
            "<div class=\"table-scroll\"><table><thead><tr><th scope=\"col\">Row</th>".len();
        for column in 1..=columns {
            bytes += format!("<th scope=\"col\">Column {column}</th>").len();
        }
        bytes += "</tr></thead><tbody>".len();
        for (index, row) in result.rows.iter().enumerate() {
            bytes += format!("<tr><th scope=\"row\">{}</th>", index + 1).len() + "</tr>".len();
            for column in 0..columns {
                bytes += 9 + row.get(column).map_or(0, |cell| escaped_len(cell, native));
            }
        }
        bytes += "</tbody></table></div>".len();
        if native {
            result.native_limit = bytes > RENDERED;
        } else {
            result.desktop_limit = bytes > RENDERED;
        }
    }
    Ok(result)
}

struct NativeAutolinks;
impl MarkdownPlugin for NativeAutolinks {
    fn name(&self) -> &str {
        "file-inert-autolink"
    }
    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Link(link) = node else {
            return None;
        };
        let source = cx.node_source(node)?;
        (!source.starts_with('[')).then(|| {
            MarkdownNode::new(self.name(), ()).text(
                if source.starts_with('<') {
                    link.url.strip_prefix("mailto:").unwrap_or(&link.url)
                } else {
                    source
                }
                .to_owned(),
            )
        })
    }
}

// Remove all request/activation-bearing nodes before any GPUI element renders.
fn inert_paragraph(
    paragraph: &Paragraph,
    native: bool,
    definitions: &std::collections::HashMap<String, String>,
) -> Paragraph {
    let mut output = Paragraph::default();
    let mut active_url: Option<String> = None;
    let finish_link = |output: &mut Paragraph, url: &mut Option<String>| {
        if let Some(url) = url.take() {
            output.push(InlineNode::new(format!(" ({url})")));
        }
    };
    for node in paragraph.children() {
        if let Some(image) = node.as_image() {
            finish_link(&mut output, &mut active_url);
            let alt = image
                .alt
                .as_deref()
                .filter(|alt| native || !alt.is_empty())
                .unwrap_or(if native { "" } else { "image" });
            output.push(InlineNode::new(format!("[Image: {alt}]")));
            if let Some(link) = &image.link {
                output.push(InlineNode::new(format!(" ({})", link.url)));
            }
            continue;
        }
        if let Some(custom) = node.as_custom() {
            finish_link(&mut output, &mut active_url);
            output.push(InlineNode::new(custom.as_text().to_owned()));
            continue;
        }
        let text = node.text();
        let mut boundaries = vec![0, text.len()];
        for (range, _) in node.mark_runs() {
            boundaries.extend([range.start, range.end]);
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        for range in boundaries
            .windows(2)
            .map(|pair| pair[0]..pair[1])
            .filter(|range| !range.is_empty())
        {
            let mut mark = gpui_kit::base::text::editor_host::TextMark::default();
            for (marked, style) in node.mark_runs() {
                if marked.start <= range.start && marked.end >= range.end {
                    mark.merge(style.clone());
                }
            }
            let url = mark.link.take().map(|link| {
                link.identifier
                    .as_ref()
                    .and_then(|identifier| definitions.get(&identifier.to_lowercase()))
                    .cloned()
                    .unwrap_or_else(|| link.url.to_string())
            });
            if url != active_url {
                finish_link(&mut output, &mut active_url);
                active_url = url;
            }
            let value = text[range].to_owned();
            output.push(InlineNode::new(value.clone()).marks(vec![(0..value.len(), mark)]));
        }
    }
    finish_link(&mut output, &mut active_url);
    output
}

fn inert_block(
    block: &mut BlockNode,
    native: bool,
    definitions: &std::collections::HashMap<String, String>,
) {
    match block {
        BlockNode::Paragraph(paragraph)
        | BlockNode::Heading {
            children: paragraph,
            ..
        } => *paragraph = inert_paragraph(paragraph, native, definitions),
        BlockNode::Root { children, .. }
        | BlockNode::Blockquote { children, .. }
        | BlockNode::Surface { children, .. }
        | BlockNode::List { children, .. } => {
            for child in children {
                inert_block(child, native, definitions);
            }
        }
        BlockNode::ListItem {
            children, checked, ..
        } => {
            if let Some(checked) = checked.take()
                && let Some(BlockNode::Paragraph(paragraph)) = children.first_mut()
            {
                let mut prefixed = Paragraph::default();
                prefixed.push(InlineNode::new(if checked { "[x] " } else { "[ ] " }));
                for node in paragraph.children() {
                    prefixed.push(node.clone());
                }
                *paragraph = prefixed;
            }
            for child in children {
                inert_block(child, native, definitions);
            }
        }
        BlockNode::Table(table) => {
            *table = Table::new(
                table
                    .rows()
                    .map(|row| {
                        row.map(|paragraph| inert_paragraph(paragraph, native, definitions))
                            .collect()
                    })
                    .collect(),
                table.column_aligns().to_vec(),
            );
        }
        _ => {}
    }
}

#[derive(Clone, Copy, Debug)]
enum MarkdownError {
    Parse,
    Limit,
}

// The application enables pipe tables and strikethrough, while GPUI's GFM parser
// also recognizes footnotes, native task markers and single-tilde deletion.
// Escape only markers recognized in the AST, so code and already escaped text
// remain untouched. The second parse still resolves ordinary reference links.
fn markdown_source(source: &str, roots: &[markdown_ast::Node], native: bool) -> Option<String> {
    use markdown_ast::Node;
    let mut escapes = Vec::new();
    let mut pending = roots.iter().collect::<Vec<_>>();
    while let Some(node) = pending.pop() {
        if let Some(position) = node.position() {
            let start = position.start.offset;
            let end = position.end.offset;
            let raw = source.get(start..end).unwrap_or_default();
            match node {
                Node::FootnoteReference(_) | Node::FootnoteDefinition(_) => {
                    if raw.starts_with("[^") {
                        escapes.push(start + 1);
                    }
                }
                Node::Delete(_)
                    if native
                        && raw.starts_with('~')
                        && !raw.starts_with("~~")
                        && raw.ends_with('~') =>
                {
                    escapes.extend([start, end - 1]);
                }
                Node::ListItem(item) if native && item.checked.is_some() => {
                    // Definitions may precede the first paragraph in an item.
                    let after_definitions = item
                        .children
                        .iter()
                        .take_while(|child| !matches!(child, Node::Paragraph(_)))
                        .filter_map(|child| child.position().map(|p| p.end.offset))
                        .last()
                        .unwrap_or(start);
                    if let Some(relative) = source
                        .get(after_definitions..end)
                        .and_then(|raw| raw.find('['))
                    {
                        let marker = after_definitions + relative;
                        if source
                            .get(marker..marker + 3)
                            .is_some_and(|value| matches!(value, "[ ]" | "[x]" | "[X]"))
                        {
                            escapes.push(marker);
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(children) = node.children() {
            pending.extend(children);
        }
    }
    if escapes.is_empty() {
        return None;
    }
    escapes.sort_unstable();
    escapes.dedup();
    // Each marker adds one byte; the original 100,000 UTF-16-unit input cap
    // also bounds this derived parse input and its position list.
    let mut output = String::with_capacity(source.len() + escapes.len());
    let mut from = 0;
    for offset in escapes {
        output.push_str(&source[from..offset]);
        output.push('\\');
        from = offset;
    }
    output.push_str(&source[from..]);
    Some(output)
}

fn markdown_definitions(roots: &[markdown_ast::Node]) -> std::collections::HashMap<String, String> {
    let mut definitions = std::collections::HashMap::new();
    let mut pending = roots.iter().collect::<Vec<_>>();
    while let Some(node) = pending.pop() {
        if let markdown_ast::Node::Definition(definition) = node {
            // Traversal visits later definitions first; replacing them keeps
            // CommonMark's first definition, including ones inside containers.
            definitions.insert(definition.identifier.to_lowercase(), definition.url.clone());
        }
        if let Some(children) = node.children() {
            pending.extend(children);
        }
    }
    definitions
}

// Account for the inert HTML the source produces, without creating or rendering
// HTML. These counters use Markdig's escaping for Markdown (not WebUtility's
// Latin-1/supplementary numeric entities used by the native CSV table).
fn markdown_budget(
    roots: &[markdown_ast::Node],
    source: &str,
    native: bool,
) -> Result<(), MarkdownError> {
    use markdown_ast::Node;
    let definitions = markdown_definitions(roots);
    let escaped = |text: &str| {
        text.chars()
            .map(|ch| match ch {
                '&' => 5,
                '<' | '>' => 4,
                '"' => 6,
                '\'' if !native => 5,
                _ => ch.len_utf8(),
            })
            .sum::<usize>()
    };
    let mut bytes = 0usize;
    let mut pending = roots
        .iter()
        .map(|node| (node, false, false))
        .collect::<Vec<_>>();
    while let Some((node, tight, head)) = pending.pop() {
        let mut descend = true;
        match node {
            Node::Text(text) => bytes += escaped(&text.value),
            Node::Html(html) => bytes += escaped(&html.value),
            Node::InlineCode(code) => bytes += 13 + escaped(&code.value),
            Node::Code(code) => {
                bytes += 25
                    + escaped(&code.value)
                    + usize::from(!code.value.is_empty() && !code.value.ends_with('\n'));
                if let Some(lang) = code.lang.as_deref().filter(|lang| !lang.is_empty()) {
                    bytes += 18 + escaped(lang);
                }
            }
            Node::Paragraph(_) => {
                if !tight {
                    bytes += 8;
                }
            }
            Node::Heading(_) => bytes += 10,
            Node::Blockquote(_) => bytes += 27,
            Node::Strong(_) => bytes += 17,
            Node::Emphasis(_) => bytes += 9,
            Node::Delete(_) => bytes += 11,
            Node::Break(_) => bytes += if native { 7 } else { 4 },
            Node::ThematicBreak(_) => bytes += if native { 7 } else { 5 },
            Node::List(list) => {
                bytes += 11;
                if list.ordered && list.start.unwrap_or(1) != 1 {
                    bytes += format!(" start=\"{}\"", list.start.unwrap()).len();
                }
                for child in &list.children {
                    pending.push((child, !list.spread, false));
                }
                descend = false;
            }
            Node::ListItem(item) => {
                bytes += 10;
                if item.checked.is_some() {
                    bytes += 4;
                }
                for child in &item.children {
                    pending.push((child, tight && !item.spread, false));
                }
                descend = false;
            }
            Node::Link(link) => {
                let autolink = node
                    .position()
                    .and_then(|position| source.get(position.start.offset..position.end.offset))
                    .is_some_and(|raw| !raw.starts_with('['));
                if !native || !autolink {
                    bytes += 3 + escaped(&link.url) + if native { 0 } else { 13 };
                }
            }
            Node::LinkReference(link) => {
                if let Some(url) = definitions.get(&link.identifier.to_lowercase()) {
                    bytes += 3 + escaped(url) + if native { 0 } else { 13 };
                }
            }
            Node::Image(image) => {
                bytes +=
                    9 + escaped(if native || !image.alt.is_empty() {
                        &image.alt
                    } else {
                        "image"
                    }) + if native { 0 } else { 13 }
            }
            Node::ImageReference(image) => {
                bytes +=
                    9 + escaped(if native || !image.alt.is_empty() {
                        &image.alt
                    } else {
                        "image"
                    }) + if native { 0 } else { 13 }
            }
            Node::Definition(_) => descend = false,
            Node::Table(table) => {
                bytes += 51;
                for (index, row) in table.children.iter().enumerate() {
                    pending.push((row, false, index == 0));
                    if native {
                        for alignment in &table.align {
                            let alignment = match alignment {
                                markdown_ast::AlignKind::Left => "left",
                                markdown_ast::AlignKind::Center => "center",
                                markdown_ast::AlignKind::Right => "right",
                                _ => continue,
                            };
                            bytes += format!(" style=\"text-align: {alignment};\"").len();
                        }
                    } else {
                        for alignment in &table.align {
                            let alignment = match alignment {
                                markdown_ast::AlignKind::Left => "left",
                                markdown_ast::AlignKind::Center => "center",
                                markdown_ast::AlignKind::Right => "right",
                                _ => continue,
                            };
                            bytes += format!(" align=\"{alignment}\"").len();
                        }
                    }
                }
                descend = false;
            }
            Node::TableRow(_) => bytes += 11,
            Node::TableCell(_) => {
                let _ = head;
                bytes += 10;
            }
            _ => {}
        }
        if bytes > RENDERED {
            return Err(MarkdownError::Limit);
        }
        if descend && let Some(children) = node.children() {
            pending.extend(children.iter().map(|node| (node, tight, head)));
        }
    }
    Ok(())
}

#[derive(Debug)]
enum Content {
    Plain,
    Csv {
        parsed: Result<Csv, CsvError>,
        desktop_bom: Option<Result<Csv, CsvError>>,
    },
    Json {
        native: Result<String, json::JsonError>,
        desktop: Result<String, json::JsonError>,
    },
    Markdown {
        native: Result<Vec<BlockNode>, MarkdownError>,
        desktop: Result<Vec<BlockNode>, MarkdownError>,
        too_long: bool,
    },
}

type MeasuredWidths = Option<(bool, String, f32, Vec<Pixels>)>;

pub(super) struct TextPreview {
    pub(super) format: Format,
    content: Content,
    // Glyph measurements are presentation-only; no file identity or bytes live here.
    widths: RefCell<MeasuredWidths>,
}

impl TextPreview {
    fn csv_result(&self, native: bool) -> Result<&Csv, CsvError> {
        let Content::Csv {
            parsed,
            desktop_bom,
        } = &self.content
        else {
            unreachable!()
        };
        let table = if native {
            parsed
        } else {
            desktop_bom.as_ref().unwrap_or(parsed)
        }
        .as_ref()
        .map_err(|error| *error)?;
        if if native {
            table.native_limit
        } else {
            table.desktop_limit
        } {
            Err(CsvError::Limit)
        } else {
            Ok(table)
        }
    }

    pub(super) fn derive(text: &str, name: &str, mime: &str) -> Self {
        let format = format(name, mime);
        let content = match format {
            Format::Plain => Content::Plain,
            Format::Csv | Format::Tsv => {
                let delimiter = if format == Format::Tsv { '\t' } else { ',' };
                Content::Csv {
                    parsed: csv(text, delimiter),
                    desktop_bom: text
                        .strip_prefix('\u{feff}')
                        .map(|text| csv(text, delimiter)),
                }
            }
            Format::Json => Content::Json {
                native: json::format(text, false),
                desktop: json::format(text, true),
            },
            Format::Markdown => {
                let too_long = text.encode_utf16().count() > MARKDOWN;
                let parse = |native| {
                    if too_long {
                        return Err(MarkdownError::Limit);
                    }
                    let parse_input = |input: &str| {
                        let roots = Arc::new(std::sync::Mutex::new((0usize, Vec::new())));
                        let collect = roots.clone();
                        let mut extensions = MarkdownExtensions::default()
                            .raw_html(false)
                            .block_parser(move |node, _| {
                                if let Some(position) = node.position() {
                                    let mut roots = collect.lock().expect("local Markdown budget");
                                    if position.start.offset >= roots.0 {
                                        roots.0 = position.end.offset;
                                        roots.1.push(node.clone());
                                    }
                                }
                                None
                            });
                        if native {
                            extensions = extensions.plugin(NativeAutolinks);
                        }
                        let blocks = editor_host::parse_markdown(input, Arc::new(extensions))
                            .map_err(|_| MarkdownError::Parse)?;
                        let roots = roots.lock().expect("local Markdown budget").1.clone();
                        Ok::<_, MarkdownError>((blocks, roots))
                    };
                    let (mut blocks, mut roots) = parse_input(text)?;
                    let normalized = markdown_source(text, &roots, native);
                    let input = normalized.as_deref().unwrap_or(text);
                    if normalized.is_some() {
                        (blocks, roots) = parse_input(input)?;
                    }
                    markdown_budget(&roots, input, native)?;
                    let definitions = markdown_definitions(&roots);
                    for block in &mut blocks {
                        inert_block(block, native, &definitions);
                    }
                    Ok(blocks)
                };
                Content::Markdown {
                    native: parse(true),
                    desktop: parse(false),
                    too_long,
                }
            }
        };
        Self {
            format,
            content,
            widths: RefCell::new(None),
        }
    }

    pub(super) fn caption(&self) -> &'static str {
        match self.format {
            Format::Plain => "Raw",
            Format::Csv | Format::Tsv => "Table",
            Format::Json => "Formatted",
            Format::Markdown => "Rendered",
        }
    }

    pub(super) fn available(&self, native: bool) -> bool {
        match &self.content {
            Content::Plain => false,
            Content::Csv { .. } => self.csv_result(native).is_ok(),
            Content::Json { native: n, desktop } => if native { n } else { desktop }.is_ok(),
            Content::Markdown {
                native: n, desktop, ..
            } => if native { n } else { desktop }.is_ok(),
        }
    }

    pub(super) fn notice(&self, native: bool, raw: bool) -> String {
        match &self.content {
            Content::Plain => if native { "Raw text · original file unchanged".into() } else { String::new() },
            Content::Csv { .. } => match self.csv_result(native) {
            Err(CsvError::Quotes(row, col)) => if native {
                "Malformed delimited text. Showing Raw; check its quoting. Original file unchanged.".into()
            } else { format!("Invalid quoting at record {row}, column {col}. Showing Raw.") },
            Err(CsvError::Limit) => if native { "The table preview exceeds the 2 MiB rendering limit. Showing Raw; original file unchanged." } else { "The table preview exceeds the 2 MiB rendering limit. Showing Raw." }.into(),
            Ok(table) => {
                let clipped = table.total_rows > ROWS || table.columns > COLUMNS || table.clipped > 0;
                if native {
                    if clipped { "Preview limited to the first 200 records, 50 columns and 4096 characters per cell. Raw contains the complete file.".into() }
                    else { format!("{} record(s) · first record kept as data · original file unchanged", table.total_rows) }
                } else if raw { String::new() } else {
                    format!("{} records · {} columns. Columns are numbered; the first record is not assumed to be a header.{}", grouped(table.total_rows), grouped(table.columns), if clipped { " Preview limited to 200 records, 50 columns and 4,096 characters per cell. Use Raw for the complete text." } else { "" })
                }
            }
            },
            Content::Json { native: n, desktop } => match if native { n } else { desktop } {
                Ok(_) => if native { "Formatted JSON · original numbers and duplicate keys retained · original file unchanged".into() } else { String::new() },
                Err(json::JsonError::Invalid | json::JsonError::Depth) if native => "Invalid JSON or nesting exceeds 128 levels. Showing Raw; original file unchanged.".into(),
                Err(json::JsonError::Invalid) => "This file is not valid JSON. Showing Raw.".into(),
                Err(json::JsonError::Depth) => "JSON nesting exceeds 128 levels. Showing Raw.".into(),
                Err(_) if native => "Formatted JSON exceeds the 2 MiB rendering limit. Showing Raw; original file unchanged.".into(),
                Err(json::JsonError::DecodedLimit) => "Decoded JSON exceeds the 2 MiB preview limit. Showing Raw.".into(),
                Err(_) => "Formatted JSON exceeds the 2 MiB preview limit. Showing Raw.".into(),
            },
            Content::Markdown { too_long: true, .. } => if native { "Markdown preview is limited to 100,000 characters. Showing Raw; original file unchanged." } else { "Rendered Markdown is limited to 100,000 characters. Showing Raw." }.into(),
            Content::Markdown { native: n, desktop, .. } if !self.available(native) => match if native { n } else { desktop } {
                Err(MarkdownError::Limit) => if native { "Markdown preview exceeds the 2 MiB rendering limit. Showing Raw; original file unchanged." } else { "Rendered Markdown exceeds the 2 MiB preview limit. Showing Raw." }.into(),
                _ => "This Markdown could not be rendered. Showing Raw.".into(),
            },
            Content::Markdown { .. } => if native { "Markdown preview · HTML, images and links are inert · original file unchanged".into() } else if raw { String::new() } else { "Links and images are inert in this preview. Raw retains the original Markdown.".into() },
        }
    }

    pub(super) fn body(
        &self,
        source: &str,
        raw: bool,
        native: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        if raw || !self.available(native) {
            return raw_text(source, native, false, window);
        }
        match &self.content {
            Content::Csv { .. } => self.table(self.csv_result(native).unwrap(), native, window, cx),
            Content::Json { native: n, desktop } => raw_text(
                if native { n } else { desktop }.as_ref().unwrap(),
                native,
                true,
                window,
            ),
            Content::Markdown {
                native: n, desktop, ..
            } => {
                let blocks = if native { n } else { desktop }.as_ref().unwrap();
                let foreground = if native {
                    gpui_kit::rgb(0xf0f1f5).into()
                } else {
                    cx.theme().foreground
                };
                let border = if native {
                    gpui_kit::rgb(0x474c60).into()
                } else {
                    cx.theme().border
                };
                let code = if native {
                    gpui_kit::rgb(0x181b26).into()
                } else {
                    cx.theme().muted
                };
                let mut style = TextViewStyle::default()
                    .with_foreground(foreground)
                    .with_muted_foreground(foreground)
                    .with_border(border)
                    .with_code_background(code)
                    .with_code_block(
                        gpui_kit::StyleRefinement::default()
                            .p(px(12.))
                            .bg(code)
                            .font_family(mono_family()),
                    )
                    .with_inline_code_style(
                        gpui_kit::StyleRefinement::default()
                            .bg(code)
                            .font_family(mono_family()),
                    )
                    .with_table_cell(
                        gpui_kit::StyleRefinement::default()
                            .border_1()
                            .border_color(border)
                            .px(px(if native { 8. } else { 10. }))
                            .py(px(if native { 8. } else { 6. })),
                    )
                    .with_table_head(
                        gpui_kit::StyleRefinement::default()
                            .bg(if native {
                                gpui_kit::rgb(0x24283a).into()
                            } else {
                                cx.theme().muted
                            })
                            .text_color(foreground),
                    )
                    .with_blockquote_style(
                        gpui_kit::StyleRefinement::default()
                            .border_l(px(3.))
                            .border_color(if native {
                                gpui_kit::rgb(0x6477bf).into()
                            } else {
                                border
                            })
                            .pl(px(12.)),
                    );
                if native {
                    style = style.with_heading(|level| {
                        gpui_kit::StyleRefinement::default()
                            .text_size(px(match level {
                                1 => 32.,
                                2 => 24.,
                                3 => 18.72,
                                4 => 16.,
                                5 => 13.28,
                                _ => 10.72,
                            }))
                            .font_weight(FontWeight::BOLD)
                    });
                }
                let context = RenderContext::new(style).with_body_font_size(px(if native {
                    16.
                } else {
                    14.
                }));
                let line_height = normal_line_height(
                    px(if native { 16. } else { 14. }),
                    native,
                    false,
                    window,
                    cx,
                );
                let mut next_order = 0;
                let flow = markdown_flow(
                    blocks,
                    native,
                    false,
                    "root",
                    &context,
                    window,
                    cx,
                    &mut next_order,
                );
                div()
                    .id("file-text-rendered-markdown")
                    .test_support()
                    .w_full()
                    .overflow_x_scroll()
                    .text_color(foreground)
                    .font_family(sans_family(cx))
                    .text_size(px(if native { 16. } else { 14. }))
                    .line_height(line_height)
                    .when(native, |body| body.p(px(16.)))
                    .when(!native, |body| {
                        body.max_w(px(850.)).line_height(gpui_kit::relative(1.55))
                    })
                    .child(flow)
                    .into_any_element()
            }
            _ => raw_text(source, native, false, window),
        }
    }

    fn table(&self, table: &Csv, native: bool, window: &mut Window, cx: &mut App) -> AnyElement {
        let family = sans_family(cx).to_string();
        let font_size = px(if native { 14. } else { 13. });
        let foreground = if native {
            gpui_kit::rgb(0xf0f1f5).into()
        } else {
            cx.theme().foreground
        };
        let border = if native {
            gpui_kit::rgb(0x474c60).into()
        } else {
            cx.theme().border
        };
        let header = if native {
            gpui_kit::rgb(0x24283a).into()
        } else {
            cx.theme().muted
        };
        let widths = {
            let mut cached = self.widths.borrow_mut();
            if cached
                .as_ref()
                .is_none_or(|(old_native, old_family, old_scale, _)| {
                    *old_native != native
                        || *old_family != family
                        || *old_scale != window.scale_factor()
                })
            {
                let columns = table.columns.min(COLUMNS);
                let measure = |value: &str, bold: bool| {
                    value
                        .split('\n')
                        .map(|line| {
                            let mut font = gpui_kit::font(family.clone());
                            if bold {
                                font.weight = FontWeight::BOLD;
                            }
                            let measured = window
                                .text_system()
                                .shape_line(
                                    line.to_owned().into(),
                                    font_size,
                                    &[gpui_kit::TextRun {
                                        len: line.len(),
                                        font,
                                        color: foreground,
                                        background_color: None,
                                        underline: None,
                                        strikethrough: None,
                                    }],
                                    None,
                                )
                                .width;
                            let scale = window.scale_factor();
                            // Shape/layout rounding must not turn a short
                            // intrinsic header into an extra wrapped line.
                            px((f32::from(measured) * scale).ceil() / scale + 1. / scale)
                        })
                        .fold(px(0.), Pixels::max)
                };
                let padding = px(if native { 17. } else { 21. });
                let mut widths = vec![
                    (measure(&table.total_rows.to_string(), true).max(measure("Row", true))
                        + padding)
                        .max(px(if native { 0. } else { 55. })),
                ];
                for column in 0..columns {
                    let mut width = measure(&format!("Column {}", column + 1), true);
                    for row in &table.rows {
                        if let Some(value) = row.get(column) {
                            width = width.max(measure(value, false));
                        }
                    }
                    widths.push(if native {
                        width.min(px(512.)) + padding
                    } else {
                        (width + padding).min(px(420.)).max(px(100.))
                    });
                }
                *cached = Some((native, family.clone(), window.scale_factor(), widths));
            }
            cached.as_ref().unwrap().3.clone()
        };
        let row = |index: Option<usize>| {
            let columns = widths.len() as u64;
            let first = index.map_or(0, |index| (index as u64 + 1) * columns);
            div()
                .flex()
                .items_stretch()
                .w_full()
                .border_l_1()
                .border_color(border)
                .children(widths.iter().enumerate().map(|(column, width)| {
                    let text = match (index, column) {
                        (None, 0) => "Row".to_owned(),
                        (None, col) => format!("Column {col}"),
                        (Some(index), 0) => (index + 1).to_string(),
                        (Some(index), col) => {
                            table.rows[index].get(col - 1).cloned().unwrap_or_default()
                        }
                    };
                    let head = index.is_none() || column == 0;
                    let value = div()
                        .id(SharedString::from(format!(
                            "file-text-cell-{}-{column}",
                            index.map_or_else(|| "head".into(), |index| index.to_string())
                        )))
                        .test_support()
                        .aria_label(text.clone())
                        .w(*width)
                        .flex_shrink_0()
                        .flex_grow(if native { 0. } else { f32::from(*width) })
                        .min_w(*width)
                        .border_r_1()
                        .border_b_1()
                        .border_color(border)
                        .px(px(if native { 8. } else { 10. }))
                        .py(px(if native { 8. } else { 7. }))
                        .text_size(font_size)
                        .line_height(if native {
                            font_size * 1.2
                        } else if head {
                            px(15.)
                        } else {
                            font_size * 1.4
                        })
                        .when(head, |cell| cell.font_weight(FontWeight::BOLD))
                        .when(native && head || !native && index.is_none(), |cell| {
                            cell.bg(header)
                        })
                        .when(!native && column == 0, |cell| {
                            cell.text_color(cx.theme().muted_foreground)
                        });
                    value
                        .child(
                            div()
                                .whitespace_normal()
                                .when(head, |value| value.whitespace_nowrap())
                                .when(!native && index.is_some() && column != 0, |value| {
                                    value.max_h(font_size * 5.6).overflow_hidden()
                                })
                                .child(
                                    CellText {
                                        touch_width: native.then_some(*width),
                                        id: SharedString::from(format!(
                                            "file-cell-text-{index:?}-{column}"
                                        ))
                                        .into(),
                                        value: text.clone().into(),
                                        styled: StyledText::new(text.clone()),
                                        order: first + column as u64,
                                    }
                                    .test_text(text),
                                ),
                        )
                        .into_any_element()
                }))
        };
        let total = widths
            .iter()
            .copied()
            .fold(px(1.), |sum, width| sum + width);
        div()
            .id("file-text-table")
            .test_support()
            .size_full()
            .overflow_x_scroll()
            .text_color(foreground)
            .font_family(family)
            .when(native, |body| body.p(px(16.)).child(csv_handle_motion()))
            .child(
                div()
                    .min_w(total)
                    .when(native, |table| table.w(total))
                    .when(!native, |table| table.w_full())
                    .border_t_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .when(!native, |table| table.h_full())
                    .child(row(None))
                    .child(
                        div()
                            .id("file-text-table-rows")
                            .when(!native, |body| body.flex_1().min_h_0().overflow_y_scroll())
                            .children((0..table.rows.len()).map(|index| row(Some(index)))),
                    ),
            )
            .into_any_element()
    }
}

// GPUI routes a touch drag to its starting hitbox. Once a handle owns
// the gesture, selection needs the cell under the moving finger instead.
fn csv_handle_motion() -> impl IntoElement {
    use gpui_kit::{PlatformInput, TouchDragEvent, TouchPhase};
    canvas(
        |_, _, _| (),
        |_, (), window, _| {
            window.on_mouse_event(|event: &TouchDragEvent, phase, window, cx| {
                if !phase.capture()
                    || event.phase != TouchPhase::Moved
                    || event.start_position == event.position
                    || gpui_kit::base::TextSelection::touch_selection(window, cx)
                        .and_then(|s| s.dragging())
                        .is_none()
                {
                    return;
                }
                let mut motion = event.clone();
                motion.start_position = motion.position;
                cx.stop_propagation();
                window.defer(cx, move |window, cx| {
                    window.dispatch_event(PlatformInput::TouchDrag(motion), cx);
                });
            });
        },
    )
    .absolute()
    .size(px(1.))
}

fn normal_line_height(size: Pixels, native: bool, bold: bool, window: &Window, cx: &App) -> Pixels {
    if !native {
        return size * 1.55;
    }
    let mut font = gpui_kit::font(sans_family(cx));
    if bold {
        font.weight = FontWeight::BOLD;
    }
    let font = window.text_system().resolve_font(&font);
    // GPUI's platform metrics store descenders below the baseline as negative.
    window.text_system().ascent(font, size) - window.text_system().descent(font, size)
}

fn heading_size(level: u8, native: bool) -> Pixels {
    px(if native { 16. } else { 14. })
        * match level {
            1 => 2.,
            2 => 1.5,
            3 => 1.17,
            4 => 1.,
            5 => 0.83,
            _ => 0.67,
        }
}

fn markdown_margin(block: &BlockNode, native: bool, tight: bool) -> Pixels {
    match block {
        BlockNode::Heading { level, .. } => {
            heading_size(*level, native)
                * match level {
                    1 => 0.67,
                    2 => 0.83,
                    3 => 1.,
                    4 => 1.33,
                    5 => 1.67,
                    _ => 2.33,
                }
        }
        BlockNode::Paragraph(_) if tight => px(0.),
        BlockNode::Paragraph(_)
        | BlockNode::Blockquote { .. }
        | BlockNode::List { .. }
        | BlockNode::CodeBlock(_) => px(if native { 16. } else { 14. }),
        BlockNode::HorizontalRule { .. } => px(if native { 8. } else { 7. }),
        _ => px(0.),
    }
}

fn paragraph_element(
    paragraph: &Paragraph,
    id: String,
    document_order: u64,
    context: &RenderContext,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    // The inert projection already flattened links and images into literal
    // text. Use those same UTF-8 offsets for selection and painted marks.
    let mut text = String::new();
    let mut highlights = Vec::new();
    for node in paragraph.children() {
        let start = text.len();
        text.push_str(node.text());
        for (range, mark) in node.mark_runs() {
            highlights.push((
                start + range.start..start + range.end,
                gpui_kit::HighlightStyle {
                    font_weight: mark.bold.then_some(FontWeight::BOLD),
                    font_style: mark.italic.then_some(gpui_kit::FontStyle::Italic),
                    background_color: mark
                        .highlight
                        .or_else(|| mark.code.then(|| context.style().code_background())),
                    strikethrough: mark.strikethrough.then_some(gpui_kit::StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    underline: mark.underline.then_some(gpui_kit::UnderlineStyle {
                        thickness: px(1.),
                        color: None,
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ));
        }
    }
    gpui_kit::base::SelectableText::new(SharedString::from(id), text.clone())
        .document_order(document_order)
        .highlights(highlights)
        .test_text(text)
        .into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
)]
fn markdown_flow(
    blocks: &[BlockNode],
    native: bool,
    tight: bool,
    path: &str,
    context: &RenderContext,
    window: &mut Window,
    cx: &mut App,
    next_order: &mut u64,
) -> AnyElement {
    let mut flow = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .text_color(context.style().foreground());
    let mut previous_margin = px(0.);
    for (index, block) in blocks.iter().enumerate() {
        if matches!(block, BlockNode::Definition { .. } | BlockNode::Unknown) {
            continue;
        }
        let margin = markdown_margin(block, native, tight);
        let id = format!("{path}-{index}");
        let content = match block {
            BlockNode::Paragraph(paragraph) => {
                let order = *next_order;
                *next_order += 1;
                div()
                    .id(SharedString::from(format!("file-md-paragraph-{id}")))
                    .test_support()
                    .text_color(context.style().foreground())
                    .text_size(px(if native { 16. } else { 14. }))
                    .line_height(normal_line_height(
                        px(if native { 16. } else { 14. }),
                        native,
                        false,
                        window,
                        cx,
                    ))
                    .child(paragraph_element(
                        paragraph,
                        format!("file-md-leaf-{id}"),
                        order,
                        context,
                        window,
                        cx,
                    ))
                    .into_any_element()
            }
            BlockNode::Heading {
                level, children, ..
            } => {
                let size = heading_size(*level, native);
                let order = *next_order;
                *next_order += 1;
                div()
                    .id(SharedString::from(format!("file-md-heading-{id}")))
                    .test_support()
                    .text_color(context.style().foreground())
                    .text_size(size)
                    .line_height(normal_line_height(size, native, true, window, cx))
                    .font_weight(FontWeight::BOLD)
                    .child(paragraph_element(
                        children,
                        format!("file-md-leaf-{id}"),
                        order,
                        &context.clone().with_body_font_size(size),
                        window,
                        cx,
                    ))
                    .into_any_element()
            }
            BlockNode::Table(table) => {
                markdown_table(table, native, &id, context, window, cx, next_order)
            }
            BlockNode::Root { children, .. } | BlockNode::Surface { children, .. } => {
                markdown_flow(
                    children, native, tight, &id, context, window, cx, next_order,
                )
            }
            BlockNode::Blockquote { children, .. } => div()
                .border_l(px(3.))
                .border_color(if native {
                    gpui_kit::rgb(0x6477bf).into()
                } else {
                    cx.theme().border
                })
                .pl(px(12.))
                .mr(px(40.))
                .child(markdown_flow(
                    children, native, false, &id, context, window, cx, next_order,
                ))
                .into_any_element(),
            BlockNode::List {
                children,
                ordered,
                start,
                ..
            } => {
                let mut list = div().flex().flex_col().pl(px(40.)).min_w_0();
                for (item_index, item) in children.iter().enumerate() {
                    if let BlockNode::ListItem {
                        children, spread, ..
                    } = item
                    {
                        let marker = if *ordered {
                            format!("{}.", start.unwrap_or(1) + item_index as u32)
                        } else {
                            "•".into()
                        };
                        list = list.child(
                            div()
                                .relative()
                                .w_full()
                                .min_w_0()
                                .child(
                                    div()
                                        .absolute()
                                        .left(px(-28.))
                                        .w(px(22.))
                                        .text_right()
                                        .child(marker),
                                )
                                .child(markdown_flow(
                                    children,
                                    native,
                                    !*spread,
                                    &format!("{id}-{item_index}"),
                                    context,
                                    window,
                                    cx,
                                    next_order,
                                )),
                        );
                    }
                }
                list.into_any_element()
            }
            _ => block.render_with_id(
                SharedString::from(format!("file-md-block-{id}")),
                FlowPosition::at(&[block], 0, true).first(true).last(true),
                context,
                window,
                cx,
            ),
        };
        flow = flow.child(div().pt(previous_margin.max(margin)).child(content));
        previous_margin = margin;
    }
    flow.pb(previous_margin).into_any_element()
}

fn measure_paragraph(
    paragraph: &Paragraph,
    size: Pixels,
    bold: bool,
    window: &Window,
    cx: &App,
) -> Pixels {
    let mut line = String::new();
    let mut runs = Vec::new();
    let mut width = px(0.);
    let flush = |line: &mut String, runs: &mut Vec<gpui_kit::TextRun>, width: &mut Pixels| {
        if !line.is_empty() {
            *width = (*width).max(
                window
                    .text_system()
                    .shape_line(std::mem::take(line).into(), size, runs, None)
                    .width,
            );
        }
        runs.clear();
    };
    for node in paragraph.children() {
        let text = node.text();
        let mut boundaries = vec![0, text.len()];
        for (range, _) in node.mark_runs() {
            boundaries.extend([range.start, range.end]);
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        for range in boundaries
            .windows(2)
            .map(|pair| pair[0]..pair[1])
            .filter(|range| !range.is_empty())
        {
            let mut mark = editor_host::TextMark::default();
            for (marked, style) in node.mark_runs() {
                if marked.start <= range.start && marked.end >= range.end {
                    mark.merge(style.clone());
                }
            }
            let mut font = gpui_kit::font(if mark.code {
                mono_family().into()
            } else {
                sans_family(cx)
            });
            if bold || mark.bold {
                font.weight = FontWeight::BOLD;
            }
            if mark.italic {
                font.style = gpui_kit::FontStyle::Italic;
            }
            for part in text[range].split_inclusive('\n') {
                let value = part.strip_suffix('\n').unwrap_or(part);
                if !value.is_empty() {
                    line.push_str(value);
                    runs.push(gpui_kit::TextRun {
                        len: value.len(),
                        font: font.clone(),
                        color: cx.theme().foreground,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
                if part.ends_with('\n') {
                    flush(&mut line, &mut runs, &mut width);
                }
            }
        }
    }
    flush(&mut line, &mut runs, &mut width);
    width
}

fn markdown_table(
    table: &Table,
    native: bool,
    path: &str,
    context: &RenderContext,
    window: &mut Window,
    cx: &mut App,
    next_order: &mut u64,
) -> AnyElement {
    let rows = table
        .rows()
        .map(|row| row.collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![px(0.); columns];
    let scale = window.scale_factor();
    for (row_index, row) in rows.iter().enumerate() {
        for (column, paragraph) in row.iter().enumerate() {
            let content = measure_paragraph(paragraph, px(14.), row_index == 0, window, cx);
            widths[column] = widths[column].max(if native {
                content.min(px(512.))
            } else {
                content
            });
        }
    }
    for width in &mut widths {
        *width =
            px((f32::from(*width) * scale).ceil() / scale) + px(if native { 17. } else { 21. });
    }
    let total = widths
        .iter()
        .copied()
        .fold(px(1.), |sum, width| sum + width);
    let border = if native {
        gpui_kit::rgb(0x474c60).into()
    } else {
        cx.theme().border
    };
    let cell_context = context.clone().with_body_font_size(px(14.));
    let mut result = div()
        .id(SharedString::from(format!("file-md-table-{path}")))
        .test_support()
        .flex()
        .flex_col()
        .w(total)
        .flex_shrink_0()
        .border_l_1()
        .border_t_1()
        .border_color(border)
        .text_color(context.style().foreground())
        .font_family(sans_family(cx))
        .text_size(px(14.));
    for (row_index, row) in rows.iter().enumerate() {
        let mut rendered = div().flex().items_stretch().w_full();
        for (column, width) in widths.iter().enumerate() {
            let mut cell = div()
                .id(SharedString::from(format!(
                    "file-md-cell-{path}-{row_index}-{column}"
                )))
                .test_support()
                .w(*width)
                .min_w(*width)
                .flex_shrink_0()
                .border_r_1()
                .border_b_1()
                .border_color(border)
                .text_color(context.style().foreground())
                .px(px(if native { 8. } else { 10. }))
                .py(px(if native { 8. } else { 6. }))
                .line_height(normal_line_height(
                    px(14.),
                    native,
                    row_index == 0,
                    window,
                    cx,
                ))
                .when(row_index == 0, |cell| cell.font_weight(FontWeight::BOLD))
                .when(native && row_index == 0, |cell| {
                    cell.bg(gpui_kit::rgb(0x24283a))
                });
            if native {
                cell = match table.column_aligns().get(column) {
                    Some(editor_host::ColumnAlign::Center) => cell.text_center(),
                    Some(editor_host::ColumnAlign::Right) => cell.text_right(),
                    _ => cell.text_left(),
                };
            } else if row_index == 0 {
                cell = cell.text_center();
            }
            if let Some(paragraph) = row.get(column) {
                let order = *next_order;
                *next_order += 1;
                cell = cell.child(paragraph_element(
                    paragraph,
                    format!("file-md-leaf-{path}-{row_index}-{column}"),
                    order,
                    &cell_context,
                    window,
                    cx,
                ));
            }
            rendered = rendered.child(cell);
        }
        result = result.child(rendered);
    }
    result.into_any_element()
}

pub(super) fn mono_family() -> &'static str {
    if cfg!(target_os = "android") {
        "Droid Sans Mono"
    } else if cfg!(target_arch = "wasm32") {
        "Fira Mono"
    } else {
        "monospace"
    }
}

fn sans_family(cx: &App) -> SharedString {
    if cfg!(target_os = "android") {
        "Roboto".into()
    } else if crate::item::rich_text_fonts_ready(cx) {
        "Figtree".into()
    } else {
        cx.theme().font_family.clone()
    }
}

pub(super) fn raw_text(text: &str, native: bool, formatted: bool, window: &Window) -> AnyElement {
    let line_height = if native {
        // FilePresentation's pre inherits16px and normal line height. The
        // registered Droid Sans Mono has zero leading and signed descenders.
        let font = window
            .text_system()
            .resolve_font(&gpui_kit::font(mono_family()));
        window.text_system().ascent(font, px(16.)) - window.text_system().descent(font, px(16.))
    } else {
        px(15.)
    };
    let pre = div()
        .id("file-text-pre")
        .test_support()
        .w_full()
        .min_w_0()
        .when(native, |body| {
            body.my(px(16.)).p(px(if formatted { 12. } else { 16. }))
        })
        .when(native && formatted, |body| body.bg(gpui_kit::rgb(0x181b26)))
        .font_family(mono_family())
        .text_size(px(if native { 16. } else { 13. }))
        .line_height(line_height)
        .whitespace_normal()
        .when(native, |body| body.text_color(gpui_kit::rgb(0xf0f1f5)))
        .child(
            gpui_kit::base::SelectableText::new("file-text-selection", text.to_owned())
                .test_text(text.to_owned()),
        );
    if native && formatted {
        div().w_full().p(px(16.)).child(pre).into_any_element()
    } else {
        pre.into_any_element()
    }
}

fn grouped(value: usize) -> String {
    let text = value.to_string();
    text.chars()
        .enumerate()
        .flat_map(|(i, ch)| {
            if i > 0 && (text.len() - i).is_multiple_of(3) {
                vec![',', ch]
            } else {
                vec![ch]
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Modifiers, TestAppContext, VisualTestContext, WindowBounds, WindowOptions};

    #[test]
    fn csv_keeps_first_record_quoted_lines_empty_fields_and_validates_late_errors() {
        let table = csv(
            "Name,Note,Empty\r\nAlice,\"line one\nline \"\"two\"\"\",\r\nBob,done,\r\n",
            ',',
        )
        .unwrap();
        assert_eq!(table.total_rows, 3);
        assert_eq!(table.columns, 3);
        assert_eq!(table.rows[0], ["Name", "Note", "Empty"]);
        assert_eq!(table.rows[1], ["Alice", "line one\nline \"two\"", ""]);
        assert_eq!(table.rows[2], ["Bob", "done", ""]);
        let late = format!("{}bad\"quote", "ok,a\n".repeat(200));
        assert!(matches!(csv(&late, ','), Err(CsvError::Quotes(201, 1))));
        assert!(matches!(
            csv("\"closed\" tail", ','),
            Err(CsvError::Quotes(1, 1))
        ));
        assert!(matches!(
            csv("\"unfinished", ','),
            Err(CsvError::Quotes(1, 1))
        ));
        let tab = csv("\"a\tb\"\t\"\"\n\t", '\t').unwrap();
        assert_eq!(tab.rows, [vec!["a\tb", ""], vec!["", ""]]);
    }

    #[test]
    fn csv_caps_utf16_without_splitting_emoji_and_counts_every_record_and_column() {
        let text = format!("{}🙂tail", "a".repeat(4095));
        let table = csv(&text, ',').unwrap();
        assert_eq!(table.rows[0][0], format!("{}…", "a".repeat(4095)));
        assert_eq!(table.clipped, 1);
        let text = vec![vec!["x"; 51].join(","); 201].join("\n");
        let table = csv(&text, ',').unwrap();
        assert_eq!((table.total_rows, table.columns), (201, 51));
        assert_eq!((table.rows.len(), table.rows[0].len()), (200, 50));
        let expanded = vec![vec!["&".repeat(50); 50].join(","); 200].join("\n");
        assert!(expanded.len() < 1024 * 1024);
        assert!(csv(&expanded, ',').unwrap().desktop_limit);
    }

    fn inspect_paragraph(
        paragraph: &Paragraph,
        text: &mut String,
        marks: &mut Vec<gpui_kit::base::text::editor_host::TextMark>,
    ) {
        for node in paragraph.children() {
            assert!(node.as_image().is_none());
            assert!(node.as_custom().is_none());
            text.push_str(node.text());
            for (_, mark) in node.mark_runs() {
                assert!(mark.link.is_none());
                marks.push(mark.clone());
            }
        }
    }
    fn inspect(
        blocks: &[BlockNode],
        text: &mut String,
        marks: &mut Vec<gpui_kit::base::text::editor_host::TextMark>,
    ) {
        for block in blocks {
            match block {
                BlockNode::Paragraph(value)
                | BlockNode::Heading {
                    children: value, ..
                } => inspect_paragraph(value, text, marks),
                BlockNode::Table(table) => {
                    for row in table.rows() {
                        for cell in row {
                            inspect_paragraph(cell, text, marks);
                        }
                    }
                }
                BlockNode::Root { children, .. }
                | BlockNode::Blockquote { children, .. }
                | BlockNode::List { children, .. }
                | BlockNode::ListItem { children, .. } => inspect(children, text, marks),
                _ => {}
            }
        }
    }

    #[test]
    fn markdown_retains_literal_html_and_styling_while_removing_all_images_links_and_tasks() {
        let source = "# Preview\n\n**bold** *italic* ~~struck~~\n\n[Inert **link**](https://example.com/test) ![Sample alt](https://example.com/image.png)\n\n<b>literal HTML</b>\n\n<https://example.com/auto>\n\n| A | B |\n|---|---|\n| [cell](file:///secret) | x |\n\n- [x] checked";
        let preview = TextPreview::derive(source, "preview.md", "application/octet-stream");
        let Content::Markdown {
            native: Ok(native),
            desktop: Ok(desktop),
            ..
        } = preview.content
        else {
            panic!("formatted Markdown")
        };
        for (native_mode, blocks) in [(true, native), (false, desktop)] {
            let (mut text, mut marks) = (String::new(), Vec::new());
            inspect(&blocks, &mut text, &mut marks);
            assert!(text.contains("Inert link (https://example.com/test)"));
            assert!(text.contains("[Image: Sample alt]"));
            assert!(text.contains("<b>literal HTML</b>"));
            assert!(text.contains("cell (file:///secret)"));
            assert!(text.contains("[x] checked"));
            if native_mode {
                assert!(!text.contains("https://example.com/auto (https://example.com/auto)"));
            }
            assert!(marks.iter().any(|mark| mark.bold));
            assert!(marks.iter().any(|mark| mark.italic));
            assert!(marks.iter().any(|mark| mark.strikethrough));
        }
    }

    #[test]
    fn markdown_footnotes_follow_commonmark_references_and_literal_definitions() {
        for (source, expected) in [
            (
                "See[^n].\n\n[^n]: https://example.com/n",
                "See^n (https://example.com/n).",
            ),
            (
                "See[^n].\n\n[^n]: footnote words",
                "See[^n].[^n]: footnote words",
            ),
            (
                "[label][id]\n\n[id]: https://example.com/ref",
                "label (https://example.com/ref)",
            ),
            (
                "[**label**][ID]\n\n[id]: https://example.com/first\n[id]: https://example.com/ignored",
                "label (https://example.com/first)",
            ),
        ] {
            let preview = TextPreview::derive(source, "syntax.md", "text/markdown");
            let Content::Markdown {
                native: Ok(native),
                desktop: Ok(desktop),
                ..
            } = preview.content
            else {
                panic!("formatted Markdown: {source}")
            };
            for blocks in [native, desktop] {
                let (mut text, mut marks) = (String::new(), Vec::new());
                inspect(&blocks, &mut text, &mut marks);
                assert_eq!(text, expected);
                assert!(!marks.iter().any(|mark| mark.italic), "no footnote styling");
            }
        }
    }

    #[test]
    fn markdown_native_preserves_task_spelling_and_single_tildes_with_inner_marks() {
        let preview = TextPreview::derive(
            "~**one**~ and ~~two~~\n\n- [X] **done**\n- [ ] todo",
            "syntax.md",
            "text/markdown",
        );
        let Content::Markdown {
            native: Ok(native),
            desktop: Ok(desktop),
            ..
        } = preview.content
        else {
            panic!("formatted Markdown")
        };
        for (native_mode, blocks) in [(true, native), (false, desktop)] {
            let (mut text, mut marks) = (String::new(), Vec::new());
            inspect(&blocks, &mut text, &mut marks);
            assert_eq!(
                text,
                if native_mode {
                    "~one~ and two[X] done[ ] todo"
                } else {
                    "one and two[x] done[ ] todo"
                }
            );
            assert_eq!(
                marks.iter().any(|mark| mark.bold && mark.strikethrough),
                !native_mode
            );
            assert!(marks.iter().any(|mark| mark.bold));
            assert!(marks.iter().any(|mark| mark.strikethrough));
        }
    }

    #[test]
    fn markdown_conformance_escapes_leave_escaped_markers_inline_code_and_fences_unchanged() {
        let source = "\\[^n] [\\^n] \\~one\\~ \\[X]\n\n`[^n] ~one~ - [X]`\n\n```md\n[^n]: words\n~one~\n- [X] done\n```\n\nSee[^n].\n\n[^n]: footnote words";
        let preview = TextPreview::derive(source, "syntax.md", "text/markdown");
        let Content::Markdown {
            native: Ok(native),
            desktop: Ok(desktop),
            ..
        } = preview.content
        else {
            panic!("formatted Markdown")
        };
        for blocks in [native, desktop] {
            let (mut text, mut marks) = (String::new(), Vec::new());
            inspect(&blocks, &mut text, &mut marks);
            assert!(text.starts_with("[^n] [^n] ~one~ [X]"), "{text}");
            assert!(
                text.contains("[^n] ~one~ - [X]"),
                "inline code remains literal"
            );
            assert!(text.ends_with("See[^n].[^n]: footnote words"));
            let code = blocks
                .iter()
                .find_map(|block| match block {
                    BlockNode::CodeBlock(code) => Some(code.code()),
                    _ => None,
                })
                .expect("fenced code block");
            assert_eq!(code.as_ref(), "[^n]: words\n~one~\n- [X] done");
        }
    }

    #[test]
    fn mime_wins_and_malformed_previews_keep_raw_with_source_notices() {
        assert_eq!(format("x.json", "TEXT/CSV; charset=utf-8"), Format::Csv);
        assert_eq!(format("x.md", "application/xml"), Format::Plain);
        assert_eq!(format("x.TSV", "text/plain"), Format::Tsv);
        let malformed = TextPreview::derive("\"bad", "x.csv", "application/octet-stream");
        assert!(!malformed.available(true));
        assert_eq!(malformed.caption(), "Table");
        assert_eq!(
            malformed.notice(true, true),
            "Malformed delimited text. Showing Raw; check its quoting. Original file unchanged."
        );
        assert_eq!(
            malformed.notice(false, true),
            "Invalid quoting at record 1, column 1. Showing Raw."
        );
        let too_long = TextPreview::derive(&"🙂".repeat(50_001), "x.md", "text/plain");
        assert!(!too_long.available(true));
        assert_eq!(
            too_long.notice(false, true),
            "Rendered Markdown is limited to 100,000 characters. Showing Raw."
        );
    }

    #[test]
    fn csv_native_unicode_budget_and_second_bom_follow_each_source_presentation() {
        assert_eq!(escaped_len("é🙂", true), 15);
        assert_eq!(escaped_len("é🙂", false), 6);
        let source = vec![vec!["🙂".repeat(23); 50].join(","); 200].join("\n");
        assert!(source.len() < 1024 * 1024);
        let preview = TextPreview::derive(&source, "emoji.csv", "text/csv");
        assert!(!preview.available(true));
        assert!(preview.available(false));
        let preview = TextPreview::derive("\u{feff}a,b", "bom.csv", "text/csv");
        assert_eq!(preview.csv_result(true).unwrap().rows[0][0], "\u{feff}a");
        assert_eq!(preview.csv_result(false).unwrap().rows[0][0], "a");
    }

    #[test]
    fn markdown_budget_bounds_escaped_output_and_empty_alt_keeps_source_copy() {
        let paragraph = |count| {
            markdown_ast::Node::Paragraph(markdown_ast::Paragraph {
                children: vec![markdown_ast::Node::Text(markdown_ast::Text {
                    value: "&".repeat(count),
                    position: None,
                })],
                position: None,
            })
        };
        assert!(markdown_budget(&[paragraph((RENDERED - 8) / 5)], "", true).is_ok());
        assert!(matches!(
            markdown_budget(&[paragraph((RENDERED - 8) / 5 + 1)], "", true),
            Err(MarkdownError::Limit)
        ));
        let preview = TextPreview::derive(
            "![](https://example.com/no-request)",
            "empty.md",
            "text/markdown",
        );
        let Content::Markdown {
            native: Ok(native),
            desktop: Ok(desktop),
            ..
        } = preview.content
        else {
            panic!("Markdown")
        };
        for (blocks, expected) in [(native, "[Image: ]"), (desktop, "[Image: image]")] {
            let (mut text, mut marks) = (String::new(), Vec::new());
            inspect(&blocks, &mut text, &mut marks);
            assert_eq!(text, expected);
        }
    }

    struct PreviewProbe {
        preview: TextPreview,
        source: String,
        native: bool,
    }

    impl Render for PreviewProbe {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                self.preview
                    .body(&self.source, false, self.native, window, cx),
            )
        }
    }

    fn preview_window(
        source: &str,
        name: &str,
        mime: &str,
        native: bool,
        cx: &mut TestAppContext,
    ) -> VisualTestContext {
        let source = source.to_owned();
        let name = name.to_owned();
        let mime = mime.to_owned();
        let (window, _) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Point::default(),
                        size(px(900.), px(700.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|_| PreviewProbe {
                        preview: TextPreview::derive(&source, &name, &mime),
                        source,
                        native,
                    })
                },
            )
            .unwrap()
        });
        let mut cx = VisualTestContext::from_window(window, cx);
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        cx
    }

    /// The middle of the character at `index` in the painted `text`. The
    /// headless text system shapes every character at the width of its `m` em,
    /// so the caret boundary is the sum of the shaped prefix advances.
    fn char_point(window: &Window, text: &str, index: usize, font_size: Pixels) -> Point<Pixels> {
        let snapshot = gpui_kit::base::test_support::texts(window)
            .into_iter()
            .find(|snapshot| snapshot.text() == text)
            .unwrap_or_else(|| panic!("no painted text {text:?}"));
        let bounds = snapshot.bounds();
        let font = window
            .text_system()
            .resolve_font(&gpui_kit::font("headless"));
        let mut x = bounds.left();
        for ch in text.chars().take(index) {
            x += window.text_system().layout_width(font, font_size, ch);
        }
        point(x + px(1.), bounds.top() + bounds.size.height / 2.)
    }

    fn copy_selection(cx: &mut VisualTestContext) -> String {
        cx.update(|window, cx| {
            let _ = window.draw(cx);
            gpui_kit::base::TextSelection::selected_text(window, cx)
        })
    }

    fn shift_select(
        cx: &mut VisualTestContext,
        start: Point<Pixels>,
        end: Point<Pixels>,
    ) -> String {
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(start, MouseButton::Left, Modifiers::default());
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        cx.simulate_mouse_down(end, MouseButton::Left, shift);
        cx.simulate_mouse_up(end, MouseButton::Left, shift);
        copy_selection(cx)
    }

    fn drag_select(cx: &mut VisualTestContext, start: Point<Pixels>, end: Point<Pixels>) -> String {
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        copy_selection(cx)
    }

    #[gpui_kit::test]
    fn csv_long_press_across_rows_copies_the_final_range(cx: &mut TestAppContext) {
        use gpui_kit::{LongPressEvent, PlatformInput, TouchPhase, test::TestWindowExt};
        cx.update(gpui_kit::init);
        let mut cx = preview_window(
            "Alice,Seven,Café terrace\nBob,385,Bikes walkers",
            "order.csv",
            "text/csv",
            true,
            cx,
        );
        cx.update(|w, cx| {
            let start_position = char_point(w, "Seven", 1, px(14.));
            let end = char_point(w, "Bikes walkers", 4, px(14.));
            for (phase, position) in [
                (TouchPhase::Started, start_position),
                (TouchPhase::Moved, end),
                (TouchPhase::Ended, end),
            ] {
                w.dispatch_event(
                    PlatformInput::LongPress(LongPressEvent {
                        phase,
                        start_position,
                        position,
                    }),
                    cx,
                );
                w.render_frame(cx);
            }
            assert_eq!(
                gpui_kit::base::TextSelection::selected_text(w, cx),
                "Seven\nCafé terrace\n2\nBob\n385\nBike"
            );
            w.render_frame(cx);
            let selection =
                gpui_kit::base::TextSelection::touch_selection(w, cx).expect("touch handles");
            assert!(!selection.is_empty());
            assert!(selection.start().top() < selection.end().top());
            gpui_kit::base::TextSelection::clear(w, cx);
        });
    }

    #[gpui_kit::test]
    fn csv_partial_selections_copy_cells_in_visual_reading_order(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = "Name,Ordered,Meal\nAlice,Seven,Café terrace\nBob,385,Bikes walkers\n";
        for native in [false, true] {
            let mut cx = preview_window(source, "order.csv", "text/csv", native, cx);
            let font_size = px(if native { 14. } else { 13. });
            // Shift-click from a header cell into a later data row: partial
            // first and last cells, every cell between them in reading order.
            let (start, end) = cx.update(|window, _| {
                (
                    char_point(window, "Column 2", 3, font_size),
                    char_point(window, "Café terrace", 5, font_size),
                )
            });
            assert_eq!(
                shift_select(&mut cx, start, end),
                "umn 2\nColumn 3\n1\nName\nOrdered\nMeal\n2\nAlice\nSeven\nCafé ",
                "shift-click from the header row, native: {native}"
            );
            let (start, end) = cx.update(|window, _| {
                (
                    char_point(window, "Column 2", 3, font_size),
                    char_point(window, "Column 3", 4, font_size),
                )
            });
            assert_eq!(
                shift_select(&mut cx, start, end),
                "umn 2\nColu",
                "shift-click across header cells, native: {native}"
            );
            // Dragging from row 2 into row 3 keeps document order, including
            // the row-number cell and full middle cells.
            let (start, end) = cx.update(|window, _| {
                (
                    char_point(window, "Seven", 1, font_size),
                    char_point(window, "Bikes walkers", 4, font_size),
                )
            });
            assert_eq!(
                drag_select(&mut cx, start, end),
                "even\nCafé terrace\n3\nBob\n385\nBike",
                "drag from row 2 into row 3, native: {native}"
            );
        }
    }

    #[gpui_kit::test]
    fn markdown_partial_selection_copies_rendered_blocks_in_visual_order(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = "# Release notes\n\nLead **paragraph** closes here.\n\n- First step\n  - Nested detail\n- Second step\n\n> Quoted words\n\n| Plan | Owner |\n| --- | --- |\n| Alpha | Café team |\n\nClosing paragraph.\n";
        for native in [false, true] {
            let mut cx = preview_window(source, "notes.md", "text/markdown", native, cx);
            let body = px(if native { 16. } else { 14. });
            let (start, end) = cx.update(|window, _| {
                (
                    char_point(window, "Release notes", 8, heading_size(1, native)),
                    char_point(window, "Café team", 5, px(14.)),
                )
            });
            assert_eq!(
                shift_select(&mut cx, start, end),
                "notes\nLead paragraph closes here.\nFirst step\nNested detail\nSecond step\nQuoted words\nPlan\nOwner\nAlpha\nCafé ",
                "heading to table cell, native: {native}"
            );
            // Nested list content follows its parent item; the inert bullet
            // decoration is not part of the copied text.
            let (start, end) = cx.update(|window, _| {
                (
                    char_point(window, "First step", 2, body),
                    char_point(window, "Second step", 5, body),
                )
            });
            assert_eq!(
                shift_select(&mut cx, start, end),
                "rst step\nNested detail\nSecon",
                "nested list content, native: {native}"
            );
        }
    }
}
