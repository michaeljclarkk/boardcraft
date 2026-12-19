//! The conversation save boundary: literal authoring source and accepted display
//! HTML are separate. Reads of a document never replay mention or task effects.
use html5ever::{
    Attribute, QualName, namespace_url, ns, parse_document, serialize, tendril::TendrilSink,
};
use markup5ever_rcdom::{Handle, Node, NodeData, RcDom, SerializableHandle};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderError {
    SourceLimit,
    RenderLimit,
    Format,
    Depth,
    MentionUnavailable,
    InlineFileMissing,
    InlineFileElement,
    InlineImageType,
    Empty,
}

impl RenderError {
    pub fn code(self) -> &'static str {
        match self {
            Self::SourceLimit => "POST_CONTENT_SOURCE_LIMIT",
            Self::RenderLimit => "POST_CONTENT_RENDER_LIMIT",
            Self::Format => "POST_CONTENT_FORMAT",
            Self::Depth => "POST_CONTENT_DEPTH",
            Self::MentionUnavailable => "POST_CONTENT_MENTION_UNAVAILABLE",
            Self::InlineFileMissing => "POST_CONTENT_INLINE_FILE_MISSING",
            Self::InlineFileElement => "POST_CONTENT_INLINE_FILE_ELEMENT",
            Self::InlineImageType => "POST_CONTENT_INLINE_IMAGE_TYPE",
            Self::Empty => "POST_CONTENT_EMPTY",
        }
    }
    pub fn message(self) -> &'static str {
        match self {
            Self::SourceLimit => "Updates are limited to 100,000 characters of source.",
            Self::RenderLimit => "The rendered update is too large. Shorten the source.",
            Self::Format => "Choose editor, Markdown or HTML content.",
            Self::Depth => "The editor document is nested too deeply.",
            Self::MentionUnavailable => {
                "Mention must refer to an available person or team. Remove the unavailable mention or choose a current target."
            }
            Self::InlineFileMissing => {
                "Inline files must belong to this update. Attach the file before referencing it."
            }
            Self::InlineFileElement => "Use an image or link for an inline file.",
            Self::InlineImageType => "This file is not an image. Use a file link.",
            Self::Empty => "Write some text or attach a file before saving.",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LocalFile {
    pub name: String,
    pub content_type: String,
}

pub struct Rendered {
    pub source: String,
    pub html: String,
    pub mention_ids: Vec<String>,
}

pub fn normalize_source(source: &str) -> Result<String, RenderError> {
    if source.encode_utf16().count() > 100_000 {
        return Err(RenderError::SourceLimit);
    }
    Ok(source.replace('\0', ""))
}

fn document(source: &str) -> Handle {
    let dom = parse_document(RcDom::default(), Default::default()).one(source);
    let body = walk(&dom.document)
        .into_iter()
        .find(|node| tag(node) == Some("body"))
        .unwrap_or_else(|| dom.document.clone());
    // RcDom recursively clears descendants when an ancestor drops. Moving a
    // subtree therefore has to detach it, not just clone its Rc handle.
    detach(&body);
    body
}

/// Mail may reference inline MIME images, but cannot supply trusted editor
/// metadata (mentions, tasks or existing file identities).
pub fn inbound_html(
    source: &str,
    mut image: impl FnMut(&str) -> Option<Uuid>,
) -> Result<String, RenderError> {
    let root = document(&normalize_source(source)?);
    check_depth(&root)?;
    for node in walk(&root) {
        if let NodeData::Element { attrs, .. } = &node.data {
            attrs
                .borrow_mut()
                .retain(|a| !a.name.local.starts_with("data-"));
        }
        if tag(&node) == Some("img") {
            let src = attr(&node, "src").unwrap_or_default();
            if let Some(id) = src
                .get(..4)
                .filter(|scheme| scheme.eq_ignore_ascii_case("cid:"))
                .and_then(|_| image(&src[4..]))
            {
                remove_attr(&node, "src");
                set_attr(&node, "data-reference-attachment", &id.to_string());
                set_attr(&node, "width", "480");
            } else {
                detach(&node);
            }
        }
    }
    sanitize(&root, 0)?;
    Ok(html(&root, true))
}

fn tag(node: &Handle) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(name.local.as_ref()),
        _ => None,
    }
}

fn attr(node: &Handle, key: &str) -> Option<String> {
    match &node.data {
        NodeData::Element { attrs, .. } => attrs
            .borrow()
            .iter()
            .find(|a| a.name.ns == ns!() && a.name.local.as_ref() == key)
            .map(|a| a.value.to_string()),
        _ => None,
    }
}

fn set_attr(node: &Handle, key: &str, value: &str) {
    if let NodeData::Element { attrs, .. } = &node.data {
        let mut attrs = attrs.borrow_mut();
        if let Some(attribute) = attrs
            .iter_mut()
            .find(|a| a.name.ns == ns!() && a.name.local.as_ref() == key)
        {
            attribute.value = value.into();
        } else {
            attrs.push(Attribute {
                name: QualName::new(None, ns!(), key.into()),
                value: value.into(),
            });
        }
    }
}

fn remove_attr(node: &Handle, key: &str) {
    if let NodeData::Element { attrs, .. } = &node.data {
        attrs.borrow_mut().retain(|a| a.name.local.as_ref() != key);
    }
}

fn element(name: &str) -> Handle {
    Node::new(NodeData::Element {
        name: QualName::new(None, ns!(html), name.into()),
        attrs: RefCell::new(Vec::new()),
        template_contents: RefCell::new(None),
        mathml_annotation_xml_integration_point: false,
    })
}

fn children(node: &Handle, next: Vec<Handle>) {
    for child in &next {
        if let Some(parent) = child.parent.take().and_then(|parent| parent.upgrade()) {
            if !Rc::ptr_eq(&parent, node) {
                parent
                    .children
                    .borrow_mut()
                    .retain(|candidate| !Rc::ptr_eq(candidate, child));
            }
        }
        child.parent.set(Some(Rc::downgrade(node)));
    }
    *node.children.borrow_mut() = next;
}

fn detach(node: &Handle) {
    if let Some(parent) = node.parent.take().and_then(|parent| parent.upgrade()) {
        parent
            .children
            .borrow_mut()
            .retain(|candidate| !Rc::ptr_eq(candidate, node));
    }
}

fn take_children(parent: &Handle) -> Vec<Handle> {
    let children = std::mem::take(&mut *parent.children.borrow_mut());
    for child in &children {
        child.parent.set(None);
    }
    children
}

pub(crate) fn excerpt(html: &str) -> String {
    text(&document(html))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(320)
        .collect()
}

fn text(node: &Handle) -> String {
    let mut result = String::new();
    for node in walk(node) {
        if let NodeData::Text { contents } = &node.data {
            result.push_str(&contents.borrow());
        }
    }
    result
}

fn set_text(node: &Handle, value: &str) {
    children(
        node,
        vec![Node::new(NodeData::Text {
            contents: RefCell::new(value.into()),
        })],
    );
}

fn walk(root: &Handle) -> Vec<Handle> {
    let mut result = Vec::new();
    let mut pending = vec![root.clone()];
    while let Some(node) = pending.pop() {
        pending.extend(node.children.borrow().iter().rev().cloned());
        result.push(node);
    }
    result
}

fn html(node: &Handle, contents_only: bool) -> String {
    let mut bytes = Vec::new();
    let options = serialize::SerializeOpts {
        traversal_scope: if contents_only {
            serialize::TraversalScope::ChildrenOnly(None)
        } else {
            serialize::TraversalScope::IncludeNode
        },
        ..Default::default()
    };
    // Vec's writer cannot fail; the HTML5 serializer also escapes attribute/text content.
    serialize(&mut bytes, &SerializableHandle::from(node.clone()), options)
        .expect("HTML serialization into Vec");
    String::from_utf8(bytes).expect("HTML serializer emits UTF-8")
}

fn protected(node: &Handle) -> bool {
    matches!(tag(node), Some("pre" | "code" | "img" | "a"))
        || matches!(
            attr(node, "data-type").as_deref(),
            Some("mention" | "acceptedText")
        )
        || attr(node, "data-reference-attachment").is_some()
}

fn markdown(source: &str) -> String {
    let mut options = markdown::Options::gfm();
    options.compile.allow_dangerous_html = true;
    options.compile.gfm_tagfilter = false;
    options.parse.constructs.gfm_strikethrough = false;
    // Markdig supplies task-list classes; markdown-rs supplies the checkbox
    // only. Carry parsed task positions through compilation so authored raw
    // HTML checkboxes never acquire task semantics by resemblance.
    let syntax =
        markdown::to_mdast(source, &options.parse).expect("CommonMark without MDX is infallible");
    let mut pending = vec![&syntax];
    let mut inserts = Vec::new();
    let mut tasks = HashMap::new();
    while let Some(node) = pending.pop() {
        if let markdown::mdast::Node::ListItem(item) = node {
            if let Some(checked) = item.checked {
                if let Some(offset) = item
                    .children
                    .first()
                    .and_then(|node| node.position())
                    .map(|position| position.start.offset)
                {
                    let token = Uuid::new_v4().simple().to_string();
                    inserts.push((
                        offset,
                        format!("<span data-reference-markdown-task=\"{token}\"></span>"),
                    ));
                    tasks.insert(token, checked);
                }
            }
        }
        if let Some(children) = node.children() {
            pending.extend(children);
        }
    }
    let mut marked = source.to_owned();
    inserts.sort_unstable_by_key(|(offset, _)| std::cmp::Reverse(*offset));
    for (offset, marker) in inserts {
        marked.insert_str(offset, &marker);
    }
    let compiled = markdown::to_html_with_options(&marked, &options)
        .expect("CommonMark without MDX is infallible");
    if tasks.is_empty() {
        return compiled;
    }
    let root = document(&compiled);
    for marker in walk(&root) {
        if let Some(checked) = attr(&marker, "data-reference-markdown-task")
            .and_then(|id| tasks.get(&id))
            .copied()
        {
            let mut ancestor = parent(&marker);
            while let Some(node) = ancestor {
                if tag(&node) == Some("li") {
                    set_attr(&node, "class", "task-list-item");
                    if let Some(list) = parent(&node).filter(|list| tag(list) == Some("ul")) {
                        set_attr(&list, "class", "contains-task-list");
                    }
                    if let Some(checkbox) = walk(&node).into_iter().find(|node| {
                        tag(node) == Some("input")
                            && attr(node, "type").as_deref() == Some("checkbox")
                    }) {
                        if checked {
                            set_attr(&checkbox, "checked", "");
                        } else {
                            remove_attr(&checkbox, "checked");
                        }
                    }
                    break;
                }
                ancestor = parent(&node);
            }
            detach(&marker);
        }
    }
    html(&root, true)
}

fn parent(node: &Handle) -> Option<Handle> {
    let parent = node.parent.take();
    node.parent.set(parent.clone());
    parent.and_then(|parent| parent.upgrade())
}

fn check_depth(root: &Handle) -> Result<(), RenderError> {
    let mut pending = vec![(root.clone(), 0)];
    while let Some((node, depth)) = pending.pop() {
        if depth > 64 {
            return Err(RenderError::Depth);
        }
        pending.extend(
            node.children
                .borrow()
                .iter()
                .map(|child| (child.clone(), depth + 1)),
        );
    }
    Ok(())
}

fn textual_paragraph(node: &Handle) -> bool {
    matches!(&node.data, NodeData::Element { attrs, .. } if attrs.borrow().is_empty())
        && node
            .children
            .borrow()
            .iter()
            .all(|child| matches!(child.data, NodeData::Text { .. }) || tag(child) == Some("br"))
}

fn related_line(line: &str, continuation: bool) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with('>') {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix(['-', '+', '*']) {
        return rest.starts_with(char::is_whitespace);
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0
        && matches!(trimmed.as_bytes().get(digits), Some(b'.' | b')'))
        && trimmed[digits + 1..].starts_with(char::is_whitespace)
    {
        return true;
    }
    continuation
        && line.chars().take_while(|ch| ch.is_whitespace()).count() >= 2
        && !trimmed.is_empty()
}

fn inline_source(
    node: &Handle,
    protected_nodes: &mut HashMap<String, Handle>,
    depth: usize,
) -> Result<String, RenderError> {
    if depth > 64 {
        return Err(RenderError::Depth);
    }
    let mut result = String::new();
    for child in node.children.borrow().iter() {
        if let NodeData::Text { contents } = &child.data {
            result.push_str(&contents.borrow());
        } else if protected(child) {
            let token = Uuid::new_v4().simple().to_string();
            protected_nodes.insert(token.clone(), child.clone());
            result.push_str(&format!(
                "<span data-reference-editor-node=\"{token}\"></span>"
            ));
        } else if tag(child) == Some("br") {
            result.push_str("<br>\n");
        } else if let Some(name) = tag(child) {
            let opening = html(child, false);
            let head = opening
                .find('>')
                .map_or(opening.as_str(), |end| &opening[..=end]);
            result.push_str(head);
            result.push_str(&inline_source(child, protected_nodes, depth + 1)?);
            result.push_str(&format!("</{name}>"));
        }
    }
    Ok(result)
}

fn restore_nodes(parent: &Handle, originals: &HashMap<String, Handle>) {
    let mut next = Vec::new();
    for child in parent.children.borrow().clone() {
        if let Some(original) =
            attr(&child, "data-reference-editor-node").and_then(|id| originals.get(&id))
        {
            next.push(original.clone());
            continue;
        }
        if let NodeData::Text { contents } = &child.data {
            for (id, original) in originals {
                let replaced = contents.borrow().replace(
                    &format!("<span data-reference-editor-node=\"{id}\"></span>"),
                    &text(original),
                );
                *contents.borrow_mut() = replaced.into();
            }
        } else {
            restore_nodes(&child, originals);
        }
        next.push(child);
    }
    children(parent, next);
}

fn render_editor(parent: &Handle, depth: usize) -> Result<(), RenderError> {
    if depth > 64 {
        return Err(RenderError::Depth);
    }
    let original = parent.children.borrow().clone();
    let mut next = Vec::new();
    let mut index = 0;
    while let Some(node) = original.get(index) {
        index += 1;
        if tag(node).is_none() || protected(node) {
            next.push(node.clone());
            continue;
        }
        if tag(node) != Some("p") {
            render_editor(node, depth + 1)?;
            next.push(node.clone());
            continue;
        }
        let mut paragraphs = vec![node.clone()];
        while textual_paragraph(node)
            && original
                .get(index)
                .is_some_and(|p| tag(p) == Some("p") && textual_paragraph(p))
        {
            paragraphs.push(original[index].clone());
            index += 1;
        }
        let mut tokens = HashMap::new();
        let mut source = String::new();
        let mut previous: Option<String> = None;
        let mut fenced = false;
        for paragraph in &paragraphs {
            let current = inline_source(paragraph, &mut tokens, 0)?;
            if let Some(previous) = &previous {
                source.push_str(
                    if fenced
                        || related_line(previous, false) && related_line(&current, true)
                        || previous.contains('|') && current.contains('|')
                    {
                        "\n"
                    } else {
                        "\n\n"
                    },
                );
            }
            source.push_str(&current);
            for line in current.lines() {
                if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
                    fenced = !fenced;
                }
            }
            previous = Some(current);
        }
        let rendered = document(&markdown(&source));
        restore_nodes(&rendered, &tokens);
        let output = take_children(&rendered);
        if output.len() == 1 && tag(&output[0]) == Some("p") {
            if let NodeData::Element { attrs, .. } = &node.data {
                for attribute in attrs.borrow().iter() {
                    if attribute.name.local.as_ref() != "data-type" {
                        set_attr(&output[0], attribute.name.local.as_ref(), &attribute.value);
                    }
                }
            }
        }
        next.extend(output);
    }
    children(parent, next);
    Ok(())
}

fn safe_style(source: &str) -> String {
    source
        .split(';')
        .filter_map(|declaration| {
            let (property, value) = declaration.split_once(':')?;
            let property = property.trim().to_ascii_lowercase();
            let value = value.trim();
            let lower = value.to_ascii_lowercase();
            (matches!(
                property.as_str(),
                "color"
                    | "background-color"
                    | "font-size"
                    | "font-weight"
                    | "font-style"
                    | "text-align"
                    | "text-decoration"
                    | "vertical-align"
            ) && !value.is_empty()
                && !value
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '\\' | '<' | '>'))
                && !["url(", "expression(", "@import"]
                    .iter()
                    .any(|bad| lower.contains(bad)))
            .then(|| format!("{property}: {value}"))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn sanitize(parent: &Handle, depth: usize) -> Result<(), RenderError> {
    if depth > 64 {
        return Err(RenderError::Depth);
    }
    let mut next = Vec::new();
    for child in parent.children.borrow().clone() {
        match &child.data {
            NodeData::Text { .. } => next.push(child.clone()),
            NodeData::Element { name, attrs, .. }
                if name.ns == ns!(html)
                    && matches!(
                        name.local.as_ref(),
                        "p" | "br"
                            | "strong"
                            | "b"
                            | "em"
                            | "i"
                            | "u"
                            | "s"
                            | "del"
                            | "h1"
                            | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "h6"
                            | "blockquote"
                            | "pre"
                            | "code"
                            | "ul"
                            | "ol"
                            | "li"
                            | "a"
                            | "hr"
                            | "span"
                            | "div"
                            | "table"
                            | "thead"
                            | "tbody"
                            | "tfoot"
                            | "tr"
                            | "th"
                            | "td"
                            | "img"
                            | "sub"
                            | "sup"
                    ) =>
            {
                attrs.borrow_mut().retain(|a| {
                    a.name.ns == ns!()
                        && matches!(
                            a.name.local.as_ref(),
                            "href"
                                | "title"
                                | "data-type"
                                | "data-checked"
                                | "data-id"
                                | "data-label"
                                | "data-reference-attachment"
                                | "alt"
                                | "width"
                                | "height"
                                | "colspan"
                                | "rowspan"
                                | "style"
                                | "dir"
                                | "start"
                        )
                });
                if let Some(style) = attr(&child, "style") {
                    let style = safe_style(&style);
                    if style.is_empty() {
                        remove_attr(&child, "style");
                    } else {
                        set_attr(&child, "style", &style);
                    }
                }
                sanitize(&child, depth + 1)?;
                next.push(child.clone());
            }
            _ => {} // The application sanitizer removes disallowed nodes with their children.
        }
    }
    children(parent, next);
    Ok(())
}

fn has_class(node: &Handle, class: &str) -> bool {
    attr(node, "class").is_some_and(|value| value.split_whitespace().any(|part| part == class))
}

fn prepare_tasks(root: &Handle) {
    for list in walk(root).into_iter().filter(|n| tag(n) == Some("ul")) {
        let tiptap = attr(&list, "data-type").as_deref() == Some("taskList");
        let monday = has_class(&list, "checklist");
        let markdown = has_class(&list, "contains-task-list");
        for item in list
            .children
            .borrow()
            .iter()
            .filter(|n| tag(n) == Some("li"))
        {
            if !(tiptap
                || monday && has_class(item, "checklist_task")
                || markdown && has_class(item, "task-list-item"))
            {
                continue;
            }
            let checked = if tiptap {
                attr(item, "data-checked").as_deref() == Some("true")
            } else if monday {
                has_class(item, "is_checked")
            } else {
                walk(item).iter().any(|n| {
                    tag(n) == Some("input")
                        && attr(n, "type").as_deref() == Some("checkbox")
                        && attr(n, "checked").is_some()
                })
            };
            set_attr(&list, "data-type", "taskList");
            set_attr(item, "data-type", "taskItem");
            set_attr(item, "data-checked", if checked { "true" } else { "false" });
            let next = item
                .children
                .borrow()
                .iter()
                .filter(|n| {
                    !(tag(n) == Some("label") && walk(n).iter().any(|n| tag(n) == Some("input")))
                })
                .cloned()
                .collect();
            children(item, next);
        }
    }
    // Split mixed task/bullet runs before the source class attributes are removed.
    split_task_runs(root);
    validate_task_parents(root, false);
}

fn split_task_runs(parent: &Handle) {
    let mut next = Vec::new();
    for child in parent.children.borrow().clone() {
        split_task_runs(&child);
        if tag(&child) != Some("ul")
            || attr(&child, "data-type").as_deref() != Some("taskList")
            || child
                .children
                .borrow()
                .iter()
                .filter(|n| tag(n).is_some())
                .all(|n| attr(n, "data-type").as_deref() == Some("taskItem"))
        {
            next.push(child);
            continue;
        }
        let mut run: Option<(bool, Handle)> = None;
        for item in take_children(&child) {
            if matches!(&item.data, NodeData::Text { contents } if contents.borrow().trim().is_empty())
            {
                continue;
            }
            let task = attr(&item, "data-type").as_deref() == Some("taskItem");
            if run.as_ref().is_none_or(|(previous, _)| *previous != task) {
                let list = element("ul");
                if let NodeData::Element { attrs, .. } = &child.data {
                    for a in attrs.borrow().iter() {
                        set_attr(&list, a.name.local.as_ref(), &a.value);
                    }
                }
                if !task {
                    remove_attr(&list, "data-type");
                }
                next.push(list.clone());
                run = Some((task, list));
            }
            let list = &run.as_ref().unwrap().1;
            item.parent.set(Some(Rc::downgrade(list)));
            list.children.borrow_mut().push(item);
        }
    }
    children(parent, next);
}

fn validate_task_parents(node: &Handle, parent_is_tasks: bool) {
    if attr(node, "data-type").as_deref() == Some("taskItem")
        && (tag(node) != Some("li") || !parent_is_tasks)
    {
        remove_attr(node, "data-type");
        remove_attr(node, "data-checked");
    }
    let list = tag(node) == Some("ul") && attr(node, "data-type").as_deref() == Some("taskList");
    for child in node.children.borrow().iter() {
        validate_task_parents(child, list);
    }
}

fn add_task_controls(root: &Handle) {
    for item in walk(root)
        .into_iter()
        .filter(|n| tag(n) == Some("li") && attr(n, "data-type").as_deref() == Some("taskItem"))
    {
        let existing = item.children.borrow().clone();
        let body = if existing.len() == 1 && tag(&existing[0]) == Some("div") {
            existing[0].clone()
        } else {
            let body = element("div");
            children(&body, existing);
            body
        };
        let label = element("label");
        let checkbox = element("input");
        set_attr(&checkbox, "type", "checkbox");
        set_attr(&checkbox, "disabled", "");
        if attr(&item, "data-checked").as_deref() == Some("true") {
            set_attr(&checkbox, "checked", "");
        }
        children(&label, vec![checkbox]);
        children(&item, vec![label, body]);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskChangeError {
    Missing,
    Changed,
}

impl TaskChangeError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Missing => "This checklist task no longer exists. Reload the update.",
            Self::Changed => "This task changed elsewhere. Reload the update before retrying.",
        }
    }
}

/// Changes one recognized task in the accepted display document. Call under
/// the item's write lock after checking its exact observed revision.
pub fn set_task(
    html_source: &str,
    index: i32,
    expected_checked: bool,
    checked: bool,
) -> Result<String, TaskChangeError> {
    if index < 0 {
        return Err(TaskChangeError::Missing);
    }
    let root = document(html_source);
    prepare_tasks(&root);
    let task = walk(&root)
        .into_iter()
        .filter(|node| {
            tag(node) == Some("li") && attr(node, "data-type").as_deref() == Some("taskItem")
        })
        .nth(index as usize)
        .ok_or(TaskChangeError::Missing)?;
    if (attr(&task, "data-checked").as_deref() == Some("true")) != expected_checked {
        return Err(TaskChangeError::Changed);
    }
    set_attr(
        &task,
        "data-checked",
        if checked { "true" } else { "false" },
    );
    Ok(html(&root, true))
}

pub fn render(
    source: &str,
    format: &str,
    names: &HashMap<String, String>,
    files: &HashMap<Uuid, LocalFile>,
    previous_html: Option<&str>,
) -> Result<Rendered, RenderError> {
    let source = normalize_source(source)?;
    let root = source_document(&source, format)?;
    finish_render(source, root, names, files, previous_html)
}

fn source_document(source: &str, format: &str) -> Result<Handle, RenderError> {
    let root = match format {
        "markdown" => document(&markdown(&source)),
        "html" => document(&source),
        "editor" => {
            let root = document(&source);
            check_depth(&root)?;
            render_editor(&root, 0)?;
            root
        }
        _ => return Err(RenderError::Format),
    };
    check_depth(&root)?;
    Ok(root)
}

fn finish_render(
    source: String,
    root: Handle,
    names: &HashMap<String, String>,
    files: &HashMap<Uuid, LocalFile>,
    previous_html: Option<&str>,
) -> Result<Rendered, RenderError> {
    if html(&root, true).encode_utf16().count() > 500_000 {
        return Err(RenderError::RenderLimit);
    }
    prepare_tasks(&root);
    sanitize(&root, 0)?;
    let mut historical: HashMap<String, VecDeque<(String, Option<String>)>> = HashMap::new();
    if let Some(previous) = previous_html {
        let previous = document(previous);
        for node in walk(&previous) {
            if attr(&node, "data-type").as_deref() == Some("mention") {
                if let Some(id) = attr(&node, "data-id").filter(|id| {
                    id.strip_prefix("team:")
                        .and_then(|id| Uuid::parse_str(id).ok())
                        .is_some()
                }) {
                    historical
                        .entry(id)
                        .or_default()
                        .push_back((text(&node), attr(&node, "data-label")));
                }
            }
        }
    }
    let mut seen = HashSet::new();
    let mut mention_ids = Vec::new();
    for node in walk(&root) {
        if attr(&node, "data-type").as_deref() != Some("mention") {
            continue;
        }
        let id = attr(&node, "data-id").ok_or(RenderError::MentionUnavailable)?;
        if let Some(name) = names.get(&id) {
            set_text(&node, &format!("@{name}"));
            set_attr(&node, "data-label", name);
        } else if let Some((original, label)) =
            historical.get_mut(&id).and_then(VecDeque::pop_front)
        {
            set_text(&node, &original);
            set_attr(
                &node,
                "data-label",
                label.as_deref().unwrap_or(original.trim_start_matches('@')),
            );
        } else {
            return Err(RenderError::MentionUnavailable);
        }
        if seen.insert(id.clone()) {
            mention_ids.push(id);
        }
    }
    let mut inline = false;
    normalize_files(&root, files, &mut inline)?;
    for node in walk(&root) {
        if tag(&node) == Some("a") && attr(&node, "data-reference-attachment").is_none() {
            if let Some(href) = attr(&node, "href") {
                let lower = href.trim().to_ascii_lowercase();
                let allowed = lower
                    .strip_prefix("http://")
                    .or_else(|| lower.strip_prefix("https://"))
                    .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
                    || lower.starts_with("mailto:");
                if allowed && !href.chars().any(char::is_control) {
                    set_attr(&node, "target", "_blank");
                    set_attr(&node, "rel", "noopener noreferrer");
                } else {
                    remove_attr(&node, "href");
                }
            }
        }
    }
    if text(&root).trim().is_empty() && !inline {
        return Err(RenderError::Empty);
    }
    add_task_controls(&root);
    Ok(Rendered {
        source,
        html: html(&root, true),
        mention_ids,
    })
}

/// Upgrade only pre-renderer stored content for display. This neither writes
/// source nor dispatches mention/automation effects. New authoring uses render.
pub fn render_legacy(
    source: &str,
    format: &str,
    names: &HashMap<String, String>,
    files: &HashMap<Uuid, LocalFile>,
) -> Result<Rendered, RenderError> {
    fn upgrade(parent: &Handle, files: &HashMap<Uuid, LocalFile>) -> Result<(), RenderError> {
        let mut next = Vec::new();
        for node in parent.children.borrow().clone() {
            if tag(&node) == Some("div") {
                if let Some(marker) = attr(&node, "data-reference-attachment") {
                    let id = marker
                        .parse::<Uuid>()
                        .ok()
                        .filter(|id| files.contains_key(id))
                        .ok_or(RenderError::InlineFileMissing)?;
                    let file = &files[&id];
                    let replacement = element(if file.content_type.starts_with("image/") {
                        "img"
                    } else {
                        "a"
                    });
                    set_attr(&replacement, "data-reference-attachment", &id.to_string());
                    if tag(&replacement) == Some("img") {
                        set_attr(
                            &replacement,
                            "width",
                            &attr(&node, "width")
                                .or_else(|| attr(&node, "data-width"))
                                .unwrap_or_else(|| "480".into()),
                        );
                    }
                    next.push(replacement);
                    continue;
                }
            }
            upgrade(&node, files)?;
            next.push(node);
        }
        children(parent, next);
        Ok(())
    }
    let source = normalize_source(source)?;
    let root = source_document(&source, format)?;
    upgrade(&root, files)?;
    let mut legacy_names = names.clone();
    for node in walk(&root) {
        if attr(&node, "data-type").as_deref() == Some("mention") {
            if let Some(id) = attr(&node, "data-id") {
                legacy_names.entry(id).or_insert_with(|| {
                    attr(&node, "data-label")
                        .unwrap_or_else(|| text(&node).trim_start_matches('@').to_owned())
                });
            }
        }
    }
    if text(&root).trim().is_empty()
        && !walk(&root)
            .iter()
            .any(|node| attr(node, "data-reference-attachment").is_some())
        && !files.is_empty()
    {
        let mut ids: Vec<_> = files.keys().copied().collect();
        ids.sort_unstable();
        let mut display = html(&root, true);
        for id in ids {
            display = append_file(&display, id, &files[&id], 480);
        }
        return finish_render(source, document(&display), &legacy_names, files, None);
    }
    finish_render(source, root, &legacy_names, files, None)
}

fn normalize_files(
    parent: &Handle,
    files: &HashMap<Uuid, LocalFile>,
    inline: &mut bool,
) -> Result<(), RenderError> {
    let mut next = Vec::new();
    for node in parent.children.borrow().clone() {
        let marker = attr(&node, "data-reference-attachment");
        if tag(&node) == Some("img") && marker.is_none() {
            continue;
        }
        if let Some(marker) = marker {
            let id = marker
                .parse::<Uuid>()
                .ok()
                .filter(|id| files.contains_key(id))
                .ok_or(RenderError::InlineFileMissing)?;
            let file = &files[&id];
            set_attr(&node, "data-reference-attachment", &id.to_string());
            match tag(&node) {
                Some("img") => {
                    if !file.content_type.starts_with("image/") {
                        return Err(RenderError::InlineImageType);
                    }
                    set_attr(&node, "alt", &file.name);
                    remove_attr(&node, "height");
                    let width = attr(&node, "width")
                        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                        .and_then(|s| s.parse::<u32>().ok())
                        .map_or(480, |w| w.clamp(80, 1200));
                    set_attr(&node, "width", &width.to_string());
                }
                Some("a") => {
                    set_attr(&node, "href", "#");
                    set_text(&node, &file.name);
                }
                _ => return Err(RenderError::InlineFileElement),
            }
            *inline = true;
        }
        normalize_files(&node, files, inline)?;
        next.push(node);
    }
    children(parent, next);
    Ok(())
}

pub fn append_file(source: &str, id: Uuid, file: &LocalFile, width: u16) -> String {
    if source
        .to_ascii_lowercase()
        .contains(&format!("data-reference-attachment=\"{id}\""))
    {
        return source.into();
    }
    let marker = element(if file.content_type.starts_with("image/") {
        "img"
    } else {
        "a"
    });
    set_attr(&marker, "data-reference-attachment", &id.to_string());
    if tag(&marker) == Some("img") {
        set_attr(&marker, "alt", &file.name);
        set_attr(&marker, "width", &width.clamp(80, 1200).to_string());
    } else {
        set_attr(&marker, "href", "#");
        set_text(&marker, &file.name);
    }
    format!("{source}\n\n<p>{}</p>", html(&marker, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_editor_renders_syntax_once_and_protects_accepted_text_and_mentions() {
        let id = Uuid::new_v4().to_string();
        let names = HashMap::from([(id.clone(), "A & B".into())]);
        let source = format!(
            "<p>**new** <span data-type=\"acceptedText\">**literal**</span> <span data-type=\"mention\" data-id=\"{id}\">@Old</span></p>"
        );
        let accepted = render(&source, "editor", &names, &HashMap::new(), None).unwrap();
        assert_eq!(accepted.source, source);
        assert!(
            accepted.html.contains("<strong>new</strong>"),
            "{}",
            accepted.html
        );
        assert!(accepted.html.contains("**literal**"));
        assert_eq!(accepted.mention_ids, [id]);
        assert!(text(&document(&accepted.html)).contains("@A & B"));
        assert!(accepted.html.contains("data-label=\"A &amp; B\""));
    }

    #[test]
    fn mention_identity_is_derived_from_actual_html_not_code_text_or_labels() {
        let code = "`<span data-type=\"mention\" data-id=\"missing\">@Fake</span>`";
        let accepted = render(code, "markdown", &HashMap::new(), &HashMap::new(), None).unwrap();
        assert!(accepted.mention_ids.is_empty());
        assert!(accepted.html.contains("<code>"));
        assert_eq!(
            render(
                "<span data-type=mention data-id=missing>@Fake</span>",
                "html",
                &HashMap::new(),
                &HashMap::new(),
                None
            )
            .err(),
            Some(RenderError::MentionUnavailable)
        );
        let accepted = render(
            "<script><span data-type=mention data-id=missing>@Fake</span></script><p>Safe</p>",
            "html",
            &HashMap::new(),
            &HashMap::new(),
            None,
        )
        .unwrap();
        assert_eq!(text(&document(&accepted.html)), "Safe");
        assert!(accepted.mention_ids.is_empty());
    }

    #[test]
    fn unavailable_team_tokens_are_retained_one_for_one_from_accepted_markup() {
        let id = format!("team:{}", Uuid::new_v4());
        let previous = format!(
            "<p><span data-type=mention data-id=\"{id}\" data-label=\"Past team\">@Past team</span></p>"
        );
        let source = format!("<p><span data-type=mention data-id=\"{id}\">@Forged name</span></p>");
        let accepted = render(
            &source,
            "html",
            &HashMap::new(),
            &HashMap::new(),
            Some(&previous),
        )
        .unwrap();
        assert_eq!(text(&document(&accepted.html)), "@Past team");
        assert!(accepted.html.contains("data-label=\"Past team\""));
        assert_eq!(
            render(
                &(source.clone() + &source),
                "html",
                &HashMap::new(),
                &HashMap::new(),
                Some(&previous)
            )
            .err(),
            Some(RenderError::MentionUnavailable)
        );
    }

    #[test]
    fn inline_file_policy_uses_owned_metadata_and_keeps_accepted_small_widths() {
        let id = Uuid::new_v4();
        let files = HashMap::from([(
            id,
            LocalFile {
                name: "Actual <image>.png".into(),
                content_type: "image/png".into(),
            },
        )]);
        let source = format!(
            "<p><img data-reference-attachment='{id}' width='80' height='900' src='https://unrelated.example/image.png' alt='Wrong'></p>"
        );
        let accepted = render(&source, "html", &HashMap::new(), &files, None).unwrap();
        assert!(accepted.html.contains("width=\"80\""));
        assert!(!accepted.html.contains("height="));
        assert!(!accepted.html.contains("src="));
        assert_eq!(
            attr(
                &walk(&document(&accepted.html))
                    .into_iter()
                    .find(|n| tag(n) == Some("img"))
                    .unwrap(),
                "alt"
            )
            .as_deref(),
            Some("Actual <image>.png")
        );
        let foreign = format!("<img data-reference-attachment='{}'>", Uuid::new_v4());
        assert_eq!(
            render(&foreign, "html", &HashMap::new(), &files, None).err(),
            Some(RenderError::InlineFileMissing)
        );
    }

    #[test]
    fn legacy_owned_markers_and_attachment_only_rows_render_without_source_mutation() {
        let id = Uuid::new_v4();
        let files = HashMap::from([(
            id,
            LocalFile {
                name: "kept.png".into(),
                content_type: "image/png".into(),
            },
        )]);
        let source = format!("<div data-reference-attachment='{id}' data-width='240'></div>");
        let accepted = render_legacy(&source, "editor", &HashMap::new(), &files).unwrap();
        assert_eq!(accepted.source, source);
        assert!(accepted.html.contains("<img"));
        assert!(accepted.html.contains("width=\"240\""));
        let accepted = render_legacy("", "markdown", &HashMap::new(), &files).unwrap();
        assert_eq!(accepted.source, "");
        assert!(accepted.html.contains(&id.to_string()));
        assert_eq!(
            render(&source, "editor", &HashMap::new(), &files, None).err(),
            Some(RenderError::InlineFileElement)
        );
    }

    #[test]
    fn saved_tasks_keep_checks_and_split_ordinary_bullet_runs() {
        let source = "- [x] Done\n- Ordinary\n- [ ] Next";
        let accepted = render(source, "markdown", &HashMap::new(), &HashMap::new(), None).unwrap();
        let root = document(&accepted.html);
        let tasks: Vec<_> = walk(&root)
            .into_iter()
            .filter(|n| attr(n, "data-type").as_deref() == Some("taskItem"))
            .collect();
        assert_eq!(tasks.len(), 2, "{}", accepted.html);
        assert_eq!(attr(&tasks[0], "data-checked").as_deref(), Some("true"));
        assert_eq!(attr(&tasks[1], "data-checked").as_deref(), Some("false"));
        assert_eq!(
            walk(&root).iter().filter(|n| tag(n) == Some("ul")).count(),
            3
        );
        assert_eq!(
            walk(&root)
                .iter()
                .filter(|n| tag(n) == Some("input") && attr(n, "disabled").is_some())
                .count(),
            2
        );
    }

    #[test]
    fn unicode_markdown_task_positions_do_not_promote_authored_html_checkboxes() {
        let source =
            "Résumé ❤️\n\n- [x] Étape\n\n<ul><li><input type=checkbox checked>Raw</li></ul>";
        let accepted = render(source, "markdown", &HashMap::new(), &HashMap::new(), None).unwrap();
        let root = document(&accepted.html);
        let tasks: Vec<_> = walk(&root)
            .into_iter()
            .filter(|node| attr(node, "data-type").as_deref() == Some("taskItem"))
            .collect();
        assert_eq!(tasks.len(), 1, "{}", accepted.html);
        assert!(text(&tasks[0]).contains("Étape"));
        assert!(text(&root).contains("Raw"));
    }

    #[test]
    fn task_change_uses_canonical_order_and_rejects_stale_or_non_task_markers() {
        let accepted = render(
            "- [ ] First\n- Ordinary\n- [x] Second",
            "markdown",
            &HashMap::new(),
            &HashMap::new(),
            None,
        )
        .unwrap();
        let changed = set_task(&accepted.html, 1, true, false).unwrap();
        let root = document(&changed);
        let tasks: Vec<_> = walk(&root)
            .into_iter()
            .filter(|node| attr(node, "data-type").as_deref() == Some("taskItem"))
            .collect();
        assert_eq!(tasks.len(), 2);
        assert_eq!(attr(&tasks[0], "data-checked").as_deref(), Some("false"));
        assert_eq!(attr(&tasks[1], "data-checked").as_deref(), Some("false"));
        assert!(changed.contains("Ordinary"));
        assert_eq!(
            set_task(&accepted.html, 1, false, true),
            Err(TaskChangeError::Changed)
        );
        assert_eq!(
            set_task(&accepted.html, 2, false, true),
            Err(TaskChangeError::Missing)
        );
        assert_eq!(
            set_task(
                "<p data-type=taskItem data-checked=false>Not a task</p>",
                0,
                false,
                true
            ),
            Err(TaskChangeError::Missing)
        );
        assert_eq!(
            set_task(&accepted.html, -1, false, true),
            Err(TaskChangeError::Missing)
        );
    }
}
