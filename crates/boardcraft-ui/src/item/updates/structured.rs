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

fn tag_end(source: &str) -> Option<usize> {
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

    fn saved(document: &Document) -> String {
        let (text, marks, mentions) = document.active_content();
        document.source(&text, &marks, &mentions)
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
        assert_eq!(document.active_content().2[0].id, Uuid::from_u128(3));
        assert!(document.indent_list(true));
        assert_eq!(saved(&document), source);
    }
}
