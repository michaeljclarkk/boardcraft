//! The composer's native text, inline marks and mention references. No markup is
//! installed in the editable surface; HTML is produced only at the save boundary.
use gpui_kit::component::Colorize;
use gpui_kit::{FontStyle, FontWeight, HighlightStyle, StrikethroughStyle, UnderlineStyle, px};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use uuid::Uuid;

struct AuthoringFonts(bool);
impl gpui_kit::Global for AuthoringFonts {}

pub(super) fn register_fonts(cx: &mut gpui_kit::App) {
    if cx.has_global::<AuthoringFonts>() {
        return;
    }
    // The browser has no installed system faces. Register the actual reference
    // family and styles for this screen instead of relying on synthetic styles.
    let loaded = cx
        .text_system()
        .add_fonts(vec![
            std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/Figtree-Regular.ttf")),
            std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/Figtree-Medium.ttf")),
            std::borrow::Cow::Borrowed(include_bytes!(
                "../../../assets/fonts/Figtree-SemiBold.ttf"
            )),
            std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/Figtree-Bold.ttf")),
            std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/Figtree-Italic.ttf")),
            std::borrow::Cow::Borrowed(include_bytes!(
                "../../../assets/fonts/Figtree-BoldItalic.ttf"
            )),
            std::borrow::Cow::Borrowed(include_bytes!(
                "../../../assets/fonts/OpenSans-Regular.ttf"
            )),
            std::borrow::Cow::Borrowed(include_bytes!(
                "../../../assets/fonts/OpenSans-Semibold.ttf"
            )),
            std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/OpenSans-Bold.ttf")),
            std::borrow::Cow::Borrowed(include_bytes!("../../../assets/fonts/OpenSans-Italic.ttf")),
            std::borrow::Cow::Borrowed(include_bytes!(
                "../../../assets/fonts/OpenSans-BoldItalic.ttf"
            )),
        ])
        .is_ok();
    cx.set_global(AuthoringFonts(loaded));
}

pub(super) fn fonts_ready(cx: &gpui_kit::App) -> bool {
    cx.try_global::<AuthoringFonts>()
        .is_some_and(|fonts| fonts.0)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum MarkKind {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Color(String),
    Link(String),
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
    pub id: Uuid,
    pub label: String,
}

impl MarkKind {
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
            Self::Link(url) => (format!("<a href=\"{}\">", escape(url)), "</a>"),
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
                    "<span data-type=\"mention\" data-id=\"{}\">",
                    mention.id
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
    if range.is_empty() {
        return;
    }
    let remove = marks
        .iter()
        .filter(|mark| mark.kind == kind)
        .any(|mark| mark.start <= range.start && mark.end >= range.end);
    let mut next = Vec::new();
    for mark in marks.drain(..) {
        if mark.kind != kind || mark.end <= range.start || mark.start >= range.end {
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
    if !remove {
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
    marks.retain_mut(|mark| {
        if mark.end <= edited.start {
            return true;
        }
        if mark.start >= edited.end {
            mark.start = mark.start.saturating_add_signed(delta);
            mark.end = mark.end.saturating_add_signed(delta);
        } else {
            mark.start = mark.start.min(edited.start);
            mark.end = if mark.end >= edited.end {
                mark.end.saturating_add_signed(delta)
            } else {
                edited.start + inserted
            };
        }
        mark.start < mark.end
    });
}

fn unescape(text: &str) -> String {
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

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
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
    let mut stack: Vec<(String, usize, Option<MarkKind>, Option<Uuid>)> = Vec::new();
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
                    if let Some(kind) = kind {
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
        let kind = match name.as_str() {
            "strong" | "b" => Some(MarkKind::Bold),
            "em" | "i" => Some(MarkKind::Italic),
            "u" => Some(MarkKind::Underline),
            "s" | "del" | "strike" => Some(MarkKind::Strike),
            "code" => Some(MarkKind::Code),
            "a" => attribute(tag, "href")
                .map(unescape)
                .filter(|url| safe_link(url))
                .map(MarkKind::Link),
            "span" => attribute(tag, "style")
                .and_then(|style| style.strip_prefix("color:"))
                .map(|color| color.trim().trim_end_matches(';'))
                .filter(|color| gpui_kit::Hsla::parse_hex(color).is_ok())
                .map(|color| MarkKind::Color(color.to_owned())),
            _ => None,
        };
        let mention = (attribute(tag, "data-type") == Some("mention"))
            .then(|| attribute(tag, "data-id").and_then(|value| value.parse().ok()))
            .flatten();
        if !tag.ends_with('/') {
            stack.push((name, text.len(), kind, mention));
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

/// Structural editor nodes cannot be represented by an inline native input.
/// Keep their accepted source intact rather than flattening a table, checklist,
/// image, alignment or size into a destructive text edit.
pub(super) fn supports_inline(source: &str) -> bool {
    let mut rest = source;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        let mut quoted = None;
        let Some(end) = rest.char_indices().find_map(|(position, character)| {
            if matches!(character, '"' | '\'') {
                if quoted == Some(character) {
                    quoted = None;
                } else if quoted.is_none() {
                    quoted = Some(character);
                }
            }
            (character == '>' && quoted.is_none()).then_some(position)
        }) else {
            return false;
        };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        let name = tag
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_start_matches('/')
            .trim_end_matches('/')
            .to_ascii_lowercase();
        if !matches!(
            name.as_str(),
            "p" | "br"
                | "strong"
                | "b"
                | "em"
                | "i"
                | "u"
                | "s"
                | "del"
                | "strike"
                | "code"
                | "span"
                | "a"
        ) {
            return false;
        }
        if let Some(style) = attribute(tag, "style") {
            if name != "span"
                || style
                    .strip_prefix("color:")
                    .map(|color| color.trim().trim_end_matches(';'))
                    .is_none_or(|color| gpui_kit::Hsla::parse_hex(color).is_err())
            {
                return false;
            }
        }
        if attribute(tag, "dir").is_some()
            || attribute(tag, "align").is_some()
            || attribute(tag, "class").is_some()
        {
            return false;
        }
        if name == "span"
            && attribute(tag, "data-type")
                .is_some_and(|kind| kind != "mention" && kind != "acceptedText")
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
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
            id: Uuid::from_u128(5),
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
        assert!(supports_inline(
            "<p><strong>Safe</strong><span style=\"color:#ff0000\"> color</span></p>"
        ));
        assert!(!supports_inline(
            "<table><tr><td>Keep this cell</td></tr></table>"
        ));
        assert!(!supports_inline(
            "<p style=\"text-align:center\">Keep alignment</p>"
        ));
    }
}
