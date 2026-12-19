//! The composer's native text, inline marks and mention references. No markup is
//! installed in the editable surface; HTML is produced only at the save boundary.
use gpui_kit::component::Colorize;
use gpui_kit::{FontStyle, FontWeight, HighlightStyle, StrikethroughStyle, UnderlineStyle, px};
use serde::{Deserialize, Serialize};
use std::ops::Range;

struct AuthoringFonts(bool);
impl gpui_kit::Global for AuthoringFonts {}

pub(crate) fn register_fonts(cx: &mut gpui_kit::App) {
    if cx.has_global::<AuthoringFonts>() {
        return;
    }
    // The browser has no installed system faces. Register the actual interface
    // family and styles for this screen instead of relying on synthetic styles.
    let fonts: Vec<std::borrow::Cow<'static, [u8]>> = vec![
        std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/Figtree-Regular.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/Figtree-Medium.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/Figtree-SemiBold.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/Figtree-Bold.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/Figtree-Italic.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!(
            "../../../assets/fonts/Figtree-BoldItalic.ttf"
        )),
        std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/OpenSans-Regular.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!(
            "../../../assets/fonts/OpenSans-Semibold.ttf"
        )),
        std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/OpenSans-Bold.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/OpenSans-Italic.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!(
            "../../../assets/fonts/OpenSans-BoldItalic.ttf"
        )),
    ];
    #[cfg(target_arch = "wasm32")]
    let fonts = {
        let mut fonts = fonts;
        // Cosmic's browser text system has no installed monospace face. Use
        // the same licensed face shipped with its existing font resources.
        fonts.push(std::borrow::Cow::Borrowed(
            include_bytes!("../../../assets/fonts/FiraMono-Medium.ttf").as_slice(),
        ));
        fonts
    };
    let loaded = cx.text_system().add_fonts(fonts).is_ok();
    cx.set_global(AuthoringFonts(loaded));
}

pub(crate) fn fonts_ready(cx: &gpui_kit::App) -> bool {
    cx.try_global::<AuthoringFonts>()
        .is_some_and(|fonts| fonts.0)
}

pub(super) fn literal_document(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|line| format!("<p>{}</p>", escape(line)))
        .collect()
}

/// Canonical legacy display HTML is already rendered. Mark its text provenance
/// before editing, matching acceptedEditorHtml without changing saved display.
pub(super) fn accepted_editor_html(source: &str) -> String {
    let mut result = String::new();
    let mut stack: Vec<(String, bool)> = Vec::new();
    let mut rest = source;
    while !rest.is_empty() {
        let open = rest.find('<').unwrap_or(rest.len());
        let text = &rest[..open];
        if !text.is_empty() && !stack.iter().any(|(_, protected)| *protected) {
            result.push_str("<span data-type=\"acceptedText\">");
            result.push_str(text);
            result.push_str("</span>");
        } else {
            result.push_str(text);
        }
        rest = &rest[open..];
        if rest.is_empty() {
            break;
        }
        let mut quote = None;
        let end = rest.char_indices().find_map(|(index, ch)| {
            if matches!(ch, '\'' | '"') {
                if quote == Some(ch) {
                    quote = None;
                } else if quote.is_none() {
                    quote = Some(ch);
                }
            }
            (ch == '>' && quote.is_none()).then_some(index)
        });
        let Some(end) = end else {
            result.push_str(rest);
            break;
        };
        let tag = &rest[1..end];
        result.push_str(&rest[..=end]);
        rest = &rest[end + 1..];
        let name = tag
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .to_ascii_lowercase();
        if let Some(closing) = name.strip_prefix('/') {
            if let Some(index) = stack.iter().rposition(|(name, _)| name == closing) {
                stack.truncate(index);
            }
        } else if !tag.ends_with('/')
            && !matches!(
                name.as_str(),
                "br" | "hr"
                    | "img"
                    | "input"
                    | "col"
                    | "wbr"
                    | "source"
                    | "meta"
                    | "link"
                    | "area"
                    | "base"
                    | "embed"
                    | "param"
                    | "track"
            )
        {
            let protected = matches!(name.as_str(), "pre" | "code" | "a")
                || matches!(
                    attribute(tag, "data-type"),
                    Some("mention" | "acceptedText")
                );
            stack.push((name, protected));
        }
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum MarkKind {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Color(String),
    Size(u8),
    Link(String),
    AcceptedText,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Mark {
    pub start: usize,
    pub end: usize,
    pub kind: MarkKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Mention {
    pub start: usize,
    pub end: usize,
    pub id: String,
    pub label: String,
}

/// Native composer associations follow editable text, not atomic chips.
/// Removed associations are pruned; typing the same name later cannot tag it.
pub(super) fn native_mentions(text: &str, records: &[Mention]) -> Vec<Mention> {
    let name_character = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '+');
    let mut unique = Vec::<&Mention>::new();
    for record in records {
        if !record.id.is_empty()
            && record.label.len() > 1
            && !unique
                .iter()
                .any(|old| old.id == record.id && old.label == record.label)
        {
            unique.push(record);
        }
    }
    let mut claimed = vec![false; unique.len()];
    let mut result = Vec::new();
    let mut offset = 0;
    while offset < text.len() {
        let ch = text[offset..].chars().next().unwrap();
        if ch != '@'
            || text[..offset]
                .chars()
                .next_back()
                .is_some_and(name_character)
        {
            offset += ch.len_utf8();
            continue;
        }
        let candidate = unique
            .iter()
            .enumerate()
            .filter(|(index, record)| {
                !claimed[*index]
                    && text[offset..].starts_with(&record.label)
                    && !text[offset + record.label.len()..]
                        .chars()
                        .next()
                        .is_some_and(name_character)
            })
            .max_by_key(|(index, record)| (record.label.len(), std::cmp::Reverse(*index)));
        if let Some((index, record)) = candidate {
            claimed[index] = true;
            let end = offset + record.label.len();
            result.push(Mention {
                start: offset,
                end,
                id: record.id.clone(),
                label: record.label.clone(),
            });
            offset = end;
        } else {
            offset += 1;
        }
    }
    result
}

pub(super) fn native_query(text: &str, cursor: usize) -> Option<(usize, String)> {
    let mut cursor = cursor.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let anchor = |value: &str| {
        value
            .char_indices()
            .rev()
            .take_while(|(_, ch)| !ch.is_whitespace())
            .find_map(|(offset, ch)| (ch == '@').then_some(offset))
    };
    let start = anchor(&text[..cursor]).or_else(|| {
        text.chars()
            .next_back()
            .filter(|ch| !ch.is_whitespace())
            .and_then(|_| anchor(text))
    })?;
    if text[..start]
        .chars()
        .next_back()
        .is_some_and(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '+'))
    {
        return None;
    }
    let query = text[start + 1..]
        .split(char::is_whitespace)
        .next()
        .unwrap_or("")
        .to_owned();
    Some((start, query))
}

pub(super) fn native_source(
    text: &str,
    mentions: &[Mention],
    plain: bool,
    mut name: impl FnMut(&str) -> Option<String>,
) -> Option<String> {
    let mut source = String::new();
    let mut cursor = 0;
    let append = |source: &mut String, value: &str| {
        if plain {
            source.push_str(&escape(value).replace('\n', "<br>"));
        } else {
            source.push_str(value);
        }
    };
    for mention in native_mentions(text, mentions) {
        append(&mut source, text.get(cursor..mention.start)?);
        let label = name(&mention.id)?;
        source.push_str(&format!(
            "<span data-type=\"mention\" data-id=\"{}\">@{}</span>",
            escape(&mention.id),
            escape(&label)
        ));
        cursor = mention.end;
    }
    append(&mut source, text.get(cursor..)?);
    Some(if plain {
        format!("<p>{source}</p>")
    } else {
        source
    })
}

pub(super) fn fragment(
    text: &str,
    marks: &[Mark],
    mentions: &[Mention],
    range: Range<usize>,
) -> String {
    let marks: Vec<_> = marks
        .iter()
        .filter_map(|mark| {
            let start = mark.start.max(range.start);
            let end = mark.end.min(range.end);
            (start < end).then(|| Mark {
                start: start - range.start,
                end: end - range.start,
                kind: mark.kind.clone(),
            })
        })
        .collect();
    let mentions: Vec<_> = mentions
        .iter()
        .filter(|mention| mention.start >= range.start && mention.end <= range.end)
        .map(|mention| Mention {
            start: mention.start - range.start,
            end: mention.end - range.start,
            ..mention.clone()
        })
        .collect();
    let source = html(&text[range], &marks, &mentions);
    source[3..source.len() - 4].to_owned()
}

impl MarkKind {
    pub fn accepts_new_text(&self) -> bool {
        !matches!(self, Self::AcceptedText)
    }
    pub fn style(&self, accent: gpui_kit::Hsla, muted: gpui_kit::Hsla) -> HighlightStyle {
        match self {
            Self::Bold => HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            },
            Self::Italic => HighlightStyle {
                font_style: Some(FontStyle::Italic),
                ..Default::default()
            },
            Self::Underline => HighlightStyle {
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                }),
                ..Default::default()
            },
            Self::Strike => HighlightStyle {
                strikethrough: Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                }),
                ..Default::default()
            },
            Self::Code => HighlightStyle {
                background_color: Some(muted),
                ..Default::default()
            },
            Self::Link(_) => HighlightStyle {
                color: Some(accent),
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                }),
                ..Default::default()
            },
            Self::Color(value) => HighlightStyle {
                color: gpui_kit::Hsla::parse_hex(value).ok(),
                ..Default::default()
            },
            // Kit's logical text engine has no size decoration. The shared
            // paragraph element shapes sized runs and supplies their geometry.
            Self::Size(_) | Self::AcceptedText => HighlightStyle::default(),
        }
    }

    fn tags(&self) -> (String, &'static str) {
        match self {
            Self::Bold => ("<strong>".into(), "</strong>"),
            Self::Italic => ("<em>".into(), "</em>"),
            Self::Underline => ("<u>".into(), "</u>"),
            Self::Strike => ("<s>".into(), "</s>"),
            Self::Code => ("<code>".into(), "</code>"),
            Self::Color(color) => (
                format!("<span style=\"color:{}\">", escape(color)),
                "</span>",
            ),
            Self::Size(size) => (format!("<span style=\"font-size:{size}px\">"), "</span>"),
            Self::Link(url) => (format!("<a href=\"{}\">", escape(url)), "</a>"),
            Self::AcceptedText => ("<span data-type=\"acceptedText\">".into(), "</span>"),
        }
    }
}

pub(super) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Serialize independent intervals as disjoint runs, so overlapping bold/italic
/// ranges never produce crossed HTML tags and mention IDs stay structural.
pub(super) fn html(text: &str, marks: &[Mark], mentions: &[Mention]) -> String {
    let mut bounds = vec![0, text.len()];
    for mark in marks {
        bounds.extend([mark.start, mark.end]);
    }
    for mention in mentions {
        bounds.extend([mention.start, mention.end]);
    }
    bounds.retain(|point| *point <= text.len() && text.is_char_boundary(*point));
    bounds.sort_unstable();
    bounds.dedup();
    let mut result = String::from("<p>");
    let mut open_mention = None;
    for pair in bounds.windows(2) {
        let range = pair[0]..pair[1];
        let active: Vec<_> = marks
            .iter()
            .filter(|mark| mark.start <= range.start && mark.end >= range.end)
            .map(|mark| mark.kind.tags())
            .collect();
        let mention = mentions
            .iter()
            .find(|mention| mention.start <= range.start && mention.end >= range.end);
        let identity = mention.map(|mention| (mention.start, mention.end));
        if open_mention != identity {
            if open_mention.is_some() {
                result.push_str("</span>");
            }
            if let Some(mention) = mention {
                result.push_str(&format!(
                    "<span data-type=\"mention\" data-id=\"{}\" data-label=\"{}\" data-mention-suggestion-char=\"@\" class=\"mention\">",
                    escape(&mention.id), escape(mention.label.strip_prefix('@').unwrap_or(&mention.label))
                ));
            }
            open_mention = identity;
        }
        for (open, _) in &active {
            result.push_str(open);
        }
        result.push_str(&escape(&text[range]).replace('\n', "<br>"));
        for (_, close) in active.iter().rev() {
            result.push_str(close);
        }
    }
    if open_mention.is_some() {
        result.push_str("</span>");
    }
    result.push_str("</p>");
    result
}

/// Selection formatting toggles only the chosen range and preserves marks on
/// either side, including when that range cuts through an existing mark.
pub(super) fn toggle(marks: &mut Vec<Mark>, range: Range<usize>, kind: MarkKind) {
    apply(marks, range, Some(kind))
}

/// None removes links without affecting other formatting or neighboring text.
pub(super) fn apply(marks: &mut Vec<Mark>, range: Range<usize>, kind: Option<MarkKind>) {
    if range.is_empty() {
        return;
    }
    let replaces = matches!(
        kind,
        Some(MarkKind::Color(_) | MarkKind::Size(_) | MarkKind::Link(_))
    );
    let same_kind = |value: &MarkKind| match (value, &kind) {
        (MarkKind::Color(_), Some(MarkKind::Color(_)))
        | (MarkKind::Size(_), Some(MarkKind::Size(_)))
        | (MarkKind::Link(_), None | Some(MarkKind::Link(_))) => true,
        _ => Some(value) == kind.as_ref(),
    };
    let remove = !replaces
        && marks
            .iter()
            .filter(|mark| Some(&mark.kind) == kind.as_ref())
            .any(|mark| mark.start <= range.start && mark.end >= range.end);
    let mut next = Vec::new();
    for mark in marks.drain(..) {
        if !same_kind(&mark.kind) || mark.end <= range.start || mark.start >= range.end {
            next.push(mark);
            continue;
        }
        if mark.start < range.start {
            next.push(Mark {
                end: range.start,
                ..mark.clone()
            });
        }
        if mark.end > range.end {
            next.push(Mark {
                start: range.end,
                ..mark
            });
        }
    }
    if let Some(kind) = kind.filter(|_| !remove) {
        next.push(Mark {
            start: range.start,
            end: range.end,
            kind,
        });
    }
    *marks = next;
    compact(marks);
}

pub(super) fn compact(marks: &mut Vec<Mark>) {
    let mut merged: Vec<Mark> = Vec::new();
    for mark in marks.drain(..) {
        if let Some(existing) = merged.iter_mut().find(|existing| {
            existing.kind == mark.kind && existing.start <= mark.end && existing.end >= mark.start
        }) {
            existing.start = existing.start.min(mark.start);
            existing.end = existing.end.max(mark.end);
        } else {
            merged.push(mark);
        }
    }
    *marks = merged;
}

pub(super) fn adjust(marks: &mut Vec<Mark>, edited: Range<usize>, inserted: usize) {
    let delta = inserted as isize - edited.len() as isize;
    let mut adjusted = Vec::new();
    for mut mark in marks.drain(..) {
        if mark.end <= edited.start {
            adjusted.push(mark);
            continue;
        }
        if mark.start >= edited.end {
            mark.start = mark.start.saturating_add_signed(delta);
            mark.end = mark.end.saturating_add_signed(delta);
        } else if mark.kind == MarkKind::AcceptedText {
            if mark.start < edited.start {
                adjusted.push(Mark {
                    start: mark.start,
                    end: edited.start,
                    kind: MarkKind::AcceptedText,
                });
            }
            if mark.end > edited.end {
                adjusted.push(Mark {
                    start: edited.start + inserted,
                    end: mark.end.saturating_add_signed(delta),
                    kind: MarkKind::AcceptedText,
                });
            }
            continue;
        } else {
            mark.start = mark.start.min(edited.start);
            mark.end = if mark.end >= edited.end {
                mark.end.saturating_add_signed(delta)
            } else {
                edited.start + inserted
            };
        }
        if mark.start < mark.end {
            adjusted.push(mark);
        }
    }
    *marks = adjusted;
    compact(marks);
}

pub(super) fn unescape(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        result.push_str(&rest[..start]);
        rest = &rest[start..];
        let Some(end) = rest.find(';').filter(|end| *end <= 16) else {
            result.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| {
                    entity
                        .strip_prefix('#')
                        .and_then(|number| number.parse().ok())
                })
                .and_then(char::from_u32),
        };
        if let Some(character) = decoded {
            result.push(character);
        } else {
            result.push_str(&rest[..=end]);
        }
        rest = &rest[end + 1..];
    }
    result.push_str(rest);
    result
}

pub(super) fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    for quote in ['"', '\''] {
        let marker = format!("{name}={quote}");
        if let Some((_, tail)) = tag.split_once(&marker) {
            return tail.split_once(quote).map(|(value, _)| value);
        }
    }
    None
}

/// Decode the constrained inline editor document we save. Unsupported imported
/// nodes retain their text; executable attributes never enter the native input.
pub(super) fn from_html(source: &str) -> (String, Vec<Mark>, Vec<Mention>) {
    let mut text = String::new();
    let mut marks = Vec::new();
    let mut mentions = Vec::new();
    let mut stack: Vec<(String, usize, Vec<MarkKind>, Option<String>)> = Vec::new();
    let mut rest = source;
    while !rest.is_empty() {
        let Some(open) = rest.find('<') else {
            text.push_str(&unescape(rest));
            break;
        };
        text.push_str(&unescape(&rest[..open]));
        rest = &rest[open + 1..];
        let mut quoted = None;
        let end = rest.char_indices().find_map(|(position, character)| {
            if matches!(character, '"' | '\'') {
                if quoted == Some(character) {
                    quoted = None;
                } else if quoted.is_none() {
                    quoted = Some(character);
                }
            }
            (character == '>' && quoted.is_none()).then_some(position)
        });
        let Some(end) = end else {
            text.push('<');
            text.push_str(&unescape(rest));
            break;
        };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        let name = tag
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .to_ascii_lowercase();
        if name == "br" {
            text.push('\n');
            continue;
        }
        if let Some(closing) = name.strip_prefix('/') {
            if let Some(position) = stack.iter().rposition(|(name, _, _, _)| name == closing) {
                let (_, start, kind, mention) = stack.remove(position);
                if start < text.len() {
                    for kind in kind {
                        marks.push(Mark {
                            start,
                            end: text.len(),
                            kind,
                        });
                    }
                    if let Some(id) = mention {
                        mentions.push(Mention {
                            start,
                            end: text.len(),
                            id,
                            label: text[start..].to_owned(),
                        });
                    }
                }
            }
            if matches!(closing, "p" | "div" | "li" | "h1" | "h2" | "h3" | "pre")
                && !rest.is_empty()
                && !text.ends_with('\n')
            {
                text.push('\n');
            }
            continue;
        }
        let mut kinds = match name.as_str() {
            "strong" | "b" => vec![MarkKind::Bold],
            "em" | "i" => vec![MarkKind::Italic],
            "u" => vec![MarkKind::Underline],
            "s" | "del" | "strike" => vec![MarkKind::Strike],
            "code" => vec![MarkKind::Code],
            "a" => attribute(tag, "href")
                .map(unescape)
                .filter(|url| safe_link(url))
                .map(MarkKind::Link)
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
        if name == "span" && attribute(tag, "data-type") == Some("acceptedText") {
            kinds.push(MarkKind::AcceptedText);
        }
        if name == "span" {
            for style in attribute(tag, "style").unwrap_or("").split(';') {
                if let Some((key, value)) = style.split_once(':') {
                    let value = value.trim();
                    match key.trim() {
                        "color" if gpui_kit::Hsla::parse_hex(value).is_ok() => {
                            kinds.push(MarkKind::Color(value.to_owned()))
                        }
                        "font-size" => {
                            if let Some(size) = value
                                .strip_suffix("px")
                                .and_then(|size| size.parse::<u8>().ok())
                                .filter(|size| *size > 0)
                            {
                                kinds.push(MarkKind::Size(size));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        let mention = (attribute(tag, "data-type") == Some("mention"))
            .then(|| {
                attribute(tag, "data-id")
                    .filter(|value| !value.is_empty())
                    .map(unescape)
            })
            .flatten();
        if !tag.ends_with('/') {
            stack.push((name, text.len(), kinds, mention));
        }
    }
    (text, marks, mentions)
}

pub(super) fn safe_link(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
        && !url.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;
    #[test]
    fn native_query_uses_full_anchor_run_when_platform_caret_lags() {
        assert_eq!(native_query("@Alice", 0), Some((0, "Alice".into())));
        assert_eq!(
            native_query("Text @Alice tail", 7),
            Some((5, "Alice".into()))
        );
        assert_eq!(native_query("Text @Équipe", 8), Some((5, "Équipe".into())));
        assert_eq!(native_query("mail@Alice", 10), None);
        assert_eq!(native_query("@Alice ", 7), None);
        assert_eq!(native_query("(@Alice)", 8), Some((1, "Alice)".into())));
    }
    #[test]
    fn native_mentions_are_editable_whole_names_claimed_once_and_never_recreated() {
        let record = |id: &str, label: &str| Mention {
            start: 0,
            end: label.len(),
            id: id.into(),
            label: label.into(),
        };
        let records = vec![record("person", "@Alex"), record("team:5", "@Alex Team")];
        let live = native_mentions("@Alex Team, @Alex @Alex mail@Alex @Alex.more", &records);
        assert_eq!(
            live.iter()
                .map(|m| (m.id.as_str(), m.start, m.end))
                .collect::<Vec<_>>(),
            vec![("team:5", 0, 10), ("person", 12, 17)]
        );
        let removed = native_mentions("@Aex", &[record("person", "@Alex")]);
        assert!(removed.is_empty());
        assert!(native_mentions("@Alex", &removed).is_empty());
        let unicode = native_mentions(
            "(\u{e9}@Alex) @\u{c9}quipe",
            &[record("team:6", "@\u{c9}quipe")],
        );
        assert_eq!(unicode[0].label, "@\u{c9}quipe");
        let aliases = vec![
            record("person", "@Alex (person)"),
            record("team:5", "@Alex (team:5)"),
        ];
        assert_eq!(
            native_mentions("@Alex (team:5) @Alex (person)", &aliases).len(),
            2
        );
    }

    #[test]
    fn native_save_canonicalizes_only_surviving_associations_and_keeps_markdown_raw() {
        let text = "**raw** @Alex (team:5) <literal>\nnext";
        let records = vec![Mention {
            start: 8,
            end: 22,
            id: "team:5".into(),
            label: "@Alex (team:5)".into(),
        }];
        let canonical = |id: &str| (id == "team:5").then(|| "Alex & Team".to_owned());
        let markdown = native_source(text, &records, false, canonical).unwrap();
        assert_eq!(
            markdown,
            "**raw** <span data-type=\"mention\" data-id=\"team:5\">@Alex &amp; Team</span> <literal>\nnext"
        );
        let plain = native_source(text, &records, true, canonical).unwrap();
        assert!(plain.starts_with("<p>**raw** <span"));
        assert!(plain.ends_with(" &lt;literal&gt;<br>next</p>"));
        assert!(native_source(text, &records, false, |_| None).is_none());
        assert_eq!(
            native_source("@Aex", &records, false, |_| None).as_deref(),
            Some("@Aex")
        );
    }
    #[test]
    fn legacy_display_text_provenance_preserves_styles_and_excludes_new_characters() {
        let source = "<p>**old** <strong>bold</strong> <code>**code**</code> <a href=\"https://example.test\">link</a></p>";
        let protected = accepted_editor_html(source);
        assert!(protected.contains("<span data-type=\"acceptedText\">**old** </span>"));
        assert!(
            protected.contains("<strong><span data-type=\"acceptedText\">bold</span></strong>")
        );
        assert!(protected.contains("<code>**code**</code>"));
        assert!(protected.contains("<a href=\"https://example.test\">link</a>"));
        let (mut text, mut marks, mentions) = from_html(&protected);
        adjust(&mut marks, 3..3, 3);
        text.insert_str(3, "new");
        assert!(
            !marks
                .iter()
                .any(|mark| mark.kind == MarkKind::AcceptedText && mark.start < 6 && mark.end > 3)
        );
        assert!(marks.iter().any(|mark| mark.kind == MarkKind::Bold));
        let encoded = html(&text, &marks, &mentions);
        let (recovered, restored, _) = from_html(&encoded);
        assert_eq!(recovered, text);
        for (offset, _) in text.char_indices() {
            assert_eq!(
                marks.iter().any(|mark| mark.kind == MarkKind::AcceptedText
                    && mark.start <= offset
                    && offset < mark.end),
                restored
                    .iter()
                    .any(|mark| mark.kind == MarkKind::AcceptedText
                        && mark.start <= offset
                        && offset < mark.end)
            );
        }
        assert!(restored.iter().any(|mark| mark.kind == MarkKind::Bold));
        assert!(!MarkKind::AcceptedText.accepts_new_text());
    }

    #[test]
    fn mention_string_identities_and_legacy_uuid_journals_remain_exact() {
        let legacy =
            r#"{"start":0,"end":6,"id":"00000000-0000-0000-0000-000000000005","label":"@Alice"}"#;
        let mention: Mention = serde_json::from_str(legacy).unwrap();
        assert_eq!(mention.id, Uuid::from_u128(5).to_string());
        for id in [
            "team:00000000-0000-0000-0000-000000000005",
            "Pal",
            "monday:team:5",
            "old\"&id",
        ] {
            let mentions = vec![Mention {
                start: 0,
                end: 8,
                id: id.into(),
                label: "@Support".into(),
            }];
            let source = html("@Support", &[], &mentions);
            assert!(source.contains("data-label=\"Support\""));
            assert_eq!(from_html(&source).2[0].id, id);
        }
    }
    #[test]
    fn changing_size_replaces_only_the_selected_interval_and_repeating_it_keeps_the_size() {
        let mut marks = vec![Mark {
            start: 0,
            end: 9,
            kind: MarkKind::Size(12),
        }];
        toggle(&mut marks, 3..6, MarkKind::Size(28));
        toggle(&mut marks, 3..6, MarkKind::Size(28));
        assert_eq!(
            marks
                .iter()
                .map(|mark| (mark.start, mark.end, mark.kind.clone()))
                .collect::<Vec<_>>(),
            vec![
                (0, 3, MarkKind::Size(12)),
                (6, 9, MarkKind::Size(12)),
                (3, 6, MarkKind::Size(28))
            ]
        );
        let source = html("abcdefghi", &marks, &[]);
        let (text, decoded, _) = from_html(&source);
        assert_eq!(text, "abcdefghi");
        assert!(
            decoded
                .iter()
                .any(|mark| mark.start == 3 && mark.end == 6 && mark.kind == MarkKind::Size(28))
        );
    }
    #[test]
    fn rich_source_round_trips_overlapping_marks_mentions_and_escaped_characters() {
        let body = "Hi @Alice & <team>\nnext";
        let marks = vec![
            Mark {
                start: 0,
                end: 6,
                kind: MarkKind::Bold,
            },
            Mark {
                start: 3,
                end: body.len(),
                kind: MarkKind::Italic,
            },
        ];
        let mentions = vec![Mention {
            start: 3,
            end: 9,
            id: Uuid::from_u128(5).to_string(),
            label: "@Alice".into(),
        }];
        let source = html(body, &marks, &mentions);
        assert!(source.contains("&amp; &lt;team&gt;"));
        let (decoded, decoded_marks, decoded_mentions) = from_html(&source);
        assert_eq!(decoded, body);
        assert!(decoded_marks.iter().any(|mark| mark.kind == MarkKind::Bold));
        assert_eq!(decoded_mentions[0].id, mentions[0].id);
        assert_eq!(
            decoded_mentions.len(),
            1,
            "inline marks must never split an atomic mention"
        );
        assert_eq!(
            &decoded[decoded_mentions[0].start..decoded_mentions[0].end],
            "@Alice"
        );
    }
    #[test]
    fn rich_partial_toggle_keeps_surrounding_style_and_unicode_edits_track_ranges() {
        let mut marks = vec![Mark {
            start: 0,
            end: 12,
            kind: MarkKind::Bold,
        }];
        toggle(&mut marks, 3..6, MarkKind::Bold);
        assert_eq!(
            marks
                .iter()
                .map(|mark| (mark.start, mark.end))
                .collect::<Vec<_>>(),
            vec![(0, 3), (6, 12)]
        );
        let mut marks = vec![Mark {
            start: 2,
            end: 5,
            kind: MarkKind::Italic,
        }];
        adjust(&mut marks, 2..2, "😀".len());
        assert_eq!((marks[0].start, marks[0].end), (6, 9));
        assert!(!safe_link("javascript:alert(1)"));
        assert!(safe_link("https://example.test/"));
    }
}
