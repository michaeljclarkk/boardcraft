//! Retained native document nodes for the item update editor. Text inputs edit
//! paragraphs/cells; containers keep lists and tables structural at the save boundary.
use super::composer;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Document {
    pub nodes: Vec<Node>,
    pub active: Uuid,
}

pub(super) struct ClipboardSlice {
    pub text: String,
    pub html: String,
}

pub(super) struct TableCell<'a> {
    pub node: &'a Node,
    pub row: u16,
    pub column: u16,
    pub rowspan: u16,
    pub colspan: u16,
}

pub(super) struct TableLayout<'a> {
    pub cells: Vec<TableCell<'a>>,
    pub rows: u16,
    pub columns: u16,
    pub widths: Vec<Option<u32>>,
}

impl TableLayout<'_> {
    /// GPUI has uniform grid tracks. Reducing fully specified integer widths
    /// gives exact column boundaries without rounding a width to a proportion.
    pub fn fixed_tracks(&self) -> Option<(Vec<u16>, u16, f32)> {
        let widths = self.widths.iter().copied().collect::<Option<Vec<_>>>()?;
        if widths.is_empty() {
            return None;
        }
        fn gcd(mut a: u32, mut b: u32) -> u32 {
            while b != 0 {
                (a, b) = (b, a % b);
            }
            a
        }
        let divisor = widths.iter().copied().reduce(gcd)?;
        if divisor == 0 {
            return None;
        }
        let total = widths.iter().map(|width| u64::from(*width)).sum::<u64>();
        let tracks = total / u64::from(divisor);
        if tracks > i16::MAX as u64 - 1 {
            return None;
        }
        let mut at = 0u16;
        let mut boundaries = vec![0];
        for width in widths {
            at += (width / divisor) as u16;
            boundaries.push(at);
        }
        Some((boundaries, tracks as u16, total as f32))
    }
}

/// Resolve cell occupancy once for accepted bodies and the retained editor.
/// Section elements do not add rows; cells below a rowspan skip occupied slots.
pub(super) fn table_layout(children: &[Node]) -> TableLayout<'_> {
    fn rows<'a>(nodes: &'a [Node], result: &mut Vec<&'a [Node]>) {
        for node in nodes {
            if let Node::Container { tag, children, .. } = node {
                if tag == "tr" {
                    result.push(children);
                } else if matches!(tag.as_str(), "tbody" | "thead" | "tfoot") {
                    rows(children, result);
                }
            }
        }
    }
    let mut source_rows = Vec::new();
    rows(children, &mut source_rows);
    let mut occupied = Vec::<usize>::new();
    let mut cells = Vec::new();
    let mut widths = Vec::new();
    // Grid line coordinates are signed 16-bit. Bound malformed imported spans
    // without changing their retained source attributes.
    const LIMIT: usize = 512;
    let row_count = source_rows.len().min(LIMIT);
    for (row, nodes) in source_rows.into_iter().take(LIMIT).enumerate() {
        let mut column = 0;
        for node in nodes {
            let Node::Container { tag, attrs, .. } = node else {
                continue;
            };
            if !matches!(tag.as_str(), "td" | "th") {
                continue;
            }
            let source = format!("{tag}{attrs}");
            let span = |name| {
                composer::attribute(&source, name)
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, LIMIT)
            };
            let colspan = span("colspan");
            let rowspan = span("rowspan").min(row_count - row);
            while column + colspan <= LIMIT
                && (column..column + colspan)
                    .any(|at| occupied.get(at).is_some_and(|until| *until > row))
            {
                column += 1;
            }
            if column + colspan > LIMIT {
                break;
            }
            occupied.resize(occupied.len().max(column + colspan), 0);
            for until in &mut occupied[column..column + colspan] {
                *until = row + rowspan;
            }
            if row == 0 {
                let cell_widths = composer::attribute(&source, "colwidth")
                    .map(|value| {
                        value
                            .split(',')
                            .map(|width| width.parse::<u32>().ok().filter(|width| *width > 0))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                widths.resize(column + colspan, None);
                for offset in 0..colspan {
                    widths[column + offset] = cell_widths.get(offset).copied().flatten();
                }
            }
            cells.push(TableCell {
                node,
                row: row as u16,
                column: column as u16,
                rowspan: rowspan as u16,
                colspan: colspan as u16,
            });
            column += colspan;
        }
    }
    widths.resize(occupied.len(), None);
    TableLayout {
        cells,
        rows: row_count as u16,
        columns: occupied.len() as u16,
        widths,
    }
}

fn clipboard_context(tag: &str, attrs: &str) -> Option<(&'static str, serde_json::Value)> {
    let source = format!("{tag}{attrs}");
    let attr = |name| composer::attribute(&source, name);
    let default = serde_json::Value::Null;
    Some(match tag {
        "ul" if attr("data-type") == Some("taskList") => ("taskList", default),
        "ul" => ("bulletList", default),
        "ol" => {
            let start = attr("start")
                .and_then(|n| n.parse::<i64>().ok())
                .unwrap_or(1);
            let kind = attr("type");
            (
                "orderedList",
                if start == 1 && kind.is_none() {
                    default
                } else {
                    serde_json::json!({"start":start,"type":kind})
                },
            )
        }
        "li" if attr("data-type") == Some("taskItem") => (
            "taskItem",
            if attr("data-checked").is_some_and(|checked| checked.is_empty() || checked == "true") {
                serde_json::json!({"checked":true})
            } else {
                default
            },
        ),
        "li" => ("listItem", default),
        "blockquote" => ("blockquote", default),
        "table" => ("table", default),
        "tr" => ("tableRow", default),
        "td" | "th" => {
            let colspan = attr("colspan")
                .and_then(|n| n.parse::<u32>().ok())
                .unwrap_or(1);
            let rowspan = attr("rowspan")
                .and_then(|n| n.parse::<u32>().ok())
                .unwrap_or(1);
            let widths = attr("colwidth").map(|value| {
                value
                    .split(',')
                    .filter_map(|n| n.parse::<u32>().ok())
                    .collect::<Vec<_>>()
            });
            (
                if tag == "th" {
                    "tableHeader"
                } else {
                    "tableCell"
                },
                if colspan == 1 && rowspan == 1 && widths.is_none() {
                    default
                } else {
                    serde_json::json!({"colspan":colspan,"rowspan":rowspan,"colwidth":widths})
                },
            )
        }
        _ => return None,
    })
}

fn clipboard_html(node: &Node) -> String {
    match node {
        Node::Container {
            tag,
            attrs,
            children,
        } => {
            let inner = children.iter().map(clipboard_html).collect::<String>();
            if tag == "table" {
                format!("<table{attrs}><tbody>{inner}</tbody></table>")
            } else if tag == "li"
                && composer::attribute(&format!("li{attrs}"), "data-type") == Some("taskItem")
            {
                let checked =
                    if composer::attribute(&format!("li{attrs}"), "data-checked") == Some("true") {
                        " checked=\"checked\""
                    } else {
                        ""
                    };
                format!(
                    "<li{attrs}><label contenteditable=\"false\"><input type=\"checkbox\"{checked}><span></span></label><div>{inner}</div></li>"
                )
            } else {
                format!("<{tag}{attrs}>{inner}</{tag}>")
            }
        }
        Node::Text {
            tag, attrs, inner, ..
        } => {
            let tag = if tag == "div" { "p" } else { tag };
            format!("<{tag}{attrs}>{inner}</{tag}>")
        }
        Node::Atom(source) => source.clone(),
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) enum Node {
    Text {
        id: Uuid,
        tag: String,
        attrs: String,
        inner: String,
    },
    Container {
        tag: String,
        attrs: String,
        children: Vec<Node>,
    },
    Atom(String),
}

impl Node {
    fn paragraph(inner: String) -> Self {
        Self::Text {
            id: Uuid::new_v4(),
            tag: "p".into(),
            attrs: String::new(),
            inner,
        }
    }

    pub fn source(&self, active: Option<(Uuid, &str)>) -> String {
        match self {
            Self::Text {
                id,
                tag,
                attrs,
                inner,
            } => {
                let text = active
                    .filter(|(key, _)| key == id)
                    .map_or(inner.as_str(), |(_, source)| source);
                format!("<{tag}{attrs}>{text}</{tag}>")
            }
            Self::Container {
                tag,
                attrs,
                children,
            } => format!(
                "<{tag}{attrs}>{}</{tag}>",
                children
                    .iter()
                    .map(|node| node.source(active))
                    .collect::<String>()
            ),
            Self::Atom(source) => source.clone(),
        }
    }

    fn first(&self) -> Option<Uuid> {
        match self {
            Self::Text { id, .. } => Some(*id),
            Self::Container { children, .. } => children.iter().find_map(Self::first),
            Self::Atom(_) => None,
        }
    }

    fn find(&self, key: Uuid) -> Option<&Self> {
        match self {
            Self::Text { id, .. } if *id == key => Some(self),
            Self::Container { children, .. } => children.iter().find_map(|node| node.find(key)),
            _ => None,
        }
    }

    fn find_mut(&mut self, key: Uuid) -> Option<&mut Self> {
        match self {
            Self::Text { id, .. } if *id == key => Some(self),
            Self::Container { children, .. } => {
                children.iter_mut().find_map(|node| node.find_mut(key))
            }
            _ => None,
        }
    }
}

impl Document {
    pub fn native_display(source: &str) -> String {
        fn inline(inner: &str, header: bool, pre: bool) -> String {
            let (text, marks, mentions) = composer::from_html(inner);
            let mut value = String::new();
            let mut offsets = std::collections::BTreeMap::new();
            for (offset, ch) in text.char_indices() {
                offsets.insert(offset, value.len());
                let ch = if ch == '\u{a0}' { ' ' } else { ch };
                if pre || !matches!(ch, ' ' | '\t' | '\r' | '\n' | '\u{c}' | '\u{b}') {
                    value.push(ch);
                } else if !value.is_empty() && !value.ends_with(' ') {
                    value.push(' ');
                }
            }
            if !pre {
                while value.ends_with(' ') {
                    value.pop();
                }
            }
            offsets.insert(text.len(), value.len());
            let at = |offset| {
                offsets
                    .get(&offset)
                    .copied()
                    .unwrap_or(value.len())
                    .min(value.len())
            };
            let mut marks = marks
                .into_iter()
                .filter(|mark| {
                    matches!(
                        mark.kind,
                        composer::MarkKind::Bold
                            | composer::MarkKind::Italic
                            | composer::MarkKind::Underline
                            | composer::MarkKind::Strike
                            | composer::MarkKind::Code
                            | composer::MarkKind::Link(_)
                    )
                })
                .filter_map(|mark| {
                    let start = at(mark.start);
                    let end = at(mark.end);
                    (start < end).then(|| composer::Mark {
                        start,
                        end,
                        kind: mark.kind,
                    })
                })
                .collect::<Vec<_>>();
            if header && !value.is_empty() {
                marks.push(composer::Mark {
                    start: 0,
                    end: value.len(),
                    kind: composer::MarkKind::Bold,
                });
            }
            let mentions = mentions
                .into_iter()
                .filter_map(|mention| {
                    let start = at(mention.start);
                    let end = at(mention.end);
                    (start < end).then(|| composer::Mention {
                        start,
                        end,
                        label: value[start..end].to_owned(),
                        ..mention
                    })
                })
                .collect::<Vec<_>>();
            let html = composer::html(&value, &marks, &mentions);
            html[3..html.len() - 4].to_owned()
        }
        fn render(node: &Node, prefix: Option<&str>, header: bool) -> String {
            match node {
                Node::Text { tag, inner, .. } => {
                    let kind = if matches!(tag.as_str(), "h1" | "h2" | "h3" | "pre") {
                        tag.as_str()
                    } else {
                        "p"
                    };
                    let content = inline(inner, header, tag == "pre");
                    format!(
                        "<{kind}>{}{content}</{kind}>",
                        prefix.map(composer::escape).unwrap_or_default()
                    )
                }
                Node::Container {
                    tag,
                    attrs,
                    children,
                } if matches!(tag.as_str(), "ul" | "ol") => {
                    let start = composer::attribute(&format!("ol{attrs}"), "start")
                        .and_then(|n| n.parse::<i64>().ok())
                        .unwrap_or(1);
                    let task =
                        composer::attribute(&format!("ul{attrs}"), "data-type") == Some("taskList");
                    if task {
                        format!(
                            "<ul data-type=\"taskList\">{}</ul>",
                            children
                                .iter()
                                .map(|child| render(child, None, header))
                                .collect::<String>()
                        )
                    } else {
                        children
                            .iter()
                            .enumerate()
                            .map(|(index, child)| {
                                render(
                                    child,
                                    Some(&if tag == "ol" {
                                        format!("{}.  ", start + index as i64)
                                    } else {
                                        "•  ".into()
                                    }),
                                    header,
                                )
                            })
                            .collect()
                    }
                }
                Node::Container {
                    tag,
                    attrs,
                    children,
                } if tag == "li" => {
                    let content = children
                        .iter()
                        .enumerate()
                        .map(|(index, child)| {
                            render(child, if index == 0 { prefix } else { None }, header)
                        })
                        .collect::<String>();
                    if composer::attribute(&format!("li{attrs}"), "data-type") == Some("taskItem") {
                        format!(
                            "<li data-type=\"taskItem\" data-checked=\"{}\">{content}</li>",
                            composer::attribute(&format!("li{attrs}"), "data-checked")
                                == Some("true")
                        )
                    } else {
                        content
                    }
                }
                Node::Container { tag, children, .. } if tag == "tr" => {
                    let cells = children
                        .iter()
                        .map(|cell| {
                            let bold = matches!(cell,Node::Container{tag,..}if tag=="th");
                            let source = cell.source(None);
                            inline(&source, bold, false)
                        })
                        .collect::<Vec<_>>();
                    format!("<p>{}</p>", cells.join(" · "))
                }
                Node::Container { tag, children, .. } => {
                    let inner = children
                        .iter()
                        .map(|child| render(child, prefix, header))
                        .collect::<String>();
                    if tag == "blockquote" {
                        format!("<blockquote>{inner}</blockquote>")
                    } else {
                        inner
                    }
                }
                Node::Atom(source) if source.trim_start().starts_with("<hr") => "<hr>".into(),
                Node::Atom(_) => String::new(),
            }
        }
        Self::new(source)
            .nodes
            .iter()
            .map(|node| render(node, None, false))
            .collect()
    }
    pub fn clipboard_slice(
        &self,
        start: (Uuid, usize),
        end: (Uuid, usize),
    ) -> Option<ClipboardSlice> {
        let blocks = self.blocks();
        let first = blocks.iter().position(|(id, _)| *id == start.0)?;
        let last = blocks.iter().position(|(id, _)| *id == end.0)?;
        if (first, start.1) >= (last, end.1) {
            return None;
        }
        let mut text = Vec::new();
        let mut started = false;
        let mut finished = false;
        fn clip(
            node: &Node,
            blocks: &[(Uuid, usize)],
            first: usize,
            last: usize,
            start: (Uuid, usize),
            end: (Uuid, usize),
            started: &mut bool,
            finished: &mut bool,
            text: &mut Vec<String>,
        ) -> Option<Node> {
            match node {
                Node::Text {
                    id,
                    tag,
                    attrs,
                    inner,
                } => {
                    let index = blocks.iter().position(|(key, _)| key == id)?;
                    if index < first || index > last {
                        return None;
                    }
                    let (value, marks, mentions) = composer::from_html(inner);
                    let range = (if index == first { start.1 } else { 0 })..if index == last {
                        end.1
                    } else {
                        value.len()
                    };
                    let selected = value.get(range.clone())?;
                    text.push(selected.to_owned());
                    *started = true;
                    *finished = index == last;
                    Some(Node::Text {
                        id: *id,
                        tag: tag.clone(),
                        attrs: attrs.clone(),
                        inner: composer::fragment(&value, &marks, &mentions, range),
                    })
                }
                Node::Container {
                    tag,
                    attrs,
                    children,
                } => {
                    let children = children
                        .iter()
                        .filter_map(|child| {
                            clip(
                                child, blocks, first, last, start, end, started, finished, text,
                            )
                        })
                        .collect::<Vec<_>>();
                    (!children.is_empty()).then(|| Node::Container {
                        tag: tag.clone(),
                        attrs: attrs.clone(),
                        children,
                    })
                }
                Node::Atom(source) => (*started && !*finished).then(|| Node::Atom(source.clone())),
            }
        }
        let mut nodes = self
            .nodes
            .iter()
            .filter_map(|node| {
                clip(
                    node,
                    &blocks,
                    first,
                    last,
                    start,
                    end,
                    &mut started,
                    &mut finished,
                    &mut text,
                )
            })
            .collect::<Vec<_>>();
        fn depth(node: &Node, key: Uuid, level: usize) -> Option<usize> {
            match node {
                Node::Text { id, .. } if *id == key => Some(level + 1),
                Node::Container { tag, children, .. } => children.iter().find_map(|child| {
                    depth(
                        child,
                        key,
                        level + usize::from(!matches!(tag.as_str(), "tbody" | "thead" | "tfoot")),
                    )
                }),
                _ => None,
            }
        }
        fn flatten_dom(nodes: Vec<Node>) -> Vec<Node> {
            nodes
                .into_iter()
                .flat_map(|node| match node {
                    Node::Container {
                        tag,
                        attrs,
                        children,
                    } => {
                        let children = flatten_dom(children);
                        if matches!(tag.as_str(), "tbody" | "thead" | "tfoot") {
                            children
                        } else {
                            vec![Node::Container {
                                tag,
                                attrs,
                                children,
                            }]
                        }
                    }
                    other => vec![other],
                })
                .collect()
        }
        nodes = flatten_dom(nodes);
        let mut open_start = self.nodes.iter().find_map(|node| depth(node, start.0, 0))?;
        let mut open_end = self.nodes.iter().find_map(|node| depth(node, end.0, 0))?;
        let mut context = Vec::<serde_json::Value>::new();
        while open_start > 1 && open_end > 1 && nodes.len() == 1 {
            let Node::Container {
                tag,
                attrs,
                children,
            } = &nodes[0]
            else {
                break;
            };
            if children.len() != 1 {
                break;
            }
            let Some((name, attributes)) = clipboard_context(tag, attrs) else {
                break;
            };
            context.push(name.into());
            context.push(attributes);
            nodes = children.clone();
            open_start -= 1;
            open_end -= 1;
        }
        let mut html = nodes.iter().map(clipboard_html).collect::<String>();
        let first_tag = html
            .strip_prefix('<')?
            .split(|ch: char| ch.is_whitespace() || ch == '>')
            .next()?;
        let wrappers: &[&str] = match first_tag {
            "td" | "th" => &["table", "tbody", "tr"],
            "tr" => &["table", "tbody"],
            "tbody" | "thead" | "tfoot" | "colgroup" => &["table"],
            "col" => &["table", "colgroup"],
            _ => &[],
        };
        for tag in wrappers.iter().rev() {
            html = format!("<{tag}>{html}</{tag}>");
        }
        let slice = format!(
            "{open_start} {open_end}{} {}",
            if wrappers.is_empty() {
                String::new()
            } else {
                format!(" -{}", wrappers.len())
            },
            serde_json::to_string(&context).ok()?
        );
        let mut quote = None;
        let end = html.char_indices().find_map(|(index, ch)| {
            if matches!(ch, '\'' | '"') {
                if quote == Some(ch) {
                    quote = None;
                } else if quote.is_none() {
                    quote = Some(ch);
                }
            }
            (ch == '>' && quote.is_none()).then_some(index)
        })?;
        html.insert_str(
            end,
            &format!(" data-pm-slice=\"{}\"", composer::escape(&slice)),
        );
        Some(ClipboardSlice {
            text: text.join("\n\n"),
            html,
        })
    }
    pub fn finish_transaction(&mut self) {
        if !matches!(self.nodes.last(), Some(Node::Text { tag, .. }) if tag == "p") {
            self.nodes.push(Node::paragraph(String::new()));
        }
    }
    /// Insert a clipboard slice into the active block. Inline ends join the
    /// surrounding paragraph; lists/tables remain native document containers.
    pub fn paste(&mut self, range: std::ops::Range<usize>, source: &str) -> Option<usize> {
        let (text, marks, mentions) = self.active_content();
        if range.start > range.end
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
        {
            return None;
        }
        let left = composer::fragment(&text, &marks, &mentions, 0..range.start);
        let right = composer::fragment(&text, &marks, &mentions, range.end..text.len());
        let mut inserted = parse(source);
        if inserted.is_empty() {
            return Some(range.start);
        }
        let mut caret_block = inserted.iter().rev().find_map(last_block);
        let mut caret = caret_block
            .and_then(|id| inserted.iter().find_map(|node| node.find(id)))
            .and_then(|node| match node {
                Node::Text { inner, .. } => Some(composer::from_html(inner).0.len()),
                _ => None,
            })
            .unwrap_or(0);
        let merge_left = matches!(inserted.first(), Some(Node::Text{tag,..}) if tag=="p");
        let merge_right = matches!(inserted.last(), Some(Node::Text{tag,..}) if tag=="p");
        if merge_left {
            if let Some(Node::Text { id, inner, .. }) = inserted.first_mut() {
                if Some(*id) == caret_block {
                    caret += range.start;
                }
                *inner = format!("{left}{inner}");
            }
        } else if !left.is_empty() {
            inserted.insert(0, Node::paragraph(left));
        }
        if merge_right {
            if let Some(Node::Text { inner, .. }) = inserted.last_mut() {
                inner.push_str(&right);
            }
        } else if !right.is_empty() || caret_block.is_none() {
            let paragraph = Node::paragraph(right);
            if caret_block.is_none() {
                caret_block = paragraph.first();
                caret = 0;
            }
            inserted.push(paragraph);
        }
        fn replace(
            nodes: &mut Vec<Node>,
            active: Uuid,
            replacement: &mut Option<Vec<Node>>,
        ) -> bool {
            for index in 0..nodes.len() {
                match &mut nodes[index] {
                    Node::Text { id, .. } if *id == active => {
                        nodes.splice(index..index + 1, replacement.take().unwrap());
                        return true;
                    }
                    Node::Container { children, .. } => {
                        if replace(children, active, replacement) {
                            return true;
                        }
                    }
                    _ => {}
                }
            }
            false
        }
        if replace(&mut self.nodes, self.active, &mut Some(inserted)) {
            self.active = caret_block?;
            self.finish_transaction();
            Some(caret)
        } else {
            None
        }
    }

    pub fn insert_media(&mut self, left: String, right: String, source: String) {
        fn insert(
            nodes: &mut Vec<Node>,
            active: Uuid,
            left: &str,
            right: &str,
            source: &str,
        ) -> Option<Uuid> {
            for index in 0..nodes.len() {
                match &mut nodes[index] {
                    Node::Text { id, inner, .. } if *id == active => {
                        *inner = left.to_owned();
                        let paragraph = Node::paragraph(right.to_owned());
                        let next = paragraph.first().unwrap();
                        nodes.splice(
                            index + 1..index + 1,
                            [Node::Atom(source.to_owned()), paragraph],
                        );
                        return Some(next);
                    }
                    Node::Container { children, .. } => {
                        if let Some(next) = insert(children, active, left, right, source) {
                            return Some(next);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        if let Some(next) = insert(&mut self.nodes, self.active, &left, &right, &source) {
            self.active = next;
        }
    }

    pub fn media_ids(&self) -> Vec<Uuid> {
        fn walk(nodes: &[Node], ids: &mut Vec<Uuid>) {
            for node in nodes {
                match node {
                    Node::Atom(source) => {
                        if let Some(id) = composer::attribute(source, "data-reference-attachment")
                            .and_then(|id| id.parse().ok())
                        {
                            ids.push(id);
                        }
                    }
                    Node::Container { children, .. } => walk(children, ids),
                    _ => {}
                }
            }
        }
        let mut ids = Vec::new();
        walk(&self.nodes, &mut ids);
        ids
    }

    pub fn media_width(&mut self, id: Uuid, width: u16) -> bool {
        fn walk(nodes: &mut [Node], id: Uuid, width: u16) -> bool {
            for node in nodes {
                match node {
                    Node::Atom(source)
                        if composer::attribute(source, "data-reference-attachment")
                            .is_some_and(|value| value == id.to_string()) =>
                    {
                        let Some(start) = source.find("<img") else {
                            return false;
                        };
                        let Some(end) = tag_end(&source[start..]).map(|end| start + end) else {
                            return false;
                        };
                        let attrs = set_attribute(
                            &source[start + 4..end],
                            "width",
                            &width.clamp(160, 1200).to_string(),
                        );
                        source.replace_range(start + 4..end, &attrs);
                        return true;
                    }
                    Node::Container { children, .. } => {
                        if walk(children, id, width) {
                            return true;
                        }
                    }
                    _ => {}
                }
            }
            false
        }
        walk(&mut self.nodes, id, width)
    }

    pub fn remove_media(&mut self, id: Uuid) -> bool {
        fn walk(nodes: &mut Vec<Node>, id: Uuid) -> bool {
            if let Some(index)=nodes.iter().position(|node|matches!(node,Node::Atom(source) if composer::attribute(source,"data-reference-attachment").is_some_and(|value|value==id.to_string()))) {
                nodes.remove(index);return true;
            }
            for node in nodes {
                if let Node::Container { children, .. } = node {
                    if walk(children, id) {
                        return true;
                    }
                }
            }
            false
        }
        walk(&mut self.nodes, id)
    }

    pub fn blocks(&self) -> Vec<(Uuid, usize)> {
        fn walk(nodes: &[Node], blocks: &mut Vec<(Uuid, usize)>) {
            for node in nodes {
                match node {
                    Node::Text { id, inner, .. } => {
                        blocks.push((*id, composer::from_html(inner).0.len()))
                    }
                    Node::Container { children, .. } => walk(children, blocks),
                    Node::Atom(_) => {}
                }
            }
        }
        let mut blocks = Vec::new();
        walk(&self.nodes, &mut blocks);
        blocks
    }

    pub fn content(
        &self,
        id: Uuid,
    ) -> Option<(String, Vec<composer::Mark>, Vec<composer::Mention>)> {
        let Node::Text { inner, .. } = self.nodes.iter().find_map(|node| node.find(id))? else {
            return None;
        };
        Some(composer::from_html(inner))
    }

    pub fn marks_across(
        &self,
        start: (Uuid, usize),
        end: (Uuid, usize),
    ) -> Vec<composer::MarkKind> {
        let Some((left, marks, _)) = self.content(start.0) else {
            return Vec::new();
        };
        if start.1 >= left.len() {
            return Vec::new();
        }
        let Some((_, right, _)) = self.content(end.0) else {
            return Vec::new();
        };
        marks
            .into_iter()
            .filter(|mark| {
                mark.start <= start.1 && mark.end > start.1 && mark.kind.accepts_new_text()
            })
            .filter(|mark| {
                !matches!(mark.kind, composer::MarkKind::Link(_))
                    || right.iter().any(|other| {
                        other.start <= end.1 && other.end > end.1 && other.kind == mark.kind
                    })
            })
            .map(|mark| mark.kind)
            .collect()
    }

    pub fn replace_blocks(
        &mut self,
        start: (Uuid, usize),
        end: (Uuid, usize),
        text: &str,
        insertion_marks: &[composer::MarkKind],
    ) -> bool {
        let blocks = self.blocks();
        let Some(first) = blocks.iter().position(|(id, _)| *id == start.0) else {
            return false;
        };
        let Some(last) = blocks.iter().position(|(id, _)| *id == end.0) else {
            return false;
        };
        if first > last || first == last && start.1 > end.1 {
            return false;
        }
        let Some((left, marks, mentions)) = self.content(start.0) else {
            return false;
        };
        let Some((right, right_marks, right_mentions)) = self.content(end.0) else {
            return false;
        };
        if !left.is_char_boundary(start.1) || !right.is_char_boundary(end.1) {
            return false;
        }
        let suffix = start.1 + text.len();
        let mut result_marks: Vec<_> = marks
            .into_iter()
            .filter_map(|mut mark| {
                mark.end = mark.end.min(start.1);
                (mark.start < mark.end).then_some(mark)
            })
            .collect();
        if !text.is_empty() {
            result_marks.extend(
                insertion_marks
                    .iter()
                    .filter(|kind| kind.accepts_new_text())
                    .cloned()
                    .map(|kind| composer::Mark {
                        start: start.1,
                        end: suffix,
                        kind,
                    }),
            );
        }
        result_marks.extend(right_marks.into_iter().filter_map(|mark| {
            let from = mark.start.max(end.1);
            let to = mark.end;
            (from < to).then(|| composer::Mark {
                start: suffix + from - end.1,
                end: suffix + to - end.1,
                kind: mark.kind,
            })
        }));
        let mut result_mentions: Vec<_> = mentions
            .into_iter()
            .filter(|mention| mention.end <= start.1)
            .collect();
        result_mentions.extend(
            right_mentions
                .into_iter()
                .filter(|mention| mention.start >= end.1)
                .map(|mention| composer::Mention {
                    start: suffix + mention.start - end.1,
                    end: suffix + mention.end - end.1,
                    ..mention
                }),
        );
        let combined = format!("{}{}{}", &left[..start.1], text, &right[end.1..]);
        let source = composer::html(&combined, &result_marks, &result_mentions);
        let source = source[3..source.len() - 4].to_owned();
        fn replace(
            nodes: &mut Vec<Node>,
            start: Uuid,
            end: Uuid,
            source: &str,
            deleting: &mut bool,
            finished: &mut bool,
        ) {
            nodes.retain_mut(|node| match node {
                Node::Text { id, inner, .. } if *id == start => {
                    *inner = source.to_owned();
                    *deleting = start != end;
                    *finished = start == end;
                    true
                }
                Node::Text { id, .. } if *id == end && *deleting => {
                    *deleting = false;
                    *finished = true;
                    false
                }
                Node::Container { tag, children, .. } => {
                    if tag == "table"
                        && *deleting
                        && !children.iter().any(|node| node.find(end).is_some())
                    {
                        return false;
                    }
                    replace(children, start, end, source, deleting, finished);
                    if children.is_empty() && matches!(tag.as_str(), "td" | "th") {
                        children.push(Node::paragraph(String::new()));
                    }
                    !children.is_empty()
                }
                _ => !*deleting,
            });
        }
        let mut deleting = false;
        let mut finished = false;
        replace(
            &mut self.nodes,
            start.0,
            end.0,
            &source,
            &mut deleting,
            &mut finished,
        );
        self.active = start.0;
        finished
    }
    pub fn new(source: &str) -> Self {
        let mut nodes = parse(source);
        let active = nodes.iter().find_map(Node::first).unwrap_or_else(|| {
            let node = Node::paragraph(String::new());
            let id = node.first().unwrap();
            nodes.push(node);
            id
        });
        Self { nodes, active }
    }

    pub fn source(
        &self,
        text: &str,
        marks: &[composer::Mark],
        mentions: &[composer::Mention],
    ) -> String {
        let unchanged = self.active_content();
        if unchanged.0 == text && unchanged.1 == marks && unchanged.2 == mentions {
            return self.nodes.iter().map(|node| node.source(None)).collect();
        }
        let inline = composer::html(text, marks, mentions);
        let inline = &inline[3..inline.len() - 4];
        self.nodes
            .iter()
            .map(|node| node.source(Some((self.active, inline))))
            .collect()
    }

    pub fn active_node(&self) -> &Node {
        self.nodes
            .iter()
            .find_map(|node| node.find(self.active))
            .expect("document has an editable paragraph")
    }

    pub fn active_content(&self) -> (String, Vec<composer::Mark>, Vec<composer::Mention>) {
        let Node::Text { inner, .. } = self.active_node() else {
            unreachable!()
        };
        composer::from_html(inner)
    }

    pub fn commit(&mut self, text: &str, marks: &[composer::Mark], mentions: &[composer::Mention]) {
        let unchanged = self.active_content();
        if unchanged.0 == text && unchanged.1 == marks && unchanged.2 == mentions {
            return;
        }
        let inline = composer::html(text, marks, mentions);
        if let Some(Node::Text { inner, .. }) = self
            .nodes
            .iter_mut()
            .find_map(|node| node.find_mut(self.active))
        {
            *inner = inline[3..inline.len() - 4].to_owned();
        }
    }

    pub fn select(&mut self, id: Uuid) -> bool {
        if self.nodes.iter().any(|node| node.find(id).is_some()) {
            self.active = id;
            true
        } else {
            false
        }
    }

    pub fn tag(&mut self, next: &str) {
        if let Some(Node::Text { tag, inner, .. }) = self
            .nodes
            .iter_mut()
            .find_map(|node| node.find_mut(self.active))
        {
            if tag == next {
                if tag == "pre" {
                    if let Some(code) = inner
                        .strip_prefix("<code>")
                        .and_then(|code| code.strip_suffix("</code>"))
                    {
                        *inner = code.to_owned();
                    }
                }
                *tag = "p".into();
            } else {
                if next == "pre" {
                    *inner = format!(
                        "<code>{}</code>",
                        composer::escape(&composer::from_html(inner).0)
                    );
                }
                *tag = next.into();
            }
        }
    }

    pub fn style(&mut self, property: &str, value: &str) {
        if let Some(Node::Text { attrs, .. }) = self
            .nodes
            .iter_mut()
            .find_map(|node| node.find_mut(self.active))
        {
            let tag = format!("p{attrs}");
            let current = composer::attribute(&tag, "style").unwrap_or("");
            let mut styles: Vec<_> = current
                .split(';')
                .filter(|style| {
                    !style.trim().is_empty()
                        && !style.trim_start().starts_with(&format!("{property}:"))
                })
                .map(str::to_owned)
                .collect();
            styles.push(format!("{property}:{value}"));
            *attrs = set_attribute(attrs, "style", &styles.join(";"));
        }
    }

    pub fn direction(&mut self) {
        if let Some(Node::Text { attrs, .. }) = self
            .nodes
            .iter_mut()
            .find_map(|node| node.find_mut(self.active))
        {
            let next = if composer::attribute(&format!("p{attrs}"), "dir") == Some("rtl") {
                "ltr"
            } else {
                "rtl"
            };
            *attrs = set_attribute(attrs, "dir", next);
        }
    }

    pub fn list(&mut self, tag: &str, task: bool) {
        fn nearest(nodes: &[Node], active: Uuid) -> Option<Vec<usize>> {
            for (index, node) in nodes.iter().enumerate() {
                if let Node::Container { tag, children, .. } = node {
                    if let Some(mut path) = nearest(children, active) {
                        path.insert(0, index);
                        return Some(path);
                    }
                    if matches!(tag.as_str(), "ul" | "ol") && node.find(active).is_some() {
                        return Some(vec![index]);
                    }
                }
            }
            None
        }
        fn alter(nodes: &mut Vec<Node>, path: &[usize], active: Uuid, tag: &str, task: bool) {
            if path.len() > 1 {
                if let Node::Container { children, .. } = &mut nodes[path[0]] {
                    alter(children, &path[1..], active, tag, task);
                }
                return;
            }
            let index = path[0];
            let Node::Container {
                tag: current,
                attrs,
                mut children,
            } = nodes.remove(index)
            else {
                unreachable!()
            };
            let current_task =
                composer::attribute(&format!("ul{attrs}"), "data-type") == Some("taskList");
            if current != tag || current_task != task {
                for child in &mut children {
                    if let Node::Container { tag, attrs, .. } = child {
                        if tag == "li" {
                            *attrs = if task {
                                set_attribute(attrs, "data-type", "taskItem")
                            } else {
                                remove_attribute(
                                    &remove_attribute(attrs, "data-type"),
                                    "data-checked",
                                )
                            };
                            if task
                                && composer::attribute(&format!("li{attrs}"), "data-checked")
                                    .is_none()
                            {
                                *attrs = set_attribute(attrs, "data-checked", "false");
                            }
                        }
                    }
                }
                let attrs = if task {
                    set_attribute(&attrs, "data-type", "taskList")
                } else {
                    remove_attribute(&attrs, "data-type")
                };
                nodes.insert(
                    index,
                    Node::Container {
                        tag: tag.into(),
                        attrs,
                        children,
                    },
                );
                return;
            }
            let selected = children
                .iter()
                .position(|node| node.find(active).is_some())
                .unwrap();
            let trailing = children.split_off(selected + 1);
            let lifted = children.pop().unwrap();
            let mut replacement = Vec::new();
            if !children.is_empty() {
                replacement.push(Node::Container {
                    tag: current.clone(),
                    attrs: attrs.clone(),
                    children,
                });
            }
            match lifted {
                Node::Container { tag, children, .. } if tag == "li" => {
                    replacement.extend(children)
                }
                node => replacement.push(node),
            }
            if !trailing.is_empty() {
                replacement.push(Node::Container {
                    tag: current,
                    attrs,
                    children: trailing,
                });
            }
            nodes.splice(index..index, replacement);
        }
        fn wrap(nodes: &mut Vec<Node>, active: Uuid, tag: &str, task: bool) -> bool {
            for i in 0..nodes.len() {
                if matches!(&nodes[i],Node::Text{id,..} if *id==active) {
                    let node = nodes.remove(i);
                    nodes.insert(
                        i,
                        Node::Container {
                            tag: tag.into(),
                            attrs: if task {
                                " data-type=\"taskList\"".into()
                            } else {
                                String::new()
                            },
                            children: vec![Node::Container {
                                tag: "li".into(),
                                attrs: if task {
                                    " data-type=\"taskItem\" data-checked=\"false\"".into()
                                } else {
                                    String::new()
                                },
                                children: vec![node],
                            }],
                        },
                    );
                    return true;
                }
                if let Node::Container { children, .. } = &mut nodes[i] {
                    if wrap(children, active, tag, task) {
                        return true;
                    }
                }
            }
            false
        }
        if let Some(path) = nearest(&self.nodes, self.active) {
            alter(&mut self.nodes, &path, self.active, tag, task);
        } else {
            wrap(&mut self.nodes, self.active, tag, task);
        }
    }

    pub fn insert(&mut self, table: bool) {
        let paragraph = Node::paragraph(String::new());
        let mut next = paragraph.first().unwrap();
        let mut inserted = if table {
            vec![
                Node::Container {
                    tag: "table".into(),
                    attrs: String::new(),
                    children: vec![Node::Container {
                        tag: "tbody".into(),
                        attrs: String::new(),
                        children: (0..3)
                            .map(|row| Node::Container {
                                tag: "tr".into(),
                                attrs: String::new(),
                                children: (0..3)
                                    .map(|_| Node::Container {
                                        tag: if row == 0 { "th" } else { "td" }.into(),
                                        attrs: String::new(),
                                        children: vec![Node::paragraph(String::new())],
                                    })
                                    .collect(),
                            })
                            .collect(),
                    }],
                },
                paragraph,
            ]
        } else {
            vec![Node::Atom("<hr>".into()), paragraph]
        };
        if table {
            next = inserted[0].first().unwrap();
        }
        fn after(nodes: &mut Vec<Node>, active: Uuid, inserted: &mut Vec<Node>) -> bool {
            for i in 0..nodes.len() {
                if nodes[i].find(active).is_some() {
                    nodes.splice(i + 1..i + 1, inserted.drain(..));
                    return true;
                }
            }
            false
        }
        after(&mut self.nodes, self.active, &mut inserted);
        self.active = next;
    }

    pub fn split(&mut self, left: String, right: String) {
        if left.is_empty() && right.is_empty() {
            fn context(nodes: &[Node], active: Uuid) -> Option<(String, bool)> {
                for node in nodes {
                    if let Node::Container {
                        tag,
                        attrs,
                        children,
                    } = node
                    {
                        if let Some(found) = context(children, active) {
                            return Some(found);
                        }
                        if matches!(tag.as_str(), "ul" | "ol") && node.find(active).is_some() {
                            return Some((
                                tag.clone(),
                                composer::attribute(&format!("ul{attrs}"), "data-type")
                                    == Some("taskList"),
                            ));
                        }
                    }
                }
                None
            }
            if let Some((tag, task)) = context(&self.nodes, self.active) {
                self.list(&tag, task);
                return;
            }
        }
        let mut next = None;
        fn split_nodes(
            nodes: &mut Vec<Node>,
            active: Uuid,
            left: &str,
            right: &str,
            next: &mut Option<Uuid>,
        ) -> bool {
            for i in 0..nodes.len() {
                if let Node::Text {
                    id,
                    tag,
                    attrs,
                    inner,
                } = &mut nodes[i]
                {
                    if *id == active {
                        *inner = left.into();
                        let key = Uuid::new_v4();
                        let node = Node::Text {
                            id: key,
                            tag: if tag.starts_with('h') {
                                "p".into()
                            } else {
                                tag.clone()
                            },
                            attrs: attrs.clone(),
                            inner: right.into(),
                        };
                        nodes.insert(i + 1, node);
                        *next = Some(key);
                        return true;
                    }
                }
                if let Node::Container { tag, children, .. } = &mut nodes[i] {
                    if matches!(tag.as_str(), "ul" | "ol") {
                        if let Some(position) = children
                            .iter()
                            .position(|child| child.find(active).is_some())
                        {
                            if let Node::Container {
                                tag: li,
                                attrs,
                                children: content,
                            } = &mut children[position]
                            {
                                if li == "li" && content.len() == 1 {
                                    if let Node::Text { inner, .. } = &mut content[0] {
                                        *inner = left.into();
                                    }
                                    let paragraph = Node::paragraph(right.into());
                                    *next = paragraph.first();
                                    let item = Node::Container {
                                        tag: "li".into(),
                                        attrs: attrs.clone(),
                                        children: vec![paragraph],
                                    };
                                    children.insert(position + 1, item);
                                    return true;
                                }
                            }
                        }
                    }
                    if split_nodes(children, active, left, right, next) {
                        return true;
                    }
                }
            }
            false
        }
        split_nodes(&mut self.nodes, self.active, &left, &right, &mut next);
        if let Some(next) = next {
            self.active = next;
        }
    }

    #[cfg(test)]
    pub fn next(&self, reverse: bool) -> Option<Uuid> {
        fn ids(nodes: &[Node], result: &mut Vec<Uuid>) {
            for node in nodes {
                match node {
                    Node::Text { id, .. } => result.push(*id),
                    Node::Container { children, .. } => ids(children, result),
                    _ => {}
                }
            }
        }
        let mut all = Vec::new();
        ids(&self.nodes, &mut all);
        let index = all.iter().position(|id| *id == self.active)?;
        if reverse {
            index
                .checked_sub(1)
                .and_then(|index| all.get(index))
                .copied()
        } else {
            all.get(index + 1).copied()
        }
    }

    pub fn structure_active(&self, command: &str) -> bool {
        fn nearest_list(nodes: &[Node], active: Uuid) -> Option<&'static str> {
            for node in nodes {
                if let Node::Container {
                    tag,
                    attrs,
                    children,
                } = node
                {
                    if let Some(kind) = nearest_list(children, active) {
                        return Some(kind);
                    }
                    if matches!(tag.as_str(), "ol" | "ul") && node.find(active).is_some() {
                        return Some(if tag == "ol" {
                            "ordered"
                        } else if composer::attribute(&format!("ul{attrs}"), "data-type")
                            == Some("taskList")
                        {
                            "checklist"
                        } else {
                            "bullet"
                        });
                    }
                }
            }
            None
        }
        let Node::Text { tag, attrs, .. } = self.active_node() else {
            return false;
        };
        match command {
            "heading" => matches!(tag.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6"),
            "code" => tag == "pre",
            "ordered" | "bullet" | "checklist" => {
                nearest_list(&self.nodes, self.active) == Some(command)
            }
            "table" => self.in_container(&["table"]),
            "direction" => composer::attribute(&format!("p{attrs}"), "dir") == Some("rtl"),
            _ => false,
        }
    }

    pub fn in_container(&self, tags: &[&str]) -> bool {
        fn contains(nodes: &[Node], active: Uuid, tags: &[&str]) -> bool {
            nodes.iter().any(|node| match node {
                Node::Container { tag, children, .. } => {
                    (tags.contains(&tag.as_str()) && node.find(active).is_some())
                        || contains(children, active, tags)
                }
                _ => false,
            })
        }
        contains(&self.nodes, self.active, tags)
    }

    pub fn table_neighbor(&self, reverse: bool) -> Option<Uuid> {
        fn cells<'a>(nodes: &'a [Node], result: &mut Vec<&'a Node>) {
            for node in nodes {
                if let Node::Container { tag, children, .. } = node {
                    if matches!(tag.as_str(), "td" | "th") {
                        result.push(node);
                    } else {
                        cells(children, result);
                    }
                }
            }
        }
        fn target(nodes: &[Node], active: Uuid, reverse: bool) -> Option<Uuid> {
            for node in nodes {
                if let Node::Container { tag, children, .. } = node {
                    if tag == "table" && node.find(active).is_some() {
                        let mut all = Vec::new();
                        cells(children, &mut all);
                        let index = all.iter().position(|cell| cell.find(active).is_some())?;
                        let index = if reverse {
                            index.checked_sub(1)?
                        } else {
                            index + 1
                        };
                        return all.get(index).and_then(|node| node.first());
                    }
                    if let Some(found) = target(children, active, reverse) {
                        return Some(found);
                    }
                }
            }
            None
        }
        target(&self.nodes, self.active, reverse)
    }

    /// Sink the current list item under its previous sibling, or lift it one
    /// level. The item's block identities, task attributes and inline source
    /// travel with the item, including any following nested siblings.
    pub fn indent_list(&mut self, reverse: bool) -> bool {
        fn nearest(nodes: &[Node], active: Uuid) -> Option<Vec<usize>> {
            for (index, node) in nodes.iter().enumerate() {
                if let Node::Container { tag, children, .. } = node {
                    if let Some(mut path) = nearest(children, active) {
                        path.insert(0, index);
                        return Some(path);
                    }
                    if matches!(tag.as_str(), "ul" | "ol") && node.find(active).is_some() {
                        return Some(vec![index]);
                    }
                }
            }
            None
        }
        fn at<'a>(nodes: &'a [Node], path: &[usize]) -> Option<&'a Node> {
            let node = nodes.get(path[0])?;
            if path.len() == 1 {
                return Some(node);
            }
            if let Node::Container { children, .. } = node {
                at(children, &path[1..])
            } else {
                None
            }
        }
        fn parent<'a>(nodes: &'a mut Vec<Node>, path: &[usize]) -> Option<&'a mut Vec<Node>> {
            if path.len() == 1 {
                return Some(nodes);
            }
            if let Node::Container { children, .. } = nodes.get_mut(path[0])? {
                parent(children, &path[1..])
            } else {
                None
            }
        }
        let Some(path) = nearest(&self.nodes, self.active) else {
            return false;
        };
        if !reverse {
            let Some(nodes) = parent(&mut self.nodes, &path) else {
                return false;
            };
            let Node::Container {
                tag,
                attrs,
                children,
            } = &mut nodes[*path.last().unwrap()]
            else {
                return false;
            };
            let Some(selected) = children
                .iter()
                .position(|node| node.find(self.active).is_some())
            else {
                return false;
            };
            if selected == 0
                || !matches!(children[selected-1],Node::Container{ref tag,..}if tag=="li")
            {
                return false;
            }
            let item = children.remove(selected);
            let Node::Container {
                children: previous, ..
            } = &mut children[selected - 1]
            else {
                unreachable!()
            };
            let task = composer::attribute(&format!("ul{attrs}"), "data-type") == Some("taskList");
            if let Some(Node::Container {
                tag: existing,
                attrs: existing_attrs,
                children,
            }) = previous.last_mut()
            {
                let existing_task =
                    composer::attribute(&format!("ul{existing_attrs}"), "data-type")
                        == Some("taskList");
                if existing == tag && existing_task == task {
                    children.push(item);
                    return true;
                }
            }
            previous.push(Node::Container {
                tag: tag.clone(),
                attrs: attrs.clone(),
                children: vec![item],
            });
            return true;
        }
        let outer=(1..path.len()).rev().find_map(|depth|{
            matches!(at(&self.nodes,&path[..depth]),Some(Node::Container{tag,..})if matches!(tag.as_str(),"ul"|"ol")).then_some(depth)
        });
        let Some(outer_depth) = outer else {
            let Some(Node::Container { tag, attrs, .. }) = at(&self.nodes, &path) else {
                return false;
            };
            let (tag, task) = (
                tag.clone(),
                composer::attribute(&format!("ul{attrs}"), "data-type") == Some("taskList"),
            );
            self.list(&tag, task);
            return true;
        };
        let parent_item = path[outer_depth];
        let Some(nodes) = parent(&mut self.nodes, &path) else {
            return false;
        };
        let index = *path.last().unwrap();
        let Node::Container {
            tag,
            attrs,
            mut children,
        } = nodes.remove(index)
        else {
            return false;
        };
        let selected = children
            .iter()
            .position(|node| node.find(self.active).is_some())
            .unwrap();
        let trailing = children.split_off(selected + 1);
        let mut item = children.pop().unwrap();
        if !children.is_empty() {
            nodes.insert(
                index,
                Node::Container {
                    tag: tag.clone(),
                    attrs: attrs.clone(),
                    children,
                },
            );
        }
        if !trailing.is_empty() {
            if let Node::Container { children, .. } = &mut item {
                children.push(Node::Container {
                    tag,
                    attrs,
                    children: trailing,
                });
            }
        }
        let Some(nodes) = parent(&mut self.nodes, &path[..outer_depth]) else {
            return false;
        };
        let Node::Container { children, .. } = &mut nodes[path[outer_depth - 1]] else {
            return false;
        };
        children.insert(parent_item + 1, item);
        true
    }

    /// Tab from the final cell adds a normal data row with the same columns.
    /// The returned block is selected by the owner after committing its input.
    pub fn append_table_row(&mut self) -> Option<Uuid> {
        fn last(node: &Node) -> Option<Uuid> {
            match node {
                Node::Text { id, .. } => Some(*id),
                Node::Container { children, .. } => children.iter().rev().find_map(last),
                _ => None,
            }
        }
        fn append_last(children: &mut Vec<Node>) -> Option<Uuid> {
            if let Some(Node::Container {
                tag,
                children: cells,
                ..
            }) = children.last()
            {
                if tag == "tr" {
                    let mut next = None;
                    let new_cells = cells
                        .iter()
                        .filter_map(|cell| {
                            let Node::Container { tag, attrs, .. } = cell else {
                                return None;
                            };
                            if !matches!(tag.as_str(), "td" | "th") {
                                return None;
                            }
                            let paragraph = Node::paragraph(String::new());
                            if next.is_none() {
                                next = paragraph.first();
                            }
                            Some(Node::Container {
                                tag: "td".into(),
                                attrs: attrs.clone(),
                                children: vec![paragraph],
                            })
                        })
                        .collect();
                    if next.is_some() {
                        children.push(Node::Container {
                            tag: "tr".into(),
                            attrs: String::new(),
                            children: new_cells,
                        });
                        return next;
                    }
                }
            }
            if let Some(Node::Container { children, .. }) = children.last_mut() {
                return append_last(children);
            }
            None
        }
        fn find(nodes: &mut [Node], active: Uuid) -> Option<Uuid> {
            for node in nodes {
                let is_last = last(node) == Some(active);
                if let Node::Container { tag, children, .. } = node {
                    if tag == "table" && is_last {
                        return append_last(children);
                    }
                    if let Some(next) = find(children, active) {
                        return Some(next);
                    }
                }
            }
            None
        }
        find(&mut self.nodes, self.active)
    }

    /// Backspace at the start of an input joins adjacent paragraphs/list items.
    /// The returned byte offset restores the caret at the old boundary.
    pub fn backspace(&mut self) -> Option<usize> {
        fn last(node: &Node) -> Option<Uuid> {
            match node {
                Node::Text { id, .. } => Some(*id),
                Node::Container { children, .. } => children.iter().rev().find_map(last),
                _ => None,
            }
        }
        fn merge(nodes: &mut Vec<Node>, active: Uuid) -> Option<(Uuid, usize)> {
            for i in 0..nodes.len() {
                if let Node::Text { id, .. } = &nodes[i] {
                    if *id == active && i > 0 && matches!(nodes[i - 1], Node::Text { .. }) {
                        let Node::Text { inner: current, .. } = nodes.remove(i) else {
                            unreachable!()
                        };
                        let Node::Text { id, inner, .. } = &mut nodes[i - 1] else {
                            unreachable!()
                        };
                        let caret = composer::from_html(inner).0.len();
                        inner.push_str(&current);
                        return Some((*id, caret));
                    }
                }
                if let Node::Container { tag, children, .. } = &mut nodes[i] {
                    if matches!(tag.as_str(), "ul" | "ol") {
                        if let Some(position)=children.iter().position(|node| matches!(node,Node::Container{tag,children,..} if tag=="li" && matches!(children.first(),Some(Node::Text{id,..}) if *id==active))) {
                            if position>0 {
                                let previous=last(&children[position-1])?;
                                let Node::Container{children:mut current,..}=children.remove(position) else{return None;};
                                let Node::Text{inner:current_inner,..}=current.remove(0) else{return None;};
                                let previous_item=&mut children[position-1];
                                let Node::Text{id,inner,..}=previous_item.find_mut(previous)? else{return None;};
                                let caret=composer::from_html(inner).0.len();inner.push_str(&current_inner);let key=*id;
                                if let Node::Container{children,..}=previous_item {children.extend(current);}
                                return Some((key,caret));
                            }
                        }
                    }
                    if let Some(joined) = merge(children, active) {
                        return Some(joined);
                    }
                }
            }
            None
        }
        if let Some((active, caret)) = merge(&mut self.nodes, self.active) {
            self.active = active;
            return Some(caret);
        }
        // The first list item lifts out without changing its inline content.
        fn first_list(nodes: &[Node], active: Uuid) -> Option<(String, bool)> {
            for node in nodes {
                if let Node::Container {
                    tag,
                    attrs,
                    children,
                } = node
                {
                    if let Some(found) = first_list(children, active) {
                        return Some(found);
                    }
                    if matches!(tag.as_str(), "ul" | "ol")
                        && children.first().and_then(Node::first) == Some(active)
                    {
                        return Some((
                            tag.clone(),
                            composer::attribute(&format!("ul{attrs}"), "data-type")
                                == Some("taskList"),
                        ));
                    }
                }
            }
            None
        }
        if let Some((tag, task)) = first_list(&self.nodes, self.active) {
            self.list(&tag, task);
            return Some(0);
        }
        None
    }

    pub fn toggle_task(&mut self, target: Uuid) {
        fn toggle(nodes: &mut [Node], target: Uuid) -> bool {
            for node in nodes {
                if let Node::Container {
                    tag,
                    attrs,
                    children,
                } = node
                {
                    if tag == "li"
                        && children.iter().any(|child| child.find(target).is_some())
                        && composer::attribute(&format!("li{attrs}"), "data-type")
                            == Some("taskItem")
                    {
                        let next = if composer::attribute(&format!("li{attrs}"), "data-checked")
                            == Some("true")
                        {
                            "false"
                        } else {
                            "true"
                        };
                        *attrs = set_attribute(attrs, "data-checked", next);
                        return true;
                    }
                    if toggle(children, target) {
                        return true;
                    }
                }
            }
            false
        }
        toggle(&mut self.nodes, target);
    }
}

fn last_block(node: &Node) -> Option<Uuid> {
    match node {
        Node::Text { id, .. } => Some(*id),
        Node::Container { children, .. } => children.iter().rev().find_map(last_block),
        _ => None,
    }
}

/// Clipboard HTML is imported through the editor's schema, never retained as
/// arbitrary accepted HTML. External image URLs and executable attributes have
/// no native editor representation.
pub(super) fn paste_html(source: &str) -> String {
    let mut result = String::new();
    let mut rest = source;
    while !rest.is_empty() {
        let Some(open) = rest.find('<') else {
            result.push_str(rest);
            break;
        };
        result.push_str(&rest[..open]);
        rest = &rest[open..];
        let Some(end) = tag_end(rest) else {
            result.push_str(&composer::escape(rest));
            break;
        };
        let header = &rest[1..end];
        let token = header
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .to_ascii_lowercase();
        let closing = token.starts_with('/');
        let name = token.trim_start_matches('/');
        if !closing
            && matches!(
                name,
                "script" | "style" | "iframe" | "object" | "svg" | "math" | "template"
            )
        {
            rest = matching_close(rest, end + 1, name).map_or("", |(_, end)| &rest[end..]);
            continue;
        }
        if matches!(
            name,
            "p" | "h1"
                | "h2"
                | "h3"
                | "pre"
                | "blockquote"
                | "ul"
                | "ol"
                | "li"
                | "table"
                | "tbody"
                | "thead"
                | "tr"
                | "td"
                | "th"
                | "hr"
                | "span"
                | "strong"
                | "b"
                | "em"
                | "i"
                | "u"
                | "s"
                | "del"
                | "strike"
                | "code"
                | "a"
                | "br"
                | "div"
                | "img"
        ) {
            let attrs = html_attributes(&header[token.len()..]);
            let attachment = attrs
                .iter()
                .find(|(key, _)| key == "data-reference-attachment")
                .and_then(|(_, value)| value.parse::<Uuid>().ok());
            if name != "img" || attachment.is_some() {
                result.push('<');
                if closing {
                    result.push('/');
                }
                result.push_str(name);
                if !closing {
                    for (key, value) in attrs {
                        let allowed = match key.as_str() {
                            "href" => {
                                name == "a"
                                    && (composer::safe_link(&value)
                                        || attachment.is_some() && value == "#")
                            }
                            "data-reference-attachment" => {
                                matches!(name, "a" | "img") && attachment.is_some()
                            }
                            "alt" | "width" => name == "img" && attachment.is_some(),
                            "data-type" => {
                                matches!(value.as_str(), "mention" | "taskList" | "taskItem")
                            }
                            "data-id" => name == "span" && !value.is_empty(),
                            "data-label" | "data-mention-suggestion-char" => name == "span",
                            "class" => name == "span" && value == "mention",
                            "data-checked" => {
                                name == "li" && matches!(value.as_str(), "true" | "false")
                            }
                            "dir" => matches!(value.as_str(), "ltr" | "rtl" | "auto"),
                            "start" => name == "ol" && value.parse::<i64>().is_ok(),
                            "colspan" | "rowspan" | "colwidth" => {
                                matches!(name, "td" | "th")
                                    && value.chars().all(|ch| ch.is_ascii_digit() || ch == ',')
                            }
                            "style" => true,
                            _ => false,
                        };
                        if allowed {
                            let value = if key == "style" {
                                value
                                    .split(';')
                                    .filter_map(|style| {
                                        let (name, value) = style.split_once(':')?;
                                        let name = name.trim().to_ascii_lowercase();
                                        let value = value.trim();
                                        (matches!(
                                            name.as_str(),
                                            "color"
                                                | "font-size"
                                                | "font-weight"
                                                | "font-style"
                                                | "text-decoration"
                                                | "text-align"
                                                | "direction"
                                        ) && !value.contains(['<', '>', '"', '\'', '(', ')'])
                                            && !value.to_ascii_lowercase().contains("url"))
                                        .then(|| format!("{name}:{value}"))
                                    })
                                    .collect::<Vec<_>>()
                                    .join(";")
                            } else {
                                value
                            };
                            result.push_str(&format!(" {key}=\"{}\"", composer::escape(&value)));
                        }
                    }
                }
                result.push('>');
            }
        }
        rest = &rest[end + 1..];
    }
    result
}

fn html_attributes(mut source: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    while !source.trim_start().is_empty() {
        source = source.trim_start();
        let end = source
            .find(|ch: char| ch.is_whitespace() || matches!(ch, '=' | '/'))
            .unwrap_or(source.len());
        if end == 0 {
            break;
        }
        let key = source[..end].to_ascii_lowercase();
        source = source[end..].trim_start();
        if !source.starts_with('=') {
            continue;
        }
        source = source[1..].trim_start();
        let value;
        if let Some(quote) = source.chars().next().filter(|ch| matches!(ch, '\'' | '"')) {
            source = &source[1..];
            let end = source.find(quote).unwrap_or(source.len());
            value = composer::unescape(&source[..end]);
            source = source.get(end + 1..).unwrap_or("");
        } else {
            let end = source.find(char::is_whitespace).unwrap_or(source.len());
            value = composer::unescape(&source[..end]);
            source = &source[end..];
        }
        attrs.push((key, value));
    }
    attrs
}

fn remove_attribute(attrs: &str, key: &str) -> String {
    let mut result = attrs.to_owned();
    for quote in ['"', '\''] {
        let marker = format!("{key}={quote}");
        if let Some(start) = result.find(&marker) {
            if let Some(end) = result[start + marker.len()..].find(quote) {
                result.replace_range(start..start + marker.len() + end + 1, "");
            }
        }
    }
    result
}

fn set_attribute(attrs: &str, key: &str, value: &str) -> String {
    let mut result = attrs.to_owned();
    for quote in ['"', '\''] {
        let marker = format!("{key}={quote}");
        if let Some(start) = result.find(&marker) {
            if let Some(end) = result[start + marker.len()..].find(quote) {
                result.replace_range(start..start + marker.len() + end + 1, "");
            }
        }
    }
    format!(
        "{} {key}=\"{}\"",
        result.trim_end(),
        composer::escape(value)
    )
}

/// Parse the accepted editor vocabulary into native containers. Unknown atoms
/// retain their source, including media, rather than becoming editable markup.
fn parse(source: &str) -> Vec<Node> {
    let mut cursor = source;
    let mut inline = true;
    while let Some(open) = cursor.find('<') {
        cursor = &cursor[open..];
        let Some(end) = tag_end(cursor) else {
            inline = false;
            break;
        };
        let tag = cursor[1..end]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_start_matches('/')
            .trim_end_matches('/')
            .to_ascii_lowercase();
        if cursor[1..end]
            .to_ascii_lowercase()
            .contains("data-reference-attachment")
            || !matches!(
                tag.as_str(),
                "strong"
                    | "b"
                    | "em"
                    | "i"
                    | "u"
                    | "s"
                    | "del"
                    | "strike"
                    | "span"
                    | "a"
                    | "code"
                    | "br"
            )
        {
            inline = false;
            break;
        }
        cursor = &cursor[end + 1..];
    }
    if inline && !source.is_empty() {
        return vec![Node::paragraph(source.into())];
    }
    let mut nodes = Vec::new();
    let mut rest = source;
    while !rest.is_empty() {
        if !rest.starts_with('<') {
            let end = rest.find('<').unwrap_or(rest.len());
            if !rest[..end].trim().is_empty() {
                nodes.push(Node::paragraph(rest[..end].into()));
            }
            rest = &rest[end..];
            continue;
        }
        let Some(end) = tag_end(rest) else {
            nodes.push(Node::paragraph(composer::escape(rest)));
            break;
        };
        let opening = &rest[..=end];
        let header = &rest[1..end];
        let tag = header
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .to_ascii_lowercase();
        if matches!(tag.as_str(), "hr" | "img" | "br" | "input") || header.ends_with('/') {
            nodes.push(Node::Atom(opening.into()));
            rest = &rest[end + 1..];
            continue;
        }
        let Some((close_start, close_end)) = matching_close(rest, end + 1, &tag) else {
            nodes.push(Node::Atom(rest.into()));
            break;
        };
        let inner = &rest[end + 1..close_start];
        let attrs = header[tag.len()..].to_owned();
        let node = if header.contains("data-reference-attachment")
            || matches!(tag.as_str(), "p" | "h1" | "h2" | "h3" | "pre")
                && contains_inline_media(inner)
        {
            // A native text input cannot own an embedded media node. Keep this
            // accepted block intact in the existing native document viewer;
            // editing another paragraph must never discard its media.
            Node::Atom(rest[..close_end].into())
        } else if matches!(tag.as_str(), "p" | "h1" | "h2" | "h3" | "pre") {
            Node::Text {
                id: Uuid::new_v4(),
                tag,
                attrs,
                inner: inner.into(),
            }
        } else if matches!(
            tag.as_str(),
            "table"
                | "tbody"
                | "thead"
                | "tfoot"
                | "tr"
                | "td"
                | "th"
                | "ul"
                | "ol"
                | "li"
                | "blockquote"
                | "div"
        ) {
            Node::Container {
                tag,
                attrs,
                children: parse(inner),
            }
        } else {
            Node::Atom(rest[..close_end].into())
        };
        nodes.push(node);
        rest = &rest[close_end..];
    }
    nodes
}

fn contains_inline_media(source: &str) -> bool {
    let mut rest = source;
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        let Some(end) = tag_end(rest) else {
            return false;
        };
        let header = rest[1..end].to_ascii_lowercase();
        let tag = header
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_start_matches('/')
            .trim_end_matches('/');
        if matches!(
            tag,
            "img"
                | "picture"
                | "audio"
                | "video"
                | "source"
                | "track"
                | "object"
                | "embed"
                | "iframe"
                | "svg"
                | "canvas"
                | "figure"
        ) || header.contains("data-reference-attachment")
        {
            return true;
        }
        rest = &rest[end + 1..];
    }
    false
}

pub(super) fn tag_end(source: &str) -> Option<usize> {
    let mut quote = None;
    source.char_indices().find_map(|(i, ch)| {
        if matches!(ch, '"' | '\'') {
            if quote == Some(ch) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(ch);
            }
        }
        (ch == '>' && quote.is_none()).then_some(i)
    })
}

fn matching_close(source: &str, mut cursor: usize, tag: &str) -> Option<(usize, usize)> {
    let mut depth = 1;
    while cursor < source.len() {
        let start = cursor + source[cursor..].find('<')?;
        let end = start + tag_end(&source[start..])?;
        let token = source[start + 1..end]
            .split_whitespace()
            .next()
            .unwrap_or("");
        if token.eq_ignore_ascii_case(tag) {
            depth += 1;
        }
        if token
            .strip_prefix('/')
            .is_some_and(|name| name.eq_ignore_ascii_case(tag))
        {
            depth -= 1;
            if depth == 0 {
                return Some((start, end + 1));
            }
        }
        cursor = end + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_structure_follows_the_current_block_and_innermost_list() {
        let mut document = Document::new(
            r#"<h2 dir="rtl">A</h2><ol><li><p>B</p><ul data-type="taskList"><li data-type="taskItem"><p>C</p></li></ul></li></ol><pre><code>D</code></pre>"#,
        );
        assert!(document.structure_active("heading"));
        assert!(document.structure_active("direction"));
        let blocks = document.blocks();
        document.select(blocks[1].0);
        assert!(document.structure_active("ordered"));
        assert!(!document.structure_active("heading"));
        document.select(blocks[2].0);
        assert!(document.structure_active("checklist"));
        assert!(!document.structure_active("ordered"));
        assert!(!document.structure_active("bullet"));
        document.select(blocks[3].0);
        assert!(document.structure_active("code"));
        assert!(!document.structure_active("checklist"));
    }

    #[test]
    fn table_layout_places_spans_across_section_rows_without_phantom_cells() {
        let nodes = parse(
            "<thead><tr><th rowspan=\"2\" colspan=\"2\"><p>A</p></th><th><p>B</p></th></tr></thead><tbody><tr><td><p>C</p></td></tr></tbody>",
        );
        let layout = table_layout(&nodes);
        assert_eq!((layout.rows, layout.columns), (2, 3));
        assert_eq!(layout.cells.len(), 3);
        let positions = layout
            .cells
            .iter()
            .map(|cell| (cell.row, cell.column, cell.rowspan, cell.colspan))
            .collect::<Vec<_>>();
        assert_eq!(positions, [(0, 0, 2, 2), (0, 2, 1, 1), (1, 2, 1, 1)]);
    }

    #[test]
    fn table_layout_resolves_exact_integer_width_tracks_and_retains_partial_widths() {
        let nodes = parse(
            "<tr><td colspan=\"2\" colwidth=\"120,240\"><p>A</p></td><td colwidth=\"180\"><p>B</p></td></tr><tr><td></td><td></td><td></td></tr>",
        );
        let layout = table_layout(&nodes);
        assert_eq!(layout.widths, [Some(120), Some(240), Some(180)]);
        assert_eq!(layout.fixed_tracks(), Some((vec![0, 2, 6, 9], 9, 540.)));
        let mixed = parse("<tr><td colwidth=\"120\"></td><td></td></tr>");
        let mixed = table_layout(&mixed);
        assert_eq!(mixed.widths, [Some(120), None]);
        assert!(
            mixed.fixed_tracks().is_none(),
            "partial fixed widths need remaining-space distribution"
        );
    }

    #[test]
    fn table_layout_clips_overlong_rowspan_to_the_actual_table() {
        let nodes = parse("<tr><td rowspan=\"9\"></td><td></td></tr><tr><td></td></tr>");
        let layout = table_layout(&nodes);
        assert_eq!((layout.rows, layout.columns), (2, 2));
        assert_eq!(layout.cells[0].rowspan, 2);
        assert_eq!((layout.cells[2].row, layout.cells[2].column), (1, 1));
    }

    fn saved(document: &Document) -> String {
        let (text, marks, mentions) = document.active_content();
        document.source(&text, &marks, &mentions)
    }

    #[test]
    fn clipboard_slice_preserves_open_context_marks_mentions_and_plain_block_separators() {
        let document = Document::new(
            "<blockquote><ol start=\"3\"><li><p><strong>Before</strong> <span data-type=\"mention\" data-id=\"team:5\">@Team</span></p><p><span style=\"font-size:28px\">After</span></p></li></ol></blockquote>",
        );
        let blocks = document.blocks();
        let slice = document
            .clipboard_slice((blocks[0].0, 2), (blocks[1].0, 3))
            .unwrap();
        assert_eq!(slice.text, "fore @Team\n\nAft");
        assert!(slice.html.contains("<strong>fore</strong>"));
        assert!(slice.html.contains("data-id=\"team:5\""));
        assert!(slice.html.contains("font-size:28px"));
        let header = slice.html.split('>').next().unwrap();
        assert!(header.contains("data-pm-slice=\"2 2 "));
        assert!(header.contains("&quot;blockquote&quot;"));
        assert!(header.contains("&quot;orderedList&quot;"));
        assert!(header.contains("&quot;start&quot;:3"));
        assert!(slice.html.contains("<p><strong>fore</strong>"));
        let imported = paste_html(&slice.html);
        assert!(imported.contains("data-id=\"team:5\""));
        assert!(!imported.contains("data-pm-slice"));
        assert!(
            document
                .clipboard_slice((blocks[0].0, 2), (blocks[0].0, 2))
                .is_none()
        );
    }

    #[test]
    fn clipboard_slice_keeps_table_wrappers_for_cross_cell_content() {
        let document = Document::new(
            "<table><tbody><tr><th><p>Head</p></th><td colspan=\"2\"><p>Value</p></td></tr></tbody></table>",
        );
        let blocks = document.blocks();
        let slice = document
            .clipboard_slice((blocks[0].0, 1), (blocks[1].0, 3))
            .unwrap();
        assert_eq!(slice.text, "ead\n\nVal");
        assert!(slice.html.starts_with("<table data-pm-slice=\"3 3 -2 "));
        assert!(slice.html.contains(
            "<tbody><tr><th><p>ead</p></th><td colspan=\"2\"><p>Val</p></td></tr></tbody>"
        ));
    }

    #[test]
    fn native_display_projects_bounded_typography_and_flattens_table_cells() {
        let projected = Document::native_display(
            "<h1>Title</h1><p>  Normal <span style=\"font-size:28px;color:#ff0000\"><strong>Huge</strong></span>  </p><table><tr><th><p>A</p></th><td><p>B</p></td></tr></table><img data-reference-attachment=\"file\"><ul><li><p>First</p></li></ul>",
        );
        assert!(projected.contains("<h1>Title</h1>"));
        assert!(projected.contains("<p>Normal <strong>Huge</strong></p>"));
        assert!(projected.contains("<strong>A</strong> · B"));
        assert!(projected.contains("•  First"));
        assert!(!projected.contains("font-size"));
        assert!(!projected.contains("color:"));
        assert!(!projected.contains("<table"));
        assert!(!projected.contains("<img"));
    }

    #[test]
    fn clipboard_html_imports_schema_content_without_remote_sources_or_executable_nodes() {
        let source = "<p onclick='bad()'><strong>Safe</strong><script>bad()</script><img src='https://remote.invalid/image.png'><span style='font-size:28px;color:#ff0000;background-image:url(bad)'>Huge</span></p><table><tr><td colspan='2' onmouseover='bad()'><p>Cell</p></td></tr></table>";
        let imported = paste_html(source);
        assert_eq!(
            imported,
            "<p><strong>Safe</strong><span style=\"font-size:28px;color:#ff0000\">Huge</span></p><table><tr><td colspan=\"2\"><p>Cell</p></td></tr></table>"
        );
        let mut document = Document::new("<p><em>BeforeAfter</em></p>");
        let caret = document.paste(6..6, &imported).unwrap();
        assert_eq!(caret, 4);
        let source = saved(&document);
        assert!(source.starts_with("<p><em>Before</em><strong>Safe</strong>"));
        assert!(source.ends_with("</table><p><em>After</em></p>"));
        assert!(source.contains("<td colspan=\"2\"><p>Cell</p></td>"));
    }

    #[test]
    fn leading_inline_fragment_never_absorbs_following_tables_and_lists() {
        for lead in [
            "<strong>Lead</strong>",
            "<span style=\"color:#ff0000\">Lead</span>",
        ] {
            let table = "<table><tr><td><p>Cell</p></td></tr></table>";
            let list = "<ul><li><p>List item</p></li></ul>";
            let mut document = Document::new(&format!("{lead}{table}{list}"));
            assert!(matches!(&document.nodes[1], Node::Container {tag,..} if tag == "table"));
            assert!(matches!(&document.nodes[2], Node::Container {tag,..} if tag == "ul"));
            assert_eq!(document.active_content().0, "Cell");
            document.commit("Edited cell", &[], &[]);
            let edited = format!("{lead}<table><tr><td><p>Edited cell</p></td></tr></table>{list}");
            assert_eq!(saved(&document), edited);
            let recovered: Document =
                serde_json::from_str(&serde_json::to_string(&document).unwrap()).unwrap();
            assert_eq!(saved(&recovered), edited);
        }
    }

    #[test]
    fn inline_media_blocks_stay_exact_while_neighboring_text_is_edited_and_recovered() {
        for media in [
            "<img src=\"/files/image.png\" width=\"120\">",
            "<span><IMG src=\"/files/image.png\" alt=\"Image\"></span>",
            "<video controls><source src=\"/files/clip.mp4\"></video>",
            "<span data-reference-attachment=\"asset\" data-width=\"480\">File</span>",
        ] {
            let accepted = format!("<p>Before {media} after</p>");
            let mut document = Document::new(&format!("{accepted}<p>Neighbor</p>"));
            assert!(
                matches!(&document.nodes[0], Node::Atom(source) if source == &accepted),
                "the media paragraph must not become a lossy text input"
            );
            assert_eq!(document.active_content().0, "Neighbor");
            document.commit("Edited neighbor", &[], &[]);
            let edited = format!("{accepted}<p>Edited neighbor</p>");
            assert_eq!(saved(&document), edited);
            let recovered: Document =
                serde_json::from_str(&serde_json::to_string(&document).unwrap()).unwrap();
            assert_eq!(saved(&recovered), edited);
        }
        let mut only_media = Document::new("<p>Before <img src=\"/files/image.png\"> after</p>");
        only_media.commit("New paragraph", &[], &[]);
        assert_eq!(
            saved(&only_media),
            "<p>Before <img src=\"/files/image.png\"> after</p><p>New paragraph</p>"
        );
    }

    #[test]
    fn cell_navigation_keeps_unedited_inline_attributes_and_attachment_atoms() {
        let source = "<table><tr><td><p><span style=\"font-size:20px;color:#ff0000\" data-custom=\"accepted\">A &amp; 😀</span></p></td><td><p>Second</p></td></tr></table><div data-reference-attachment=\"a\" data-width=\"480\">attachment</div>";
        let mut document = Document::new(source);
        let original = document.active_content();
        document.commit(&original.0, &original.1, &original.2);
        let next = document.next(false).unwrap();
        document.select(next);
        assert_eq!(saved(&document), source);
        document.commit("Edited", &[], &[]);
        let edited = saved(&document);
        assert!(edited.contains("data-custom=\"accepted\">A &amp; 😀"));
        assert!(edited.contains("<td><p>Edited</p></td>"));
        assert!(
            edited.ends_with(
                "<div data-reference-attachment=\"a\" data-width=\"480\">attachment</div>"
            )
        );
        let recovered: Document =
            serde_json::from_str(&serde_json::to_string(&document).unwrap()).unwrap();
        assert_eq!(saved(&recovered), edited);
    }

    #[test]
    fn empty_list_enter_lifts_only_that_item_and_keeps_siblings() {
        let mut document =
            Document::new("<ul><li><p>First</p></li><li><p></p></li><li><p>Last</p></li></ul>");
        document.select(document.next(false).unwrap());
        let active = document.active;
        document.split(String::new(), String::new());
        assert_eq!(document.active, active);
        assert_eq!(
            saved(&document),
            "<ul><li><p>First</p></li></ul><p></p><ul><li><p>Last</p></li></ul>"
        );
    }

    #[test]
    fn backspace_joins_unicode_marked_items_and_lifts_first_item() {
        let mut document = Document::new(
            "<ul><li><p><strong>😀First</strong></p></li><li><p><em>Second</em></p></li><li><p>Last</p></li></ul>",
        );
        document.select(document.next(false).unwrap());
        assert_eq!(document.backspace(), Some("😀First".len()));
        assert_eq!(
            saved(&document),
            "<ul><li><p><strong>😀First</strong><em>Second</em></p></li><li><p>Last</p></li></ul>"
        );
        assert_eq!(document.backspace(), Some(0));
        assert_eq!(
            saved(&document),
            "<p><strong>😀First</strong><em>Second</em></p><ul><li><p>Last</p></li></ul>"
        );
        let mut paragraphs = Document::new(
            "<h2>A</h2><p><span data-type=\"mention\" data-id=\"00000000-0000-0000-0000-000000000003\">@Alice</span></p>",
        );
        paragraphs.select(paragraphs.next(false).unwrap());
        assert_eq!(paragraphs.backspace(), Some(1));
        assert!(saved(&paragraphs).contains("<h2>A<span data-type=\"mention\""));
        assert_eq!(paragraphs.active_content().2[0].start, 1);
    }

    #[test]
    fn final_table_tab_appends_data_row_without_leaving_table_or_losing_widths() {
        let mut document = Document::new(
            "<table><thead><tr><th><p>Heading</p></th></tr></thead><tbody><tr><td colwidth=\"180\"><p>Value</p></td></tr></tbody></table><p>After</p>",
        );
        assert_eq!(
            document.append_table_row(),
            None,
            "a header cell before a data row is not the final cell"
        );
        document.select(document.next(false).unwrap());
        let next = document.append_table_row().unwrap();
        document.select(next);
        let source = saved(&document);
        assert!(source.contains(
            "<td colwidth=\"180\"><p>Value</p></td></tr><tr><td colwidth=\"180\"><p></p></td></tr>"
        ));
        assert!(source.ends_with("</tbody></table><p>After</p>"));
        assert_eq!(document.active_content().0, "");
    }

    #[test]
    fn nested_list_conversion_targets_the_nearest_list() {
        let mut document = Document::new(
            "<ul><li><p>Outer</p><ul><li><p>Nested</p></li></ul></li><li><p>Sibling</p></li></ul>",
        );
        document.select(document.next(false).unwrap());
        document.list("ol", false);
        assert_eq!(
            saved(&document),
            "<ul><li><p>Outer</p><ol><li><p>Nested</p></li></ol></li><li><p>Sibling</p></li></ul>"
        );
    }

    #[test]
    fn list_tab_nests_marked_item_and_shift_tab_restores_it_without_touching_siblings() {
        let source = "<ul><li><p>First</p></li><li><p><strong>😀Second</strong></p></li><li><p>Last</p></li></ul>";
        let mut document = Document::new(source);
        assert!(
            !document.indent_list(false),
            "the first item has no previous sibling to nest under"
        );
        assert_eq!(saved(&document), source);
        document.select(document.next(false).unwrap());
        let active = document.active;
        assert!(document.indent_list(false));
        assert_eq!(document.active, active);
        assert_eq!(
            saved(&document),
            "<ul><li><p>First</p><ul><li><p><strong>😀Second</strong></p></li></ul></li><li><p>Last</p></li></ul>"
        );
        assert!(document.indent_list(true));
        assert_eq!(document.active, active);
        assert_eq!(saved(&document), source);
    }

    #[test]
    fn list_shift_tab_moves_following_nested_items_under_the_lifted_item() {
        let mut document = Document::new(
            "<ol><li><p>Outer</p><ol><li><p>Before</p></li><li><p>Selected</p></li><li><p>Following</p></li></ol></li><li><p>Last</p></li></ol>",
        );
        document.select(document.next(false).unwrap());
        document.select(document.next(false).unwrap());
        assert!(document.indent_list(true));
        assert_eq!(
            saved(&document),
            "<ol><li><p>Outer</p><ol><li><p>Before</p></li></ol></li><li><p>Selected</p><ol><li><p>Following</p></li></ol></li><li><p>Last</p></li></ol>"
        );
        assert!(
            document.indent_list(true),
            "root Shift+Tab lifts the selected item out of the list"
        );
        assert_eq!(
            saved(&document),
            "<ol><li><p>Outer</p><ol><li><p>Before</p></li></ol></li></ol><p>Selected</p><ol><li><p>Following</p></li></ol><ol><li><p>Last</p></li></ol>"
        );
    }

    #[test]
    fn task_indentation_keeps_checks_and_atomic_mentions() {
        let source = "<ul data-type=\"taskList\"><li data-type=\"taskItem\" data-checked=\"false\"><p>First</p></li><li data-type=\"taskItem\" data-checked=\"true\"><p><span data-type=\"mention\" data-id=\"00000000-0000-0000-0000-000000000003\">@Alice</span></p></li></ul>";
        let mut document = Document::new(source);
        document.select(document.next(false).unwrap());
        assert!(document.indent_list(false));
        assert!(saved(&document).contains(
            "<ul data-type=\"taskList\"><li data-type=\"taskItem\" data-checked=\"true\">"
        ));
        assert_eq!(
            document.active_content().2[0].id,
            Uuid::from_u128(3).to_string()
        );
        assert!(document.indent_list(true));
        assert_eq!(saved(&document), source);
    }
}
