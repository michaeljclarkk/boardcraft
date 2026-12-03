//! One retained Text editor, shared by every board presentation.
use super::*;
use boardcraft_mobile_edit_client::{
    ButtonColumnSettings, ButtonOutcome, CellEdit, CellValue, ColumnKind, CountryValue, DateValue,
    DirectoryUser, DocValue, DropdownOption, DropdownValue, EmailValue, LinkValue, LocationValue,
    PeopleValue, PhoneValue, TagsValue, TimelineValue, TypedCell, UserDateFormat, UserPresentation,
    UserTimeFormat, VoteValue,
};
use gpui_kit::{
    AnyElement, Hsla, StyleRefinement,
    base::{CalendarItemKind, CalendarView, StyledExt as _, TestTextExt},
    component::{
        Colorize as _, ThemeStyled as _, VirtualListScrollHandle,
        button::{ButtonCustomVariant, ButtonVariants},
        calendar::{Calendar, CalendarEvent, CalendarState, Date},
        color_picker::ColorPickerState,
        input::{Textarea, TextareaState},
        popover::Popover,
        slider::{SliderEvent, SliderState},
        time_field::{HourCycle, TimeFieldState, TimePrecision},
    },
    deferred, rems,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<ColumnKind>,
    value: String,
    revision: i64,
    failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_failure: Option<RetainedValue>,
    #[serde(default)]
    item_name: String,
    #[serde(default)]
    column_title: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetainedValue {
    value: String,
    revision: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DateDraft {
    date: String,
    time: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DestinationDraft {
    // Keep the existing Link journal keys for every paired destination.
    url: String,
    label: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CountryDraft {
    code: String,
    name: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WeekDraft {
    // The one text field keeps the typed ISO week ("YYYY-Www") until it parses
    // to that week's Monday date key.
    week: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LocationDraft {
    address: String,
    latitude: String,
    longitude: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TimelineDraft {
    start: String,
    end: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DocDraft {
    title: String,
    content: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PeopleDraft {
    people: Vec<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DropdownDraft {
    label_ids: Vec<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TagsDraft {
    tags: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    search: String,
}
struct TagsEditor {
    selected: Vec<String>,
    search: Entity<InputState>,
    suggestions: Vec<String>,
    query: Option<String>,
    generation: u64,
    loading: bool,
    error: Option<String>,
    request: Option<Task<()>>,
    _events: Subscription,
}
impl TagsEditor {
    fn matching(&self, term: &str) -> Option<&str> {
        self.selected
            .iter()
            .chain(&self.suggestions)
            .find(|tag| tag_eq(tag, term))
            .map(String::as_str)
    }
    fn available(&self) -> Vec<String> {
        let mut available: Vec<String> = Vec::new();
        for tag in &self.suggestions {
            if !self.selected.iter().any(|selected| tag_eq(selected, tag))
                && !available.iter().any(|shown| tag_eq(shown, tag))
            {
                available.push(tag.clone());
            }
        }
        available
    }
}
fn tags_pair(value: Option<&CellValue>) -> TagsDraft {
    TagsDraft {
        tags: match value {
            Some(CellValue::Tags(Some(value))) => value.tags().to_vec(),
            _ => Vec::new(),
        },
        search: String::new(),
    }
}
fn tags_raw(value: Option<&CellValue>) -> String {
    serde_json::to_string(&tags_pair(value)).unwrap()
}
fn tags_value(raw: &str) -> Result<CellValue, ()> {
    let draft: TagsDraft = serde_json::from_str(raw).map_err(|_| ())?;
    Ok(CellValue::Tags(
        (!draft.tags.is_empty()).then(|| TagsValue::new(draft.tags)),
    ))
}
fn tag_term(raw: &str) -> &str {
    ecma_trim(ecma_trim(raw).trim_start_matches('#'))
}
fn tag_eq(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}
fn tags_summary(value: Option<&TagsValue>) -> String {
    value.map_or_else(String::new, |value| value.tags().join(", "))
}
fn dropdown_pair(value: Option<&CellValue>) -> DropdownDraft {
    match value {
        Some(CellValue::Dropdown(Some(value))) => DropdownDraft {
            label_ids: value.label_ids().to_vec(),
        },
        _ => DropdownDraft::default(),
    }
}
fn dropdown_raw(value: Option<&CellValue>) -> String {
    serde_json::to_string(&dropdown_pair(value)).unwrap()
}
fn dropdown_value(raw: &str) -> Result<CellValue, ()> {
    let draft: DropdownDraft = serde_json::from_str(raw).map_err(|_| ())?;
    if draft.label_ids.is_empty() {
        return Ok(CellValue::Dropdown(None));
    }
    Ok(CellValue::Dropdown(Some(DropdownValue::new(
        draft.label_ids,
    ))))
}
fn dropdown_summary(value: Option<&DropdownValue>, labels: &[DropdownOption]) -> String {
    value.map_or_else(String::new, |value| {
        value
            .label_ids()
            .iter()
            .map(|id| {
                labels
                    .iter()
                    .find(|label| &label.id == id)
                    .map_or("Unavailable option", |label| label.name.as_str())
            })
            .collect::<Vec<_>>()
            .join(", ")
    })
}
fn destination_kind(kind: ColumnKind) -> bool {
    matches!(
        kind,
        ColumnKind::Link | ColumnKind::Email | ColumnKind::Phone
    )
}
fn destination_prefix(kind: ColumnKind) -> &'static str {
    match kind {
        ColumnKind::Phone => "phone",
        ColumnKind::Email => "email",
        _ => "link",
    }
}
fn country_pair(value: Option<&CellValue>) -> CountryDraft {
    match value {
        Some(CellValue::Country(Some(value))) => CountryDraft {
            code: value.code().to_owned(),
            name: value.name().to_owned(),
        },
        _ => CountryDraft::default(),
    }
}
fn country_raw(value: Option<&CellValue>) -> String {
    serde_json::to_string(&country_pair(value)).unwrap()
}
fn country_summary(value: Option<&CountryValue>) -> String {
    value.map_or_else(String::new, |value| {
        format!("{} ({})", value.name(), value.code())
    })
}
fn week_pair(value: Option<&CellValue>) -> WeekDraft {
    WeekDraft {
        week: match value {
            Some(CellValue::Week(Some(monday))) => iso_week(monday).unwrap_or_default(),
            _ => String::new(),
        },
    }
}
fn week_raw(value: Option<&CellValue>) -> String {
    serde_json::to_string(&week_pair(value)).unwrap()
}
fn week_value(raw: &str) -> Result<CellValue, ()> {
    let draft: WeekDraft = serde_json::from_str(raw).map_err(|_| ())?;
    let week = draft.week.trim();
    if week.is_empty() {
        return Ok(CellValue::Week(None));
    }
    week_monday(week)
        .map(|monday| CellValue::Week(Some(monday)))
        .ok_or(())
}
fn location_pair(value: Option<&CellValue>) -> LocationDraft {
    match value {
        Some(CellValue::Location(Some(value))) => LocationDraft {
            address: value.address().to_owned(),
            latitude: value.latitude().to_owned(),
            longitude: value.longitude().to_owned(),
        },
        _ => LocationDraft::default(),
    }
}
fn location_raw(value: Option<&CellValue>) -> String {
    serde_json::to_string(&location_pair(value)).unwrap()
}
fn location_summary(value: Option<&LocationValue>) -> String {
    value.map_or_else(String::new, |value| value.address().to_owned())
}
fn timeline_pair(value: Option<&CellValue>) -> TimelineDraft {
    match value {
        Some(CellValue::Timeline(Some(value))) => TimelineDraft {
            start: value.start().to_owned(),
            end: value.end().to_owned(),
        },
        _ => TimelineDraft::default(),
    }
}
fn timeline_raw(value: Option<&CellValue>) -> String {
    serde_json::to_string(&timeline_pair(value)).unwrap()
}
fn timeline_value(raw: &str) -> Result<CellValue, ()> {
    let draft: TimelineDraft = serde_json::from_str(raw).map_err(|_| ())?;
    if draft.start.is_empty() && draft.end.is_empty() {
        return Ok(CellValue::Timeline(None));
    }
    if draft.start.is_empty()
        || draft.end.is_empty()
        || !valid_plain_date(&draft.start)
        || !valid_plain_date(&draft.end)
        || draft.end < draft.start
    {
        return Err(());
    }
    Ok(CellValue::Timeline(Some(TimelineValue::new(
        draft.start,
        draft.end,
    ))))
}
fn valid_plain_date(value: &str) -> bool {
    value.len() == 10
        && value.as_bytes().iter().enumerate().all(|(index, byte)| {
            matches!(index, 4 | 7) && *byte == b'-'
                || !matches!(index, 4 | 7) && byte.is_ascii_digit()
        })
        && value[5..7]
            .parse::<u32>()
            .is_ok_and(|month| (1..=12).contains(&month))
        && value[8..]
            .parse::<u32>()
            .is_ok_and(|day| (1..=31).contains(&day))
}
fn timeline_summary(value: Option<&TimelineValue>, presentation: &UserPresentation) -> String {
    value.map_or_else(String::new, |value| {
        let start_value = DateValue::new(value.start().to_owned(), None);
        let end_value = DateValue::new(value.end().to_owned(), None);
        let start = date_summary(Some(&start_value), presentation);
        let end = date_summary(Some(&end_value), presentation);
        format!("{start} – {end}")
    })
}
fn doc_pair(value: Option<&CellValue>) -> DocDraft {
    match value {
        Some(CellValue::Doc(Some(value))) => DocDraft {
            title: value.title().to_owned(),
            content: value.html().to_owned(),
        },
        _ => DocDraft::default(),
    }
}
fn doc_raw(value: Option<&CellValue>) -> String {
    serde_json::to_string(&doc_pair(value)).unwrap()
}
fn doc_value(raw: &str) -> Result<CellValue, ()> {
    let draft: DocDraft = serde_json::from_str(raw).map_err(|_| ())?;
    if draft.title.is_empty() && draft.content.is_empty() {
        return Ok(CellValue::Doc(None));
    }
    Ok(CellValue::Doc(Some(DocValue::new(
        draft.title,
        draft.content,
    ))))
}
fn doc_summary(value: Option<&DocValue>) -> String {
    value.map_or_else(
        || "Untitled document".into(),
        |value| {
            if value.title().is_empty() {
                "Untitled document".into()
            } else {
                value.title().to_owned()
            }
        },
    )
}
fn people_pair(value: Option<&CellValue>) -> PeopleDraft {
    match value {
        Some(CellValue::People(Some(value))) => PeopleDraft {
            people: value.people().to_vec(),
        },
        _ => PeopleDraft::default(),
    }
}
fn people_raw(value: Option<&CellValue>) -> String {
    serde_json::to_string(&people_pair(value)).unwrap()
}
fn people_value(raw: &str) -> Result<CellValue, ()> {
    let draft: PeopleDraft = serde_json::from_str(raw).map_err(|_| ())?;
    if draft.people.is_empty() {
        return Ok(CellValue::People(None));
    }
    Ok(CellValue::People(Some(PeopleValue::new(draft.people))))
}
fn people_summary(value: Option<&PeopleValue>, users: &[DirectoryUser]) -> String {
    value.map_or_else(String::new, |value| {
        value
            .people()
            .iter()
            .map(|id| {
                users
                    .iter()
                    .find(|user| user.id.to_string() == *id)
                    .map_or_else(|| id.clone(), |user| user.username.clone())
            })
            .collect::<Vec<_>>()
            .join(", ")
    })
}
fn ecma_trim(value: &str) -> &str {
    value.trim_matches(|ch|matches!(ch,'\u{0009}'..='\u{000d}'|'\u{0020}'|'\u{00a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}'))
}
fn link_target(raw: &str) -> Option<String> {
    let raw = ecma_trim(raw);
    let raw = if raw
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("www."))
    {
        format!("https://{raw}")
    } else {
        raw.to_owned()
    };
    let url = gpui_kit::http_client::Url::parse(&raw).ok()?;
    matches!(url.scheme(), "http" | "https" | "mailto").then(|| url.as_str().to_owned())
}
fn destination_pair(value: Option<&CellValue>) -> DestinationDraft {
    let (address, label) = match value {
        Some(CellValue::Link(Some(value))) => (value.url(), value.label()),
        Some(CellValue::Email(Some(value))) => (value.address(), value.label()),
        Some(CellValue::Phone(Some(value))) => (value.number(), value.country()),
        _ => ("", None),
    };
    DestinationDraft {
        url: address.to_owned(),
        label: label.unwrap_or_default().to_owned(),
    }
}
fn destination_raw(value: Option<&CellValue>) -> String {
    serde_json::to_string(&destination_pair(value)).unwrap()
}
fn email_sanitize(raw: &str) -> String {
    raw.replace(['\r', '\n'], "")
        .trim_matches(|ch| matches!(ch, '\t' | '\n' | '\x0c' | '\r' | ' '))
        .to_owned()
}
fn email_from_input(raw: &str) -> String {
    let sanitized = email_sanitize(raw);
    if !sanitized.is_ascii()
        && let Some((local, domain)) = sanitized.split_once('@')
        && let Ok(gpui_kit::http_client::Host::Domain(domain)) =
            gpui_kit::http_client::Host::parse(domain)
    {
        let converted = format!("{local}@{domain}");
        if domain.len() <= 255 && email_validation(&converted).is_none() {
            return converted;
        }
    }
    sanitized
}
fn email_projection(raw: &str) -> String {
    let value = email_sanitize(raw);
    if !value.is_ascii() {
        return value;
    }
    let Some((local, domain)) = value.split_once('@') else {
        return value;
    };
    let mut shown = Vec::new();
    for label in domain.split('.') {
        shown.push(decode_email_label(label).unwrap_or_else(|| label.to_owned()));
    }
    format!("{local}@{}", shown.join("."))
}
fn decode_email_label(label: &str) -> Option<String> {
    let Some(encoded) = label.strip_prefix("xn--") else {
        return Some(label.to_owned());
    };
    if encoded.is_empty() || encoded.len() > 63 {
        return None;
    }
    let (basic, mut cursor) = encoded
        .rfind('-')
        .map_or(("", 0), |split| (&encoded[..split], split + 1));
    if !basic.is_ascii() {
        return None;
    }
    let mut output: Vec<u32> = basic.bytes().map(u32::from).collect();
    let (mut n, mut index, mut bias) = (128_u32, 0_u32, 72_u32);
    while cursor < encoded.len() {
        let (old, mut weight, mut k) = (index, 1_u32, 36_u32);
        loop {
            let byte = *encoded.as_bytes().get(cursor)?;
            cursor += 1;
            let digit = match byte {
                b'a'..=b'z' => u32::from(byte - b'a'),
                b'A'..=b'Z' => u32::from(byte - b'A'),
                b'0'..=b'9' => u32::from(byte - b'0') + 26,
                _ => return None,
            };
            index = index.checked_add(digit.checked_mul(weight)?)?;
            let threshold = k.saturating_sub(bias).clamp(1, 26);
            if digit < threshold {
                break;
            }
            weight = weight.checked_mul(36 - threshold)?;
            k = k.checked_add(36)?;
        }
        let points = u32::try_from(output.len()).ok()?.checked_add(1)?;
        let mut delta = index.checked_sub(old)?;
        delta = if old == 0 { delta / 700 } else { delta / 2 };
        delta = delta.checked_add(delta / points)?;
        let mut adjustment = 0_u32;
        while delta > 455 {
            delta /= 35;
            adjustment = adjustment.checked_add(36)?;
        }
        bias = adjustment.checked_add(36_u32.checked_mul(delta)? / (delta + 38))?;
        n = n.checked_add(index / points)?;
        index %= points;
        char::from_u32(n)?;
        output.insert(index as usize, n);
        index = index.checked_add(1)?;
    }
    let decoded: String = output
        .into_iter()
        .map(char::from_u32)
        .collect::<Option<_>>()?;
    match gpui_kit::http_client::Host::parse(&decoded).ok()? {
        gpui_kit::http_client::Host::Domain(encoded) if encoded.eq_ignore_ascii_case(label) => {
            Some(decoded)
        }
        _ => None,
    }
}
fn email_validation(value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    let Some((local, domain)) = value.split_once('@') else {
        return Some(format!(
            "Please include an '@' in the email address. '{value}' is missing an '@'."
        ));
    };
    if local.is_empty() {
        return Some(format!(
            "Please enter a part followed by '@'. '{value}' is incomplete."
        ));
    }
    if domain.is_empty() {
        return Some(format!(
            "Please enter a part following '@'. '{value}' is incomplete."
        ));
    }
    if let Some(ch) = local
        .chars()
        .find(|ch| !(ch.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~.-".contains(*ch)))
    {
        return Some(format!(
            "A part followed by '@' should not contain the symbol '{ch}'."
        ));
    }
    if let Some(ch) = domain
        .chars()
        .find(|ch| !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-')))
    {
        return Some(format!(
            "A part following '@' should not contain the symbol '{ch}'."
        ));
    }
    if domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
        return Some(format!("'.' is used at a wrong position in '{domain}'."));
    }
    if domain
        .split('.')
        .any(|label| label.len() > 63 || label.starts_with('-') || label.ends_with('-'))
    {
        return Some("Please enter an email address.".into());
    }
    None
}
fn email_target(address: &str) -> String {
    let mut href = String::from("mailto:");
    for byte in address.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            href.push(byte as char);
        } else {
            use std::fmt::Write as _;
            write!(href, "%{byte:02X}").unwrap();
        }
    }
    href
}
fn phone_target(number: &str) -> String {
    let mut href = String::from("tel:");
    for byte in number.bytes() {
        if byte.is_ascii_digit() || matches!(byte, b'+' | b'*') {
            href.push(byte as char);
        } else if byte == b'#' {
            href.push_str("%23");
        }
    }
    href
}
fn phone_flag(country: &str) -> Option<String> {
    let country = country.to_uppercase();
    (country.len() == 2 && country.bytes().all(|byte| byte.is_ascii_uppercase())).then(|| {
        country
            .bytes()
            .map(|byte| char::from_u32(0x1f1e6 + u32::from(byte - b'A')).unwrap())
            .collect()
    })
}

enum PhoneLaunchStage {
    Confirm(String),
    Launching,
    Failure(&'static str),
}
struct PhoneLaunch {
    id: u64,
    visit: u64,
    stage: PhoneLaunchStage,
    request: Option<Task<()>>,
    return_focus: Option<FocusHandle>,
}

fn date_input(value: &str) -> String {
    let parts: Vec<_> = value.split('-').collect();
    if parts.len() == 3 {
        format!("{}/{}/{}", parts[1], parts[2], parts[0])
    } else {
        value.into()
    }
}
fn long_text_caption(raw: &str) -> String {
    let mut caption = String::new();
    let mut space = false;
    for ch in raw.chars() {
        if matches!(ch, ' ' | '\t' | '\r' | '\n' | '\u{c}') {
            space = !caption.is_empty();
        } else {
            if space {
                caption.push(' ');
            }
            caption.push(ch);
            space = false;
        }
    }
    caption
}
type LongTextResizeStart = Rc<std::cell::Cell<Option<(gpui_kit::Point<gpui_kit::Pixels>, f32)>>>;

#[derive(Clone)]
struct LongTextResize {
    owner: gpui_kit::EntityId,
    visit: u64,
    start: LongTextResizeStart,
}
fn valid_rating_raw(value: &str) -> bool {
    value.is_empty()
        || CellValue::Rating(Some(value.to_owned()))
            .rating_stars()
            .is_some()
}
fn color_hsv(color: gpui_kit::Hsla) -> [f32; 3] {
    // A manually specified HSL hue remains meaningful at black/gray.
    let retained_hue = color.h * 6.;
    let color = gpui_kit::Rgba::from(color);
    let high = color.r.max(color.g).max(color.b);
    let low = color.r.min(color.g).min(color.b);
    let delta = high - low;
    let hue = if delta == 0. {
        retained_hue
    } else if high == color.r {
        ((color.g - color.b) / delta).rem_euclid(6.)
    } else if high == color.g {
        (color.b - color.r) / delta + 2.
    } else {
        (color.r - color.g) / delta + 4.
    };
    [
        hue * 60.,
        if high == 0. { 0. } else { delta / high * 100. },
        high * 100.,
    ]
}
fn hsv_color([hue, saturation, value]: [f32; 3]) -> gpui_kit::Hsla {
    let hue = hue.rem_euclid(360.) / 60.;
    let value = value / 100.;
    let chroma = value * saturation / 100.;
    let x = chroma * (1. - (hue.rem_euclid(2.) - 1.).abs());
    let [r, g, b] = match hue as u8 {
        0 => [chroma, x, 0.],
        1 => [x, chroma, 0.],
        2 => [0., chroma, x],
        3 => [0., x, chroma],
        4 => [x, 0., chroma],
        _ => [chroma, 0., x],
    };
    let floor = value - chroma;
    let mut color: gpui_kit::Hsla = gpui_kit::Rgba {
        r: r + floor,
        g: g + floor,
        b: b + floor,
        a: 1.,
    }
    .into();
    color.h = hue / 6.;
    color
}
struct ColorChooser {
    state: Entity<ColorPickerState>,
    // Android keeps the precise opening HSV separately from integer SeekBar progress.
    hsv: [f32; 3],
    opening: gpui_kit::Hsla,
    channels: [Entity<SliderState>; 3],
    focus: [FocusHandle; 3],
    custom: bool,
    format: usize,
    inputs: [Entity<InputState>; 3],
    manual: [f32; 3],
    well_bounds: Rc<std::cell::Cell<gpui_kit::Bounds<gpui_kit::Pixels>>>,
    drag: Option<gpui_kit::Point<gpui_kit::Pixels>>,
    screen_pick: Option<Task<()>>,
    _sliders: Vec<Subscription>,
    _inputs: Vec<Subscription>,
}
impl ColorChooser {
    fn values(&self, cx: &App) -> [f32; 3] {
        std::array::from_fn(|part| self.channels[part].read(cx).value().start())
    }
}
fn rounded_color_hex(color: gpui_kit::Hsla) -> String {
    let color = gpui_kit::Rgba::from(color);
    format!(
        "#{:02x}{:02x}{:02x}",
        (color.r * 255.).round() as u8,
        (color.g * 255.).round() as u8,
        (color.b * 255.).round() as u8
    )
}
fn color_progress(hsv: [f32; 3]) -> [f32; 3] {
    [
        hsv[0].trunc().clamp(0., 360.),
        hsv[1].round().clamp(0., 100.),
        hsv[2].round().clamp(0., 100.),
    ]
}
fn color_manual_values(color: gpui_kit::Hsla, format: usize) -> [f32; 3] {
    if format == 1 {
        [
            (color.h * 360.).round() % 360.,
            (color.s * 100.).round(),
            (color.l * 100.).round(),
        ]
    } else {
        let c = gpui_kit::Rgba::from(color);
        [
            (c.r * 255.).round(),
            (c.g * 255.).round(),
            (c.b * 255.).round(),
        ]
    }
}
fn color_manual_text(color: gpui_kit::Hsla, format: usize, part: usize) -> String {
    if format == 2 {
        rounded_color_hex(color).to_ascii_uppercase()
    } else {
        let value = color_manual_values(color, format)[part];
        format!(
            "{value:.0}{}",
            if format == 1 && part > 0 { "%" } else { "" }
        )
    }
}
fn color_slider_handle() -> AnyElement {
    gpui_kit::canvas(
        |_, _, _| (),
        |bounds, _, w, _| {
            // Chromium's transparent 47×58 selection-handle canvas; only its
            // passive 25×37 pentagon is painted, the public Slider owns dragging.
            let unit = bounds.size.width / 47.;
            let at = |x: f32, y: f32| bounds.origin + gpui_kit::point(unit * x, unit * y);
            let mut body = gpui_kit::PathBuilder::fill();
            body.move_to(at(11., 15.));
            body.line_to(at(23., 3.));
            body.line_to(at(36., 15.));
            body.line_to(at(36., 40.));
            body.line_to(at(11., 40.));
            body.close();
            if let Ok(path) = body.build() {
                w.paint_path(path, gpui_kit::rgba(0x1990d0fa));
            }
            let mut top = gpui_kit::PathBuilder::fill();
            top.move_to(at(11., 15.));
            top.line_to(at(23., 3.));
            top.line_to(at(36., 15.));
            top.close();
            if let Ok(path) = top.build() {
                w.paint_path(path, gpui_kit::rgba(0x5ecbeefa));
            }
        },
    )
    .size_full()
    .into_any_element()
}
fn mobile_color_frame(stroke: gpui_kit::Pixels) -> gpui_kit::Div {
    // Chromium157 color_picker_border: 4dp corners and a 2 physical-pixel
    // hairline. It is a background drawable, so the border does not consume
    // the frame's explicit 6dp content padding.
    let mut frame = div()
        .absolute()
        .inset_0()
        .rounded(rems(0.25))
        .border_color(gpui_kit::rgb(0x747775));
    frame.style().border_widths.top = Some(stroke.into());
    frame.style().border_widths.right = Some(stroke.into());
    frame.style().border_widths.bottom = Some(stroke.into());
    frame.style().border_widths.left = Some(stroke.into());
    frame
}
fn date_key(value: &str) -> Option<String> {
    if value.is_empty() {
        return Some(String::new());
    }
    let candidate = if value.contains('/') {
        let parts: Vec<_> = value.split('/').collect();
        if parts.len() != 3 {
            return None;
        }
        format!("{:0>4}-{:0>2}-{:0>2}", parts[2], parts[0], parts[1])
    } else {
        value.into()
    };
    if candidate.len() != 10
        || !candidate.as_bytes().iter().enumerate().all(|(i, byte)| {
            if i == 4 || i == 7 {
                *byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
        || &candidate[..4] == "0000"
    {
        return None;
    }
    let Date::Single(Some(_)) = Date::Single(candidate.parse().ok()) else {
        return None;
    };
    Some(candidate)
}
pub(super) fn date_caption(value: &str, year: bool, format: UserDateFormat) -> String {
    let parts: Vec<_> = value.split('-').collect();
    let Some(month) = parts
        .get(1)
        .and_then(|month| month.parse::<usize>().ok())
        .filter(|month| (1..=12).contains(month))
    else {
        return value.into();
    };
    let day = parts
        .get(2)
        .and_then(|day| day.parse::<u32>().ok())
        .unwrap_or(0);
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][month - 1];
    let caption = match format {
        UserDateFormat::DayFirst => format!("{day} {month}"),
        UserDateFormat::MonthFirst => format!("{month} {day}"),
    };
    if year {
        format!("{caption}, {}", parts[0].parse::<u32>().unwrap_or(0))
    } else {
        caption
    }
}
fn date_summary(value: Option<&DateValue>, presentation: &UserPresentation) -> String {
    let Some(value) = value else {
        return String::new();
    };
    let mut summary = date_caption(&value.date, true, presentation.date_format);
    if let Some(time) = &value.time {
        let shown = time.strip_suffix(":00").unwrap_or(time);
        let clock = if presentation.time_format == UserTimeFormat::TwelveHour {
            time.get(..2)
                .and_then(|hour| hour.parse::<u32>().ok())
                .map_or_else(
                    || shown.to_owned(),
                    |hour| {
                        format!(
                            "{:02}:{} {}",
                            (hour + 11) % 12 + 1,
                            &shown[3..],
                            if hour < 12 { "AM" } else { "PM" }
                        )
                    },
                )
        } else {
            shown.to_owned()
        };
        summary.push_str(&format!(" {clock} Brisbane"));
    }
    summary
}
// ISO weeks are pure civil arithmetic: a week key is always its Monday date
// key, and every conversion stays inside the years 0001-9999.
fn civil_days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_of_year = (month + 9) % 12;
    let day_of_year = (153 * month_of_year + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}
fn civil_date(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_of_year = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_of_year + 2) / 5 + 1;
    let month = if month_of_year < 10 {
        month_of_year + 3
    } else {
        month_of_year - 9
    };
    (if month <= 2 { year + 1 } else { year }, month, day)
}
fn week_parts(key: &str) -> Option<(i64, i64, i64)> {
    let bytes = key.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return None;
    }
    let (year, month, day) = (
        key[..4].parse::<i64>().ok()?,
        key[5..7].parse::<i64>().ok()?,
        key[8..].parse::<i64>().ok()?,
    );
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    (civil_date(civil_days(year, month, day)) == (year, month, day)).then_some((year, month, day))
}
fn week_days(monday: &str) -> Option<i64> {
    let (year, month, day) = week_parts(monday)?;
    let days = civil_days(year, month, day);
    // 1970-01-01 was a Thursday, so Monday keys are 4 days after the week start.
    (days.rem_euclid(7) == 4).then_some(days)
}
fn civil_key(days: i64) -> Option<String> {
    let (year, month, day) = civil_date(days);
    (1..=9999)
        .contains(&year)
        .then(|| format!("{year:04}-{month:02}-{day:02}"))
}
fn iso_week(monday: &str) -> Option<String> {
    let days = week_days(monday)?;
    // The Thursday of the week owns both the ISO week year and number.
    let thursday = days + 3;
    let (year, _, _) = civil_date(thursday);
    let first = civil_days(year, 1, 1);
    Some(format!("{year:04}-W{:02}", (thursday - first) / 7 + 1))
}
fn week_monday(week: &str) -> Option<String> {
    let week = ecma_trim(week);
    let (year, number) = week.split_once("-W")?;
    if year.len() != 4
        || number.len() != 2
        || !year.bytes().all(|byte| byte.is_ascii_digit())
        || !number.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let (year, number) = (year.parse::<i64>().ok()?, number.parse::<i64>().ok()?);
    if !(1..=9999).contains(&year) || !(1..=53).contains(&number) {
        return None;
    }
    // Week 1 always contains 4 January, so its Monday starts that week.
    let fourth = civil_days(year, 1, 4);
    let monday = fourth - (fourth - 4).rem_euclid(7) + (number - 1) * 7;
    let key = civil_key(monday)?;
    // Round-tripping rejects the 53rd week of years that only have 52.
    (iso_week(&key).as_deref() == Some(week)).then_some(key)
}
fn week_shift(monday: &str, days: i64) -> Option<String> {
    civil_key(week_days(monday)? + days)
}
pub(super) fn week_summary(monday: &str, format: UserDateFormat) -> String {
    let Some(days) = week_days(monday) else {
        return String::new();
    };
    let start = civil_key(days).map(|key| date_caption(&key, true, format));
    let end = civil_key(days + 6).map(|key| date_caption(&key, true, format));
    match (start, end) {
        (Some(start), Some(end)) => format!("{start} - {end}"),
        (Some(start), None) => start,
        _ => String::new(),
    }
}
fn hour_parts(raw: &str) -> Option<(u8, u8)> {
    if raw.len() != 5
        || raw.as_bytes()[2] != b':'
        || !raw
            .bytes()
            .enumerate()
            .all(|(i, c)| i == 2 || c.is_ascii_digit())
    {
        return None;
    }
    let hour = raw[..2].parse::<u8>().ok()?;
    let minute = raw[3..].parse::<u8>().ok()?;
    (hour < 24 && minute < 60).then_some((hour, minute))
}
fn hour_caption(raw: &str, presentation: &UserPresentation) -> String {
    match (hour_parts(raw), presentation.time_format) {
        (Some((hour, minute)), UserTimeFormat::TwelveHour) => format!(
            "{:02}:{minute:02} {}",
            (hour + 11) % 12 + 1,
            if hour < 12 { "AM" } else { "PM" }
        ),
        _ => raw.to_owned(),
    }
}
fn hour_trigger_caption(raw: &str, cycle: Option<UserTimeFormat>) -> String {
    // Hour keeps minute precision; the device clock's seconds never appear.
    match (hour_parts(raw), cycle) {
        (Some((hour, minute)), Some(UserTimeFormat::TwelveHour)) => format!(
            "{:02}:{minute:02} {}",
            (hour + 11) % 12 + 1,
            if hour < 12 { "AM" } else { "PM" }
        ),
        _ => raw.to_owned(),
    }
}
fn hour_dial_minute(degrees: u16) -> u8 {
    // Android RadialTimePickerView prefers the visible five-minute marks.
    let (mut snapped, mut count, mut expected) = (0_u16, 1_u16, 8_u16);
    for degree in 0..=360 {
        if degree == degrees.min(360) {
            return (snapped % 360 / 6) as u8;
        }
        if count == expected {
            snapped += 6;
            expected = if snapped == 360 {
                7
            } else if snapped % 30 == 0 {
                14
            } else {
                4
            };
            count = 1;
        } else {
            count += 1;
        }
    }
    0
}

fn mobile_date_accent() -> gpui_kit::Hsla {
    // Reference Android colorPrimary/colorAccent, local to its shared chooser.
    gpui_kit::rgb(0xD41818).into()
}

fn date_selection_circle(id: SharedString) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .absolute()
        .left(rems(-0.125))
        .top_0()
        .size(rems(2.5))
        .rounded_full()
        .bg(mobile_date_accent())
        .into_any_element()
}

fn time_parts(raw: &str) -> Option<(u8, u8, u8)> {
    let parts: Vec<_> = raw.split(':').collect();
    if !(2..=3).contains(&parts.len())
        || !parts
            .iter()
            .all(|part| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    let (hour, minute, second) = (
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts.get(2).map_or(Some(0), |part| part.parse().ok())?,
    );
    (hour < 24 && minute < 60 && second < 60).then_some((hour, minute, second))
}
fn time_trigger_caption(raw: &str, cycle: Option<UserTimeFormat>) -> String {
    match (time_parts(raw), cycle) {
        (Some((hour, minute, second)), Some(UserTimeFormat::TwelveHour)) => format!(
            "{}:{minute:02}:{second:02} {}",
            (hour + 11) % 12 + 1,
            if hour < 12 { "AM" } else { "PM" }
        ),
        _ => raw.into(),
    }
}
fn picker_digits(raw: &str) -> Option<u32> {
    raw.chars().try_fold(0u32, |value, ch| {
        // Android NumberPicker's accepted digit blocks, not all numeric Unicode.
        let digit = [0x30, 0x660, 0x6f0, 0x966, 0x9e6, 0xce6]
            .into_iter()
            .find_map(|start| {
                (start..start + 10)
                    .contains(&(ch as u32))
                    .then(|| ch as u32 - start)
            })?;
        value.checked_mul(10)?.checked_add(digit)
    })
}
struct TimeWheel {
    scroll: VirtualListScrollHandle,
    min: u32,
    max: u32,
    wraps: bool,
    scrolling: bool,
    settle: Option<Task<()>>,
    sizes: Rc<Vec<gpui_kit::Size<gpui_kit::Pixels>>>,
}
impl TimeWheel {
    fn count(&self) -> usize {
        if self.wraps {
            (self.max - self.min + 1) as usize * 101
        } else {
            4
        }
    }
    fn index(&self, value: u32) -> usize {
        if self.wraps {
            (self.max - self.min + 1) as usize * 50 + (value - self.min) as usize
        } else {
            value as usize + 1
        }
    }
    fn value(&self, row: usize) -> Option<u32> {
        if self.wraps {
            Some(row as u32 % (self.max - self.min + 1) + self.min)
        } else {
            (1..=2).contains(&row).then(|| row as u32 - 1)
        }
    }
}
struct TimeChooser {
    id: u64,
    candidate: Entity<TimeFieldState>,
    cycle: UserTimeFormat,
    inputs: Vec<Entity<InputState>>,
    wheels: Vec<TimeWheel>,
    focus: FocusHandle,
    rem_size: gpui_kit::Pixels,
    viewport: gpui_kit::Size<gpui_kit::Pixels>,
    active_part: usize,
    first_pointer_center: Option<usize>,
    _events: Vec<Subscription>,
}
struct HourChooser {
    id: u64,
    opening_raw: String,
    opening_time: (u8, u8),
    columns: Vec<VirtualListScrollHandle>,
    active_column: usize,
    candidate: Entity<TimeFieldState>,
    cycle: UserTimeFormat,
    minute_view: bool,
    keyboard: bool,
    typed: bool,
    hints: [String; 2],
    period_open: bool,
    inputs: Vec<Entity<InputState>>,
    focus: FocusHandle,
    error: bool,
    drag_start: Option<gpui_kit::Point<gpui_kit::Pixels>>,
    _events: Vec<Subscription>,
}
struct HourSegments {
    visit: u64,
    cycle: UserTimeFormat,
    inputs: Vec<Entity<InputState>>,
    prefix: [String; 2],
    _events: Vec<Subscription>,
}
impl TimeChooser {
    fn value(&self, part: usize, cx: &App) -> u32 {
        let time = self.candidate.read(cx).time();
        match part {
            0 if self.cycle == UserTimeFormat::TwelveHour => (time.hour() as u32 + 11) % 12 + 1,
            0 => time.hour() as u32,
            1 => time.minute() as u32,
            2 => time.second() as u32,
            _ => time.hour() as u32 / 12,
        }
    }
    fn text(&self, part: usize, cx: &App) -> String {
        let value = self.value(part, cx);
        if part == 3 {
            if value == 0 { "AM".into() } else { "PM".into() }
        } else if part == 0 {
            value.to_string()
        } else {
            format!("{value:02}")
        }
    }
    fn body_height(w: &Window) -> gpui_kit::Pixels {
        (rems(17.25)
            .to_pixels(w.rem_size())
            .min(w.viewport_size().height - gpui_kit::px(32.))
            - rems(6.).to_pixels(w.rem_size()))
        .max(gpui_kit::px(0.))
    }
    fn center(&self, part: usize, w: &Window, cx: &App) {
        let row = self.wheels[part].index(self.value(part, cx));
        let height = rems(3.75).to_pixels(w.rem_size());
        self.wheels[part].scroll.set_offset(gpui_kit::point(
            gpui_kit::px(0.),
            Self::body_height(w) / 2. - height * (row as f32 + 0.5),
        ));
    }
}

pub(super) enum TextEvent {
    Saved,
    Changed,
    AccessLost(EditError),
    RetryReadFailed(EditError),
}

pub(super) struct TextCell {
    binding: session::Session,
    board: Uuid,
    key: String,
    column: Uuid,
    kind: ColumnKind,
    item: Uuid,
    title: String,
    name: String,
    button_color: String,
    accepted: Option<TypedCell>,
    baseline: i64,
    input: Entity<InputState>,
    long_text: Option<Entity<TextareaState>>,
    long_text_height: f32,
    long_text_visit: u64,
    long_text_resize_start: LongTextResizeStart,
    scalar_apply: FocusHandle,
    button_focus: FocusHandle,
    button_dialog_focus: FocusHandle,
    color_focus: FocusHandle,
    color_picker: Option<ColorChooser>,
    color_events: Option<Subscription>,
    time_input: Option<Entity<InputState>>,
    country_name: Option<Entity<InputState>>,
    country_events: Vec<Subscription>,
    location_latitude: Option<Entity<InputState>>,
    location_longitude: Option<Entity<InputState>>,
    location_events: Vec<Subscription>,
    timeline_end: Option<Entity<InputState>>,
    timeline_events: Vec<Subscription>,
    people_users: Vec<DirectoryUser>,
    people_selected: Vec<Uuid>,
    people_search: Option<Entity<InputState>>,
    people_loading: bool,
    people_request: Option<Task<()>>,
    dropdown_labels: Vec<DropdownOption>,
    dropdown_selected: Vec<String>,
    dropdown_focus: FocusHandle,
    dropdown_search: Option<Entity<InputState>>,
    dropdown_events: Vec<Subscription>,
    tags: Option<TagsEditor>,
    link_label: Option<Entity<InputState>>,
    link_events: Vec<Subscription>,
    link_scope: FocusHandle,
    link_focused: bool,
    link_visit: u64,
    native_validation: Option<String>,
    phone_launch: Option<PhoneLaunch>,
    phone_launch_id: u64,
    phone_focus: FocusHandle,
    link_trigger_bounds: Rc<std::cell::Cell<gpui_kit::Bounds<gpui_kit::Pixels>>>,
    calendar: Option<Entity<CalendarState>>,
    calendar_open: bool,
    calendar_focus: FocusHandle,
    calendar_years: Option<DateYears>,
    time_picker: Option<TimeChooser>,
    hour_picker: Option<HourChooser>,
    hour_picker_id: u64,
    hour_open_value: Option<CellValue>,
    hour_segments: Option<HourSegments>,
    hour_visit: u64,
    time_picker_id: u64,
    time_trigger_cycle: Option<UserTimeFormat>,
    time_text_fallback: bool,
    date_events: Vec<Subscription>,
    focus: FocusHandle,
    presentation: UiPresentation,
    editable: bool,
    blocked: bool,
    editing: bool,
    saving: bool,
    running: bool,
    button_click_id: Option<Uuid>,
    button_outcome: Option<ButtonOutcome>,
    button_error: Option<String>,
    reading: bool,
    loaded: bool,
    open_after_recovery: bool,
    unreadable: bool,
    failed: bool,
    failed_value: Option<RetainedValue>,
    unsubmitted: Option<RetainedValue>,
    error: Option<String>,
    stored: Option<String>,
    wanted: Option<String>,
    storing: bool,
    storage_failed: bool,
    pending: Option<CellEdit>,
    request: Option<Task<()>>,
    intent_requests: Vec<(u64, Task<()>)>,
    intent_generation: u64,
    intent_preview: Option<CellValue>,
    rating_hover: u8,
    storage: Option<Task<()>>,
    _input: Subscription,
    _blur: Subscription,
}
impl EventEmitter<TextEvent> for TextCell {}

// This is only year-view focus/cursor/geometry. CalendarState remains the sole
// tentative Date, separate from the retained raw pair.
struct DateYears {
    cursor: Option<i32>,
    focus: FocusHandle,
    scroll: VirtualListScrollHandle,
    sizes: Rc<Vec<gpui_kit::Size<gpui_kit::Pixels>>>,
    sized_year: i32,
    rem_size: gpui_kit::Pixels,
    viewport: gpui_kit::Size<gpui_kit::Pixels>,
}
impl DateYears {
    fn sizes(year: i32, rem_size: gpui_kit::Pixels) -> Rc<Vec<gpui_kit::Size<gpui_kit::Pixels>>> {
        Rc::new(
            (1..=9999)
                .map(|row| {
                    gpui_kit::size(
                        gpui_kit::px(0.),
                        rems(if row == year { 3.75 } else { 3. }).to_pixels(rem_size),
                    )
                })
                .collect(),
        )
    }
    fn new(year: i32, w: &Window, cx: &mut App) -> Self {
        let rem_size = w.rem_size();
        let sizes = Self::sizes(year, rem_size);
        let scroll = VirtualListScrollHandle::new();
        let preceding = sizes[..year as usize - 1]
            .iter()
            .map(|row| row.height)
            .sum::<gpui_kit::Pixels>();
        // Native pointer-open places the candidate center ~206 below the card
        // top: 93 header +113 within the year body. The Kit handle owns clamps.
        let panel_height = rems(36.5625)
            .to_pixels(rem_size)
            .min(w.viewport_size().height - gpui_kit::px(16.));
        let body_height = (panel_height - rems(15.4375).to_pixels(rem_size)).max(gpui_kit::px(0.));
        let half = sizes[year as usize - 1].height / 2.;
        let center = if body_height >= half * 2. {
            rems(7.0625)
                .to_pixels(rem_size)
                .max(half)
                .min(body_height - half)
        } else {
            body_height / 2.
        };
        let offset = center - preceding - half;
        scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), offset));
        Self {
            cursor: None,
            focus: cx.focus_handle().tab_stop(true),
            scroll,
            sizes,
            sized_year: year,
            rem_size,
            viewport: w.viewport_size(),
        }
    }
    fn layout(
        &mut self,
        year: i32,
        rem_size: gpui_kit::Pixels,
        viewport: gpui_kit::Size<gpui_kit::Pixels>,
    ) {
        let resized = self.rem_size != rem_size || self.viewport != viewport;
        let visible = |row: i32| {
            let index = row as usize - 1;
            let top = self.sizes[..index]
                .iter()
                .map(|row| row.height)
                .sum::<gpui_kit::Pixels>()
                + self.scroll.offset().y;
            top < self.scroll.bounds().size.height
                && top + self.sizes[index].height > gpui_kit::px(0.)
        };
        let keep_visible = if resized {
            self.cursor
                .filter(|cursor| visible(*cursor))
                .or_else(|| visible(year).then_some(year))
        } else {
            None
        };
        if self.sized_year != year || self.rem_size != rem_size {
            let offset = self.scroll.offset();
            self.scroll.set_offset(gpui_kit::point(
                offset.x,
                offset.y * (rem_size / self.rem_size),
            ));
            self.sizes = Self::sizes(year, rem_size);
            self.sized_year = year;
            self.rem_size = rem_size;
        }
        self.viewport = viewport;
        if let Some(row) = keep_visible {
            // Kit resolves Nearest against the new actual viewport. Deliberate
            // pans away from both candidate/cursor remain where the user put them.
            self.scroll
                .scroll_to_item(row as usize - 1, gpui_kit::ScrollStrategy::Nearest);
        }
    }
}

fn text(cell: &TypedCell) -> &str {
    cell.value.content().unwrap_or("")
}
const NUMBER_ERROR: &str =
    "Enter a plain number using a decimal point, without grouping separators.";
const NUMBER_FORMAT_ERROR: &str =
    "Use a plain decimal number with a dot separator, or preserve the value in a Text column.";
const NUMBER_INEXACT_ERROR: &str = "This number cannot be represented exactly without rounding. Preserve it in a Text column to keep every digit.";
const COUNTRY_FORMAT_ERROR: &str =
    "A country needs its uppercase two-letter code and name up to 160 characters, or clear both.";
const WEEK_START_ERROR: &str = "Choose a week starting on Monday.";
const LOCATION_FORMAT_ERROR: &str = "A location needs an address up to 4,000 characters, latitude and longitude, or clear all three.";
const LOCATION_COORDINATE_ERROR: &str =
    "Latitude must be between -90 and 90 and longitude between -180 and 180.";
const TIMELINE_RANGE_ERROR: &str =
    "Choose both timeline dates with the end on or after the start, or clear both dates.";
const DOC_FORMAT_ERROR: &str = "Document values require a Doc column, a title up to 240 characters and content up to 100,000 characters.";
const PEOPLE_FORMAT_ERROR: &str = "Choose valid people for this board.";
const DROPDOWN_FORMAT_ERROR: &str = "Choose valid options for this column.";
const TAGS_FORMAT_ERROR: &str = "Choose up to 250 distinct tags. Use 1–100 characters per tag without a leading #, surrounding spaces or control characters.";
const RETAINED_FAILURE: &str = "This change could not be confirmed. Your draft is retained.";
fn plain_number(value: &str) -> bool {
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    let (whole, fractional) = unsigned
        .split_once('.')
        .map_or((unsigned, None), |(a, b)| (a, Some(b)));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    digits(whole)
        && fractional.is_none_or(digits)
        && (!whole.is_empty() || fractional.is_some_and(|part| !part.is_empty()))
}
fn access_error(error: &EditError) -> bool {
    matches!(
        error,
        EditError::PermissionDenied | EditError::SessionRejected
    )
}
fn button_error_message(error: &EditError) -> &'static str {
    match error {
        EditError::ButtonAutomationRequired => {
            "Set up and enable this button’s automation in Column settings."
        }
        EditError::Transport => {
            "The server could not be reached. Retry when the connection is restored."
        }
        EditError::PermissionDenied => "You do not have access to this board.",
        EditError::SessionRejected => "Your session has expired. Sign in again.",
        EditError::Missing => "This button is no longer available.",
        _ => "We couldn't complete that request. Please try again.",
    }
}
fn button_outcome_message(outcome: ButtonOutcome) -> &'static str {
    match outcome {
        ButtonOutcome::Succeeded => "Automation ran",
        ButtonOutcome::ConditionNotMet => "Conditions were not met",
    }
}

impl TextCell {
    pub(super) fn new(
        binding: session::Session,
        actor: Uuid,
        board: Uuid,
        accepted: TypedCell,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let identity = (accepted.column_id, accepted.item_id);
        let mut cell = Self::state(binding, (actor, board), identity, Some(accepted), w, cx);
        cell.ensure_date_inputs(w, cx);
        cell.ensure_long_text(w, cx);
        cell.ensure_destination_inputs(w, cx);
        cell.ensure_country_inputs(w, cx);
        cell.ensure_location_inputs(w, cx);
        cell.ensure_timeline_inputs(w, cx);
        cell.ensure_people(w, cx);
        cell.ensure_tags(w, cx);
        cell.recover(w, cx);
        cell
    }
    fn state(
        binding: session::Session,
        (actor, board): (Uuid, Uuid),
        (column, item): (Uuid, Uuid),
        accepted: Option<TypedCell>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(w, cx).default_value(
                accepted
                    .as_ref()
                    .filter(|cell| {
                        !matches!(
                            cell.value.kind(),
                            ColumnKind::LongText
                                | ColumnKind::Rating
                                | ColumnKind::ColorPicker
                                | ColumnKind::Link
                                | ColumnKind::Email
                                | ColumnKind::Phone
                                | ColumnKind::Hour
                                | ColumnKind::Country
                                | ColumnKind::Week
                        )
                    })
                    .map_or("", text),
            )
        });
        let events = cx.subscribe_in(&input, w, |cell, _, event, w, cx| match event {
            InputEvent::Change if cell.editing => {
                if destination_kind(cell.kind) {
                    cell.change_destination_field(false, w, cx);
                } else {
                    cell.retain(w, cx);
                }
            }
            InputEvent::PressEnter { .. } => {
                if destination_kind(cell.kind) {
                    cell.commit_destination(true, w, cx);
                } else if cell.kind == ColumnKind::Date {
                    cell.apply_date(false, w, cx);
                } else if cell.kind == ColumnKind::ColorPicker {
                    cell.apply_color(false, w, cx);
                } else if cell.kind == ColumnKind::Hour {
                    cell.apply_hour(false, w, cx);
                } else if cell.kind == ColumnKind::Country {
                    cell.apply_country(false, w, cx);
                } else if cell.kind == ColumnKind::Location {
                    cell.apply_location(false, w, cx);
                } else if cell.kind == ColumnKind::Timeline {
                    cell.apply_timeline(false, w, cx);
                } else if cell.kind == ColumnKind::WorldClock {
                    cell.apply_world_clock(false, w, cx);
                } else if cell.kind == ColumnKind::Doc {
                    cell.apply_doc(false, w, cx);
                } else if cell.kind == ColumnKind::Week {
                    cell.apply_week(false, w, cx);
                } else if cell.kind != ColumnKind::LongText {
                    cell.submit(true, w, cx);
                }
                cx.stop_propagation();
            }
            InputEvent::Blur if cell.kind == ColumnKind::Email => {
                if !cell.input.read(cx).focus_handle(cx).is_focused(w) {
                    cell.native_validation = None;
                }
                cx.notify();
            }
            InputEvent::Focus | InputEvent::Blur if destination_kind(cell.kind) => cx.notify(),
            InputEvent::Blur
                if !matches!(
                    cell.kind,
                    ColumnKind::Date
                        | ColumnKind::LongText
                        | ColumnKind::ColorPicker
                        | ColumnKind::Link
                        | ColumnKind::Email
                        | ColumnKind::Phone
                        | ColumnKind::Hour
                        | ColumnKind::Country
                        | ColumnKind::Week
                        | ColumnKind::Location
                        | ColumnKind::Timeline
                        | ColumnKind::WorldClock
                        | ColumnKind::Doc
                ) =>
            {
                cell.submit(false, w, cx)
            }
            _ => (),
        });
        let input_focus = input.read(cx).focus_handle(cx);
        let owner = cx.weak_entity();
        let blur = w.on_focus_out(&input_focus, cx, move |_, w, cx| {
            let _ = owner.update(cx, |cell: &mut Self, cx| {
                if !matches!(
                    cell.kind,
                    ColumnKind::Date
                        | ColumnKind::LongText
                        | ColumnKind::ColorPicker
                        | ColumnKind::Link
                        | ColumnKind::Email
                        | ColumnKind::Phone
                        | ColumnKind::Hour
                        | ColumnKind::Country
                        | ColumnKind::Week
                        | ColumnKind::Location
                        | ColumnKind::Timeline
                        | ColumnKind::WorldClock
                        | ColumnKind::Doc
                ) {
                    cell.submit(false, w, cx);
                }
            });
        });
        Self {
            key: format!("cell:{actor}:{board}:{item}:{column}"),
            column,
            kind: accepted
                .as_ref()
                .map_or(ColumnKind::Text, |cell| cell.value.kind()),
            item,
            baseline: accepted.as_ref().map_or(0, |cell| cell.revision),
            binding,
            board,
            title: String::new(),
            name: String::new(),
            button_color: ButtonColumnSettings::default().color,
            accepted,
            input,
            long_text: None,
            long_text_height: 6.75,
            long_text_visit: 0,
            long_text_resize_start: Rc::new(std::cell::Cell::new(None)),
            scalar_apply: cx.focus_handle().tab_stop(true),
            button_focus: cx.focus_handle().tab_stop(true),
            button_dialog_focus: cx.focus_handle(),
            color_focus: cx.focus_handle().tab_stop(true),
            color_picker: None,
            color_events: None,
            time_input: None,
            country_name: None,
            country_events: Vec::new(),
            location_latitude: None,
            location_longitude: None,
            location_events: Vec::new(),
            timeline_end: None,
            timeline_events: Vec::new(),
            people_users: Vec::new(),
            people_selected: Vec::new(),
            people_search: None,
            people_loading: false,
            people_request: None,
            dropdown_labels: Vec::new(),
            dropdown_selected: Vec::new(),
            dropdown_focus: cx.focus_handle(),
            dropdown_search: None,
            dropdown_events: Vec::new(),
            tags: None,
            link_label: None,
            link_events: Vec::new(),
            link_scope: cx.focus_handle().tab_stop(false),
            link_focused: false,
            link_visit: 0,
            native_validation: None,
            phone_launch: None,
            phone_launch_id: 0,
            phone_focus: cx.focus_handle(),
            link_trigger_bounds: Rc::new(std::cell::Cell::new(gpui_kit::Bounds::default())),
            calendar: None,
            calendar_open: false,
            calendar_focus: cx.focus_handle(),
            calendar_years: None,
            time_picker: None,
            hour_picker: None,
            hour_picker_id: 0,
            hour_open_value: None,
            hour_segments: None,
            hour_visit: 0,
            time_picker_id: 0,
            time_trigger_cycle: None,
            time_text_fallback: false,
            date_events: Vec::new(),
            focus: cx.focus_handle().tab_stop(true),
            presentation: UiPresentation::default(),
            editable: false,
            blocked: false,
            editing: false,
            saving: false,
            running: false,
            button_click_id: None,
            button_outcome: None,
            button_error: None,
            reading: false,
            loaded: false,
            open_after_recovery: false,
            unreadable: false,
            failed: false,
            failed_value: None,
            unsubmitted: None,
            error: None,
            stored: None,
            wanted: None,
            storing: false,
            storage_failed: false,
            pending: None,
            request: None,
            intent_requests: Vec::new(),
            intent_generation: 0,
            intent_preview: None,
            rating_hover: 0,
            storage: None,
            _input: events,
            _blur: blur,
        }
    }
    pub(super) fn orphan(
        binding: session::Session,
        actor: Uuid,
        board: Uuid,
        stored: &session::StoredCellDraft,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut cell = Self::state(
            binding,
            (actor, board),
            (stored.column, stored.item),
            None,
            w,
            cx,
        );
        cell.finish_recovery(Ok(Some(stored.value.clone())), w, cx);
        cell
    }
    pub(super) fn stored_failure(raw: &str) -> Result<bool, ()> {
        let draft: Draft = serde_json::from_str(raw).map_err(|_| ())?;
        if draft.revision < 1 {
            return Err(());
        }
        if draft.kind == Some(ColumnKind::Checkbox)
            && (!draft.failed
                || draft.previous_failure.is_some()
                || !matches!(draft.value.as_str(), "true" | "false"))
        {
            return Err(());
        }
        if draft.kind == Some(ColumnKind::Rating)
            && (!draft.failed
                || draft.previous_failure.is_some()
                || !valid_rating_raw(&draft.value))
        {
            return Err(());
        }
        if draft.kind == Some(ColumnKind::Date)
            && (serde_json::from_str::<DateDraft>(&draft.value).is_err()
                || draft.previous_failure.as_ref().is_some_and(|failure| {
                    serde_json::from_str::<DateDraft>(&failure.value).is_err()
                }))
        {
            return Err(());
        }
        if draft.kind == Some(ColumnKind::Country)
            && (serde_json::from_str::<CountryDraft>(&draft.value).is_err()
                || draft.previous_failure.as_ref().is_some_and(|failure| {
                    serde_json::from_str::<CountryDraft>(&failure.value).is_err()
                }))
        {
            return Err(());
        }
        if draft.kind == Some(ColumnKind::Week)
            && (serde_json::from_str::<WeekDraft>(&draft.value).is_err()
                || draft.previous_failure.as_ref().is_some_and(|failure| {
                    serde_json::from_str::<WeekDraft>(&failure.value).is_err()
                }))
        {
            return Err(());
        }
        if draft.kind == Some(ColumnKind::Location)
            && (serde_json::from_str::<LocationDraft>(&draft.value).is_err()
                || draft.previous_failure.as_ref().is_some_and(|failure| {
                    serde_json::from_str::<LocationDraft>(&failure.value).is_err()
                }))
        {
            return Err(());
        }
        if draft.kind == Some(ColumnKind::Timeline)
            && (serde_json::from_str::<TimelineDraft>(&draft.value).is_err()
                || draft.previous_failure.as_ref().is_some_and(|failure| {
                    serde_json::from_str::<TimelineDraft>(&failure.value).is_err()
                }))
        {
            return Err(());
        }
        if draft.kind == Some(ColumnKind::Doc)
            && (serde_json::from_str::<DocDraft>(&draft.value).is_err()
                || draft.previous_failure.as_ref().is_some_and(|failure| {
                    serde_json::from_str::<DocDraft>(&failure.value).is_err()
                }))
        {
            return Err(());
        }
        if draft.kind == Some(ColumnKind::People)
            && (serde_json::from_str::<PeopleDraft>(&draft.value).is_err()
                || draft.previous_failure.as_ref().is_some_and(|failure| {
                    serde_json::from_str::<PeopleDraft>(&failure.value).is_err()
                }))
        {
            return Err(());
        }
        if draft.kind == Some(ColumnKind::Tags)
            && (serde_json::from_str::<TagsDraft>(&draft.value).is_err()
                || draft.previous_failure.as_ref().is_some_and(|failure| {
                    serde_json::from_str::<TagsDraft>(&failure.value).is_err()
                }))
        {
            return Err(());
        }
        if draft.kind.is_some_and(destination_kind)
            && (serde_json::from_str::<DestinationDraft>(&draft.value).is_err()
                || draft
                    .previous_failure
                    .as_ref()
                    .is_some_and(|f| serde_json::from_str::<DestinationDraft>(&f.value).is_err()))
        {
            return Err(());
        }
        Ok(draft.failed || draft.previous_failure.is_some())
    }
    fn accepted_text(&self) -> &str {
        self.accepted.as_ref().map_or("", text)
    }
    pub(super) fn accepted_date(&self) -> Option<&DateValue> {
        self.accepted.as_ref().and_then(|cell| match &cell.value {
            CellValue::Date(value) => value.as_ref(),
            _ => None,
        })
    }
    pub(super) fn accepted_week(&self) -> Option<&str> {
        self.accepted.as_ref().and_then(|cell| match &cell.value {
            CellValue::Week(value) => value.as_deref(),
            _ => None,
        })
    }
    fn accepted_raw(&self) -> String {
        if destination_kind(self.kind) {
            destination_raw(self.accepted.as_ref().map(|cell| &cell.value))
        } else if self.kind == ColumnKind::Country {
            country_raw(self.accepted.as_ref().map(|cell| &cell.value))
        } else if self.kind == ColumnKind::Week {
            week_raw(self.accepted.as_ref().map(|cell| &cell.value))
        } else if self.kind == ColumnKind::Location {
            location_raw(self.accepted.as_ref().map(|cell| &cell.value))
        } else if self.kind == ColumnKind::Timeline {
            timeline_raw(self.accepted.as_ref().map(|cell| &cell.value))
        } else if self.kind == ColumnKind::Doc {
            doc_raw(self.accepted.as_ref().map(|cell| &cell.value))
        } else if self.kind == ColumnKind::People {
            people_raw(self.accepted.as_ref().map(|cell| &cell.value))
        } else if self.kind == ColumnKind::Dropdown {
            dropdown_raw(self.accepted.as_ref().map(|cell| &cell.value))
        } else if self.kind == ColumnKind::Tags {
            tags_raw(self.accepted.as_ref().map(|cell| &cell.value))
        } else if self.kind == ColumnKind::Date {
            let value = self.accepted_date();
            serde_json::to_string(&DateDraft {
                date: value.map_or_else(String::new, |value| date_input(&value.date)),
                time: value
                    .and_then(|value| value.time.clone())
                    .unwrap_or_default(),
            })
            .unwrap()
        } else {
            self.accepted_text().into()
        }
    }
    fn current_raw(&self, cx: &App) -> String {
        if matches!(
            self.kind,
            ColumnKind::ColorPicker | ColumnKind::Link | ColumnKind::Email | ColumnKind::Phone
        ) {
            self.unsubmitted
                .as_ref()
                .map_or_else(|| self.accepted_raw(), |draft| draft.value.clone())
        } else if self.kind == ColumnKind::Rating {
            self.intent_preview
                .as_ref()
                .map_or_else(
                    || self.accepted_text(),
                    |value| value.content().unwrap_or(""),
                )
                .to_owned()
        } else if self.kind == ColumnKind::LongText {
            self.long_text.as_ref().map_or_else(
                || self.accepted_raw(),
                |state| state.read(cx).value().to_string(),
            )
        } else if self.kind == ColumnKind::Country {
            serde_json::to_string(&CountryDraft {
                code: self.input.read(cx).value().to_string(),
                name: self
                    .country_name
                    .as_ref()
                    .map_or_else(String::new, |input| input.read(cx).value().to_string()),
            })
            .unwrap()
        } else if self.kind == ColumnKind::Date {
            serde_json::to_string(&DateDraft {
                date: self.input.read(cx).value().to_string(),
                time: self
                    .time_input
                    .as_ref()
                    .map_or_else(String::new, |input| input.read(cx).value().to_string()),
            })
            .unwrap()
        } else if self.kind == ColumnKind::Week {
            serde_json::to_string(&WeekDraft {
                week: self.input.read(cx).value().to_string(),
            })
            .unwrap()
        } else if self.kind == ColumnKind::Location {
            serde_json::to_string(&LocationDraft {
                address: self.input.read(cx).value().to_string(),
                latitude: self
                    .location_latitude
                    .as_ref()
                    .map_or_else(String::new, |input| input.read(cx).value().to_string()),
                longitude: self
                    .location_longitude
                    .as_ref()
                    .map_or_else(String::new, |input| input.read(cx).value().to_string()),
            })
            .unwrap()
        } else if self.kind == ColumnKind::Timeline {
            serde_json::to_string(&TimelineDraft {
                start: self.input.read(cx).value().to_string(),
                end: self
                    .timeline_end
                    .as_ref()
                    .map_or_else(String::new, |input| input.read(cx).value().to_string()),
            })
            .unwrap()
        } else if self.kind == ColumnKind::Doc {
            serde_json::to_string(&DocDraft {
                title: self.input.read(cx).value().to_string(),
                content: self
                    .long_text
                    .as_ref()
                    .map_or_else(String::new, |state| state.read(cx).value().to_string()),
            })
            .unwrap()
        } else if self.kind == ColumnKind::People {
            serde_json::to_string(&PeopleDraft {
                people: self.people_selected.iter().map(Uuid::to_string).collect(),
            })
            .unwrap()
        } else if self.kind == ColumnKind::Dropdown {
            serde_json::to_string(&DropdownDraft {
                label_ids: self.dropdown_selected.clone(),
            })
            .unwrap()
        } else if self.kind == ColumnKind::Tags {
            self.tags.as_ref().map_or_else(
                || self.accepted_raw(),
                |tags| {
                    serde_json::to_string(&TagsDraft {
                        tags: tags.selected.clone(),
                        search: tags.search.read(cx).value().to_string(),
                    })
                    .unwrap()
                },
            )
        } else {
            self.input.read(cx).value().to_string()
        }
    }
    fn ensure_long_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.kind, ColumnKind::LongText | ColumnKind::Doc) || self.long_text.is_some()
        {
            return;
        }
        let value = if self.kind == ColumnKind::Doc {
            self.unsubmitted
                .as_ref()
                .and_then(|draft| serde_json::from_str::<DocDraft>(&draft.value).ok())
                .unwrap_or_else(|| doc_pair(self.accepted.as_ref().map(|cell| &cell.value)))
                .content
        } else {
            self.unsubmitted
                .as_ref()
                .map_or_else(|| self.accepted_raw(), |draft| draft.value.clone())
        };
        let state = cx.new(|cx| {
            TextareaState::new(w, cx)
                // The frame supplies the initial six rows and resizable height.
                // Zero intrinsic rows let Kit's real viewport shrink below one line.
                .auto_grow(0, 0)
                .default_value(value)
        });
        self.date_events
            .push(cx.subscribe_in(&state, w, |cell, _, event, w, cx| {
                if matches!(event, InputEvent::Change) && cell.editing {
                    cell.retain(w, cx);
                }
            }));
        self.long_text = Some(state);
    }
    fn ensure_destination_inputs(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !destination_kind(self.kind) || self.link_label.is_some() {
            return;
        }
        let is_link = self.kind == ColumnKind::Link;
        let is_phone = self.kind == ColumnKind::Phone;
        self.input.update(cx, |input, cx| {
            input.set_validator(
                move |raw, _| !is_link || raw.encode_utf16().count() <= 8192,
                cx,
            )
        });
        let label = cx.new(|cx| {
            InputState::new(w, cx).validate(move |raw, _| {
                (!is_link && !is_phone)
                    || raw.encode_utf16().count() <= if is_phone { 2 } else { 1000 }
            })
        });
        self.link_events.push(
            cx.subscribe_in(&label, w, |cell, _, event, w, cx| match event {
                InputEvent::Change if cell.editing => cell.change_destination_field(true, w, cx),
                InputEvent::PressEnter { .. } => {
                    cell.commit_destination(true, w, cx);
                    cx.stop_propagation();
                }
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
                _ => {}
            }),
        );
        let owner = cx.weak_entity();
        self.link_events
            .push(w.on_focus_in(&self.link_scope, cx, move |w, cx| {
                let _ = owner.update(cx, |cell, cx| {
                    let focused = cell.link_scope.contains_focused(w, cx);
                    if cell.link_focused != focused {
                        cell.link_focused = focused;
                        cx.notify();
                    }
                });
            }));
        let owner = cx.weak_entity();
        self.link_events
            .push(w.on_focus_out(&self.link_scope, cx, move |_, w, cx| {
                let _ = owner.update(cx, |cell, cx| {
                    let focused = cell.link_scope.contains_focused(w, cx);
                    if cell.link_focused != focused {
                        cell.link_focused = focused;
                        cx.notify();
                    }
                });
            }));
        self.link_label = Some(label);
    }
    fn ensure_country_inputs(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Country || self.country_name.is_some() {
            return;
        }
        self.input.update(cx, |input, cx| {
            input.set_validator(move |raw, _| raw.encode_utf16().count() <= 2, cx)
        });
        let name = cx.new(|cx| {
            InputState::new(w, cx).validate(move |raw, _| raw.encode_utf16().count() <= 160)
        });
        self.country_events.push(
            cx.subscribe_in(&name, w, |cell, _, event, w, cx| match event {
                InputEvent::Change if cell.editing => cell.retain(w, cx),
                InputEvent::PressEnter { .. } => {
                    cell.apply_country(false, w, cx);
                    cx.stop_propagation();
                }
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
                _ => {}
            }),
        );
        self.country_name = Some(name);
    }
    fn ensure_location_inputs(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Location || self.location_latitude.is_some() {
            return;
        }
        self.input.update(cx, |input, cx| {
            input.set_validator(move |raw, _| raw.encode_utf16().count() <= 4_000, cx)
        });
        let latitude = cx.new(|cx| InputState::new(w, cx));
        let longitude = cx.new(|cx| InputState::new(w, cx));
        for input in [&latitude, &longitude] {
            self.location_events
                .push(
                    cx.subscribe_in(input, w, move |cell, _, event, w, cx| match event {
                        InputEvent::Change if cell.editing => cell.retain(w, cx),
                        InputEvent::PressEnter { .. } => {
                            cell.apply_location(false, w, cx);
                            cx.stop_propagation();
                        }
                        InputEvent::Focus | InputEvent::Blur => cx.notify(),
                        _ => {}
                    }),
                );
        }
        self.location_latitude = Some(latitude);
        self.location_longitude = Some(longitude);
    }
    fn ensure_timeline_inputs(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Timeline || self.timeline_end.is_some() {
            return;
        }
        let end = cx.new(|cx| InputState::new(w, cx));
        self.timeline_events.push(
            cx.subscribe_in(&end, w, |cell, _, event, w, cx| match event {
                InputEvent::Change if cell.editing => cell.retain(w, cx),
                InputEvent::PressEnter { .. } => {
                    cell.apply_timeline(false, w, cx);
                    cx.stop_propagation();
                }
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
                _ => {}
            }),
        );
        self.timeline_end = Some(end);
    }
    fn ensure_people(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::People {
            return;
        }
        if self.people_search.is_none() {
            self.people_search =
                Some(cx.new(|cx| InputState::new(w, cx).placeholder("Search people")));
        }
        if self.people_users.is_empty() && !self.people_loading {
            self.people_loading = true;
            let binding = self.binding.clone();
            let executor = cx.background_executor().clone();
            self.people_request = Some(cx.spawn_in(w, async move |cell, cx| {
                let result = session::list_users(&binding, "", &executor).await;
                let _ = cell.update(cx, |cell, cx| {
                    cell.people_loading = false;
                    if let Ok(users) = result {
                        cell.people_users = users;
                    }
                    cx.notify();
                });
            }));
        }
    }
    fn ensure_dropdown(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Dropdown || self.dropdown_search.is_some() {
            return;
        }
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search options"));
        self.dropdown_events
            .push(cx.subscribe_in(&search, w, |_cell, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }));
        self.dropdown_search = Some(search);
    }
    fn ensure_tags(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Tags || self.tags.is_some() {
            return;
        }
        let search = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Find or create a tag")
                .validate(|raw, _| raw.encode_utf16().count() <= 100)
        });
        let events = cx.subscribe_in(&search, w, |cell, _, event, w, cx| {
            if cell.kind != ColumnKind::Tags || !cell.editing {
                return;
            }
            match event {
                InputEvent::Change => {
                    cell.retain(w, cx);
                    cell.load_tags(w, cx);
                }
                InputEvent::PressEnter { .. } => {
                    cell.add_pending_tag(w, cx);
                    cx.stop_propagation();
                }
                _ => (),
            }
        });
        self.tags = Some(TagsEditor {
            selected: Vec::new(),
            search,
            suggestions: Vec::new(),
            query: None,
            generation: 0,
            loading: false,
            error: None,
            request: None,
            _events: events,
        });
    }
    fn load_tags(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing || self.kind != ColumnKind::Tags {
            return;
        }
        let Some(tags) = self.tags.as_mut() else {
            return;
        };
        let query = tag_term(&tags.search.read(cx).value()).to_owned();
        // Input events are delivered after their entity update. Several queued
        // edits can already share the same final term; whitespace/# changes
        // also leave the source query unchanged. Neither invalidates results.
        if tags.query.as_deref() == Some(&query) {
            return;
        }
        tags.query = Some(query.clone());
        tags.generation += 1;
        let generation = tags.generation;
        tags.suggestions.clear();
        tags.error = None;
        tags.loading = true;
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        tags.request = Some(cx.spawn_in(w, async move |cell, cx| {
            executor.timer(Duration::from_millis(120)).await;
            let result = session::list_tags(&binding, board, &query, &executor).await;
            let _ = cell.update(cx, |cell, cx| {
                cell.finish_tags(generation, &query, result, cx);
            });
        }));
        cx.notify();
    }
    fn finish_tags(
        &mut self,
        generation: u64,
        query: &str,
        result: Result<Vec<String>, EditError>,
        cx: &mut Context<Self>,
    ) {
        let Some(tags) = self.tags.as_mut() else {
            return;
        };
        if !self.editing
            || self.kind != ColumnKind::Tags
            || tags.generation != generation
            || tags.query.as_deref() != Some(query)
            || tag_term(&tags.search.read(cx).value()) != query
        {
            return;
        }
        tags.loading = false;
        match result {
            Ok(suggestions) => {
                tags.suggestions = suggestions;
                tags.error = None;
            }
            Err(error) => {
                tags.suggestions.clear();
                tags.error = Some(match error {
                    EditError::Transport => "The server could not be reached. Retry when the connection is restored.",
                    EditError::PermissionDenied => "You do not have access to this board.",
                    EditError::SessionRejected => "Your session has expired. Sign in again.",
                    EditError::Missing => "This board is unavailable.",
                    _ => "We couldn't complete that request. Please try again.",
                }.into());
                if access_error(&error) {
                    cx.emit(TextEvent::AccessLost(error));
                }
            }
        }
        cx.notify();
    }
    fn stop_tags(&mut self) {
        if let Some(tags) = &mut self.tags {
            tags.generation += 1;
            tags.query = None;
            tags.request = None;
            tags.loading = false;
        }
    }
    fn add_pending_tag(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tags) = &self.tags else {
            return;
        };
        let term = tag_term(&tags.search.read(cx).value()).to_owned();
        if term.is_empty() {
            return;
        }
        let chosen = tags.matching(&term).unwrap_or(&term).to_owned();
        self.add_tag(chosen, w, cx);
    }
    fn add_tag(&mut self, tag: String, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing || !self.editable || self.blocked || tag.is_empty() {
            return;
        }
        let Some(tags) = &mut self.tags else {
            return;
        };
        if !tags.selected.iter().any(|selected| tag_eq(selected, &tag)) {
            tags.selected.push(tag);
        }
        tags.search.update(cx, |input, cx| {
            input.set_value("", w, cx);
            input.focus(w, cx);
        });
        self.retain(w, cx);
        self.load_tags(w, cx);
    }
    fn remove_tag(&mut self, tag: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing || !self.editable || self.blocked {
            return;
        }
        if let Some(tags) = &mut self.tags {
            tags.selected.retain(|selected| selected != tag);
        }
        self.retain(w, cx);
    }
    fn apply_tags(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Tags
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
        {
            return;
        }
        self.add_pending_tag(w, cx);
        let raw = self.current_raw(cx);
        let value = match self.scalar_value(&raw) {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        self.editing = false;
        self.stop_tags();
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|value| self.scalar_matches(&raw, value))
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn change_destination_field(&mut self, label: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !destination_kind(self.kind) || !self.editing || !self.editable || self.blocked {
            return;
        }
        let Ok(mut pair) = serde_json::from_str::<DestinationDraft>(&self.current_raw(cx)) else {
            return;
        };
        if label {
            pair.label = self
                .link_label
                .as_ref()
                .unwrap()
                .read(cx)
                .value()
                .to_string();
        } else {
            let shown = self.input.read(cx).value().to_string();
            pair.url = if self.kind == ColumnKind::Email {
                email_from_input(&shown)
            } else {
                shown.clone()
            };
            if self.kind == ColumnKind::Email {
                let sanitized = email_sanitize(&shown);
                if sanitized != shown {
                    self.input
                        .update(cx, |input, cx| input.set_value(sanitized, w, cx));
                }
            }
        }
        self.native_validation = None;
        self.unsubmitted = Some(RetainedValue {
            value: serde_json::to_string(&pair).unwrap(),
            revision: self.baseline,
            reason: None,
        });
        self.retain(w, cx);
        cx.notify();
    }
    fn commit_destination(
        &mut self,
        return_focus: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !destination_kind(self.kind) || !self.editing {
            return true;
        }
        if !self.editable || self.blocked || self.accepted.is_none() {
            return false;
        }
        let Ok(mut pair) = serde_json::from_str::<DestinationDraft>(&self.current_raw(cx)) else {
            return false;
        };
        if self.kind == ColumnKind::Email
            && let Some(message) = email_validation(&email_sanitize(&pair.url))
        {
            self.native_validation = Some(message);
            self.input.update(cx, |input, cx| input.focus(w, cx));
            cx.notify();
            return false;
        }
        if self.kind == ColumnKind::Phone {
            pair.label = ecma_trim(&pair.label).to_uppercase();
        }
        if ecma_trim(&pair.url).is_empty() {
            if self.kind != ColumnKind::Phone
                && !pair.label.is_empty()
                && self
                    .intent_preview
                    .as_ref()
                    .or(self.accepted.as_ref().map(|cell| &cell.value))
                    .is_none_or(|value| destination_pair(Some(value)).url.is_empty())
            {
                self.error = Some("Enter a destination for this display text.".into());
                cx.notify();
                return false;
            }
            pair.label.clear();
        }
        let raw = serde_json::to_string(&pair).unwrap();
        let value = self.scalar_value(&raw).unwrap();
        let same = self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|value| self.scalar_matches(&raw, value));
        self.editing = false;
        self.link_visit += 1;
        self.error = None;
        self.native_validation = None;
        if same {
            self.unsubmitted = None;
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        if return_focus {
            self.focus.focus(w, cx);
        }
        cx.notify();
        true
    }
    fn ensure_date_inputs(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Date || self.time_input.is_some() {
            return;
        }
        self.input
            .update(cx, |input, cx| input.set_placeholder("mm/dd/yyyy", w, cx));
        let time = cx.new(|cx| InputState::new(w, cx).placeholder("hh:mm:ss"));
        self.date_events.push(
            cx.subscribe_in(&time, w, |cell, _, event, w, cx| match event {
                InputEvent::Change if cell.editing => cell.retain(w, cx),
                InputEvent::PressEnter { .. } => {
                    cell.apply_date(false, w, cx);
                    cx.stop_propagation();
                }
                _ => (),
            }),
        );
        let calendar = cx.new(|cx| CalendarState::new(w, cx).year_range((1, 10000)));
        self.date_events
            .push(cx.subscribe_in(&calendar, w, |cell, _, event, w, cx| {
                let CalendarEvent::Selected(date) = event;
                if cell.presentation.is_touch() {
                    // A day press changes only CalendarState's candidate.
                    cx.notify();
                    return;
                }
                if let Date::Single(Some(date)) = date {
                    cell.input.update(cx, |input, cx| {
                        input.set_value(date_input(&date.to_string()), w, cx)
                    });
                    cell.calendar_open = false;
                    cell.retain(w, cx);
                }
            }));
        self.time_input = Some(time);
        self.calendar = Some(calendar);
    }
    fn refresh_date_calendar(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.calendar.as_ref().unwrap().update(cx, |calendar, cx| {
            let focus = calendar.focus_handle.clone();
            let previous = calendar.date();
            let view = calendar.view();
            let mut refreshed = CalendarState::new(w, cx).year_range((1, 10000));
            refreshed.focus_handle = focus;
            refreshed.set_date(previous, w, cx);
            refreshed.set_view(view);
            *calendar = refreshed;
        });
    }
    fn open_date_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing || !self.editable || self.blocked {
            return;
        }
        self.ensure_date_inputs(w, cx);
        self.refresh_date_calendar(w, cx);
        let raw = date_key(&self.input.read(cx).value()).and_then(|value| value.parse().ok());
        self.calendar.as_ref().unwrap().update(cx, |calendar, cx| {
            let candidate = raw.unwrap_or_else(|| calendar.today());
            calendar.set_date(Date::Single(Some(candidate)), w, cx);
            calendar.set_view(CalendarView::Day);
            calendar.set_year_range((1, 10000), cx);
        });
        self.calendar_open = true;
        self.calendar_focus.focus(w, cx);
        cx.notify();
    }
    fn begin_hour_segments(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.hour_visit += 1;
        let visit = self.hour_visit;
        let cycle = self
            .time_trigger_cycle
            .unwrap_or(self.binding.user_presentation().time_format);
        let parts = hour_parts(&self.current_raw(cx));
        let values = if let Some((hour, minute)) = parts {
            let mut values = vec![
                format!(
                    "{:02}",
                    if cycle == UserTimeFormat::TwelveHour {
                        (hour + 11) % 12 + 1
                    } else {
                        hour
                    }
                ),
                format!("{minute:02}"),
            ];
            if cycle == UserTimeFormat::TwelveHour {
                values.push(if hour < 12 { "AM" } else { "PM" }.into());
            }
            values
        } else {
            vec![
                String::new();
                if cycle == UserTimeFormat::TwelveHour {
                    3
                } else {
                    2
                }
            ]
        };
        let mut segments = HourSegments {
            visit,
            cycle,
            inputs: Vec::new(),
            prefix: [String::new(), String::new()],
            _events: Vec::new(),
        };
        for (part, value) in values.into_iter().enumerate() {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(value)
                    .placeholder("--")
                    .validate(move |raw, _| {
                        if part == 2 {
                            raw.is_empty()
                                || ["am", "pm"]
                                    .iter()
                                    .any(|period| period.starts_with(&raw.to_ascii_lowercase()))
                        } else {
                            raw.len() <= 2 && raw.bytes().all(|b| b.is_ascii_digit())
                        }
                    })
            });
            let current = input.clone();
            segments
                ._events
                .push(cx.subscribe_in(&input, w, move |cell, _, event, w, cx| {
                    if !cell
                        .hour_segments
                        .as_ref()
                        .is_some_and(|s| s.visit == visit)
                    {
                        return;
                    }
                    match event {
                        InputEvent::Change => cell.change_hour_segment(visit, part, w, cx),
                        InputEvent::Focus => {
                            if part < 2 {
                                cell.hour_segments.as_mut().unwrap().prefix[part].clear();
                            }
                            current.update(cx, |input, cx| input.select_all(w, cx));
                        }
                        InputEvent::Blur => {
                            cell.commit_hour_segment_prefix(visit, part, w, cx);
                            if cell.hour_segments.as_ref().is_some_and(|s| {
                                !s.inputs
                                    .iter()
                                    .any(|input| input.read(cx).focus_handle(cx).is_focused(w))
                            }) {
                                cell.native_validation = None;
                                cx.notify();
                            }
                        }
                        InputEvent::PressEnter { .. } => {
                            cell.apply_hour(false, w, cx);
                            cx.stop_propagation();
                        }
                    }
                }));
            segments.inputs.push(input);
        }
        self.hour_segments = Some(segments);
        self.native_validation = None;
    }
    fn hour_segments_raw(&self, cx: &App) -> Option<String> {
        let segments = self.hour_segments.as_ref()?;
        let values: Vec<_> = segments
            .inputs
            .iter()
            .map(|input| input.read(cx).value().to_string())
            .collect();
        if values.iter().all(String::is_empty) {
            return Some(String::new());
        }
        let hour = values[0].parse::<u8>().ok()?;
        let minute = values[1].parse::<u8>().ok()?.min(59);
        let hour = if segments.cycle == UserTimeFormat::TwelveHour {
            if hour == 0 {
                return None;
            }
            let hour = (hour.min(24) + 11) % 12 + 1;
            match values[2].to_ascii_uppercase().as_str() {
                "AM" => hour % 12,
                "PM" => hour % 12 + 12,
                _ => return None,
            }
        } else {
            hour.min(23)
        };
        Some(format!("{hour:02}:{minute:02}"))
    }
    fn change_hour_segment(
        &mut self,
        visit: u64,
        part: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.kind != ColumnKind::Hour || !self.editing || !self.editable || self.blocked {
            return;
        }
        let Some(segments) = self.hour_segments.as_mut().filter(|s| s.visit == visit) else {
            return;
        };
        let mut advance = false;
        if part == 2 {
            let input = segments.inputs[part].clone();
            let value = input.read(cx).value().to_ascii_lowercase();
            if value.starts_with('a') || value.starts_with('p') {
                input.update(cx, |input, cx| {
                    input.set_value(if value.starts_with('a') { "AM" } else { "PM" }, w, cx);
                    input.select_all(w, cx);
                });
            }
        } else {
            let input = segments.inputs[part].clone();
            let incoming = input.read(cx).value().to_string();
            if incoming.is_empty() {
                segments.prefix[part].clear();
            } else {
                if incoming.len() > 1 {
                    segments.prefix[part] = incoming;
                } else {
                    if segments.prefix[part].len() >= 2 {
                        segments.prefix[part].remove(0);
                    }
                    segments.prefix[part].push_str(&incoming);
                }
                if let Ok(value) = segments.prefix[part].parse::<u8>() {
                    if part == 0 && segments.cycle == UserTimeFormat::TwelveHour && value > 12 {
                        segments.inputs[2].update(cx, |input, cx| input.set_value("PM", w, cx));
                    }
                    input.update(cx, |input, cx| {
                        input.set_value(format!("{value:02}"), w, cx);
                        input.select_all(w, cx);
                    });
                    let max = if part == 1 {
                        59
                    } else if segments.cycle == UserTimeFormat::TwelveHour {
                        12
                    } else {
                        23
                    };
                    advance = segments.prefix[part].len() >= 2 || u16::from(value) * 10 > max;
                }
            }
        }
        let raw = self.hour_segments_raw(cx).unwrap_or_default();
        self.input
            .update(cx, |input, cx| input.set_value(raw, w, cx));
        self.native_validation = None;
        self.retain(w, cx);
        cx.notify();
        if advance {
            if let Some(next) = self
                .hour_segments
                .as_ref()
                .and_then(|s| s.inputs.get(part + 1))
                .cloned()
            {
                next.update(cx, |input, cx| {
                    input.focus(w, cx);
                    input.select_all(w, cx);
                });
            }
        }
    }
    fn commit_hour_segment_prefix(
        &mut self,
        visit: u64,
        part: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if part > 1 || !self.editing || !self.editable || self.blocked {
            return;
        }
        let Some(segments) = self.hour_segments.as_mut().filter(|s| s.visit == visit) else {
            return;
        };
        let prefix = std::mem::take(&mut segments.prefix[part]);
        let Ok(value) = prefix.parse::<u8>() else {
            return;
        };
        let value = if part == 1 {
            value.min(59)
        } else if segments.cycle == UserTimeFormat::TwelveHour {
            (value.min(24) + 11) % 12 + 1
        } else {
            value.min(23)
        };
        segments.inputs[part].update(cx, |input, cx| {
            input.set_value(format!("{value:02}"), w, cx)
        });
        let raw = self.hour_segments_raw(cx).unwrap_or_default();
        if raw != self.current_raw(cx) {
            self.input
                .update(cx, |input, cx| input.set_value(raw, w, cx));
            self.native_validation = None;
            self.retain(w, cx);
        }
        cx.notify();
    }
    fn step_hour_segment(
        &mut self,
        visit: u64,
        part: usize,
        delta: i32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(segments) = self.hour_segments.as_ref().filter(|s| s.visit == visit) else {
            return;
        };
        if !self.editing || !self.editable || self.blocked {
            return;
        }
        let input = segments.inputs[part].clone();
        let (min, max, current) = if part == 2 {
            (
                0,
                1,
                match input.read(cx).value().to_ascii_uppercase().as_str() {
                    "AM" => Some(0),
                    "PM" => Some(1),
                    _ => None,
                },
            )
        } else {
            let (min, max) = if part == 1 {
                (0, 59)
            } else if segments.cycle == UserTimeFormat::TwelveHour {
                (1, 12)
            } else {
                (0, 23)
            };
            let value = input
                .read(cx)
                .value()
                .parse::<i32>()
                .ok()
                .and_then(|value| {
                    if part == 0 && segments.cycle == UserTimeFormat::TwelveHour {
                        (value > 0).then_some((value.min(24) + 11) % 12 + 1)
                    } else {
                        Some(value.min(max))
                    }
                });
            (min, max, value)
        };
        if part < 2 {
            self.hour_segments.as_mut().unwrap().prefix[part].clear();
        }
        if part == 0
            && self.hour_segments.as_ref().unwrap().cycle == UserTimeFormat::TwelveHour
            && (current == Some(11) && delta > 0 || current == Some(12) && delta < 0)
        {
            let period = self.hour_segments.as_ref().unwrap().inputs[2].clone();
            let old = period.read(cx).value().to_ascii_uppercase();
            period.update(cx, |input, cx| {
                input.set_value(
                    match old.as_str() {
                        "AM" => "PM",
                        "PM" => "AM",
                        _ => {
                            if delta > 0 {
                                "AM"
                            } else {
                                "PM"
                            }
                        }
                    },
                    w,
                    cx,
                )
            });
        }
        let next = current.map_or(if delta > 0 { min } else { max }, |current| {
            (current + delta - min).rem_euclid(max - min + 1) + min
        });
        input.update(cx, |input, cx| {
            input.set_value(
                if part == 2 {
                    if next == 0 { "AM".into() } else { "PM".into() }
                } else {
                    format!("{next:02}")
                },
                w,
                cx,
            );
            input.select_all(w, cx);
        });
        let raw = self.hour_segments_raw(cx).unwrap_or_default();
        self.input
            .update(cx, |input, cx| input.set_value(raw, w, cx));
        self.native_validation = None;
        self.retain(w, cx);
        cx.notify();
    }
    fn open_hour_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Hour
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
            || self.hour_picker.is_some()
        {
            return;
        }
        let clock = self.binding.local_clock();
        let Some((hour, minute)) =
            hour_parts(&self.current_raw(cx)).or_else(|| clock.map(|(h, m, _)| (h, m)))
        else {
            self.time_text_fallback = true;
            let input = self
                .hour_segments
                .as_ref()
                .and_then(|s| s.inputs.first())
                .cloned()
                .unwrap_or_else(|| self.input.clone());
            input.update(cx, |input, cx| {
                input.focus(w, cx);
                input.select_all(w, cx);
            });
            cx.notify();
            return;
        };
        let cycle = clock
            .map(|(_, _, cycle)| cycle)
            .unwrap_or(self.binding.user_presentation().time_format);
        self.time_trigger_cycle = Some(cycle);
        self.hour_picker_id += 1;
        let id = self.hour_picker_id;
        let candidate = cx.new(|cx| {
            let mut state = TimeFieldState::new(w, cx)
                .precision(TimePrecision::Minute)
                .hour_cycle(if cycle == UserTimeFormat::TwelveHour {
                    HourCycle::H12
                } else {
                    HourCycle::H23
                });
            state.set_time(format!("{hour:02}:{minute:02}:00").parse().unwrap(), w, cx);
            state
        });
        let hints = [
            if cycle == UserTimeFormat::TwelveHour {
                ((hour + 11) % 12 + 1).to_string()
            } else {
                hour.to_string()
            },
            format!("{minute:02}"),
        ];
        let mut picker = HourChooser {
            id,
            opening_raw: hour_parts(&self.current_raw(cx))
                .map_or_else(String::new, |_| self.current_raw(cx)),
            opening_time: (hour, minute),
            columns: Vec::new(),
            active_column: 0,
            candidate,
            cycle,
            minute_view: false,
            keyboard: false,
            typed: false,
            hints: hints.clone(),
            period_open: false,
            inputs: Vec::new(),
            focus: cx.focus_handle(),
            error: false,
            drag_start: None,
            _events: Vec::new(),
        };
        if !self.presentation.is_touch() {
            for row in [
                if cycle == UserTimeFormat::TwelveHour {
                    usize::from((hour + 11) % 12)
                } else {
                    usize::from(hour)
                },
                usize::from(minute),
                usize::from(hour / 12),
            ]
            .into_iter()
            .take(if cycle == UserTimeFormat::TwelveHour {
                3
            } else {
                2
            }) {
                let scroll = VirtualListScrollHandle::new();
                scroll.scroll_to_item(row, gpui_kit::ScrollStrategy::Center);
                picker.columns.push(scroll);
            }
        }
        for (part, hint) in hints.into_iter().enumerate() {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(hint)
                    .validate(|raw, _| raw.len() <= 2 && raw.bytes().all(|b| b.is_ascii_digit()))
            });
            picker._events.push(cx.subscribe_in(
                &input,
                w,
                move |cell, _, event, w, cx| match event {
                    InputEvent::Change => {
                        cell.change_hour_input(id, part, w, cx);
                    }
                    InputEvent::PressEnter { .. } => {
                        if cell.hour_picker.as_ref().is_some_and(|p| p.id == id) {
                            cell.set_hour_picker(false, w, cx);
                        }
                        cx.stop_propagation();
                    }
                    _ => {}
                },
            ));
            picker.inputs.push(input);
        }
        picker.focus.focus(w, cx);
        self.hour_picker = Some(picker);
        cx.notify();
    }
    fn close_hour_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hour_picker.take().is_some() {
            if !self.presentation.is_touch() {
                if let Some(input) = self.hour_segments.as_ref().and_then(|s| s.inputs.first()) {
                    input.update(cx, |input, cx| {
                        input.focus(w, cx);
                        input.select_all(w, cx);
                    });
                }
            } else {
                self.color_focus.focus(w, cx);
            }
            cx.notify();
        }
    }
    fn choose_hour_value(
        &mut self,
        id: u64,
        part: usize,
        value: u8,
        advance: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing || !self.editable || self.blocked {
            return;
        }
        let Some(picker) = self.hour_picker.as_mut().filter(|p| p.id == id) else {
            return;
        };
        let old = picker.candidate.read(cx).time();
        let mut hour = old.hour() as u8;
        let mut minute = old.minute() as u8;
        match part {
            0 if picker.cycle == UserTimeFormat::TwelveHour => hour = value % 12 + hour / 12 * 12,
            0 => hour = value.min(23),
            1 => minute = value.min(59),
            _ => hour = hour % 12 + value.min(1) * 12,
        }
        picker.candidate.update(cx, |state, cx| {
            state.set_time(format!("{hour:02}:{minute:02}:00").parse().unwrap(), w, cx)
        });
        if advance && part == 0 {
            picker.minute_view = true;
        }
        if !self.presentation.is_touch() {
            self.commit_hour_candidate(w, cx);
        }
        cx.notify();
    }
    fn write_hour_raw(&mut self, raw: String, w: &mut Window, cx: &mut Context<Self>) {
        let changed = raw != self.current_raw(cx);
        self.input
            .update(cx, |input, cx| input.set_value(raw.clone(), w, cx));
        if let Some(s) = &mut self.hour_segments {
            let parts = hour_parts(&raw);
            s.prefix = [String::new(), String::new()];
            for (part, input) in s.inputs.iter().enumerate() {
                let value = parts.map_or_else(String::new, |(hour, minute)| match part {
                    0 => format!(
                        "{:02}",
                        if s.cycle == UserTimeFormat::TwelveHour {
                            (hour + 11) % 12 + 1
                        } else {
                            hour
                        }
                    ),
                    1 => format!("{minute:02}"),
                    _ => {
                        if hour < 12 {
                            "AM".into()
                        } else {
                            "PM".into()
                        }
                    }
                });
                input.update(cx, |input, cx| input.set_value(value, w, cx));
            }
        }
        self.native_validation = None;
        if changed {
            self.retain(w, cx);
        }
        cx.notify();
    }
    fn commit_hour_candidate(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.hour_picker.as_ref() else {
            return;
        };
        let time = p.candidate.read(cx).time();
        self.write_hour_raw(format!("{:02}:{:02}", time.hour(), time.minute()), w, cx);
    }
    fn escape_desktop_hour_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.hour_picker.as_ref() else {
            return;
        };
        let time = p.candidate.read(cx).time();
        if (time.hour() as u8, time.minute() as u8) != p.opening_time {
            let raw = p.opening_raw.clone();
            let (hour, minute) = p.opening_time;
            p.candidate.update(cx, |candidate, cx| {
                candidate.set_time(format!("{hour:02}:{minute:02}:00").parse().unwrap(), w, cx)
            });
            for (part, row) in [
                if p.cycle == UserTimeFormat::TwelveHour {
                    usize::from((hour + 11) % 12)
                } else {
                    usize::from(hour)
                },
                usize::from(minute),
                usize::from(hour / 12),
            ]
            .into_iter()
            .take(p.columns.len())
            .enumerate()
            {
                p.columns[part].scroll_to_item(row, gpui_kit::ScrollStrategy::Center);
            }
            self.write_hour_raw(raw, w, cx);
        } else {
            self.close_hour_picker(w, cx);
        }
    }
    fn change_hour_input(
        &mut self,
        id: u64,
        part: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.editing || !self.editable || self.blocked {
            return false;
        }
        let Some(picker) = self.hour_picker.as_ref().filter(|p| p.id == id) else {
            return false;
        };
        let raw = picker.inputs[part].read(cx).value().to_string();
        let Ok(value) = raw.parse::<u8>() else {
            return false;
        };
        let (min, max) = if part == 1 {
            (0, 59)
        } else if picker.cycle == UserTimeFormat::TwelveHour {
            (1, 12)
        } else {
            (0, 23)
        };
        let valid = (min..=max).contains(&value);
        let next = picker.inputs[1].clone();
        self.choose_hour_value(id, part, value.clamp(min, max), false, w, cx);
        if valid {
            self.hour_picker.as_mut().unwrap().typed = true;
        }
        if valid && part == 0 && raw.len() > 1 {
            next.update(cx, |input, cx| input.focus(w, cx));
        }
        valid
    }
    fn toggle_hour_keyboard(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.hour_picker.as_mut().filter(|p| p.id == id) else {
            return;
        };
        picker.keyboard = !picker.keyboard;
        picker.period_open = false;
        picker.drag_start = None;
        if picker.keyboard {
            let time = picker.candidate.read(cx).time();
            picker.hints = [
                if picker.cycle == UserTimeFormat::TwelveHour {
                    ((time.hour() as u8 + 11) % 12 + 1).to_string()
                } else {
                    time.hour().to_string()
                },
                format!("{:02}", time.minute()),
            ];
            for (part, input) in picker.inputs.iter().enumerate() {
                input.update(cx, |input, cx| {
                    input.set_placeholder(picker.hints[part].clone(), w, cx);
                    input.set_value(
                        if picker.typed {
                            picker.hints[part].clone()
                        } else {
                            String::new()
                        },
                        w,
                        cx,
                    );
                });
            }
        }
        picker.focus.focus(w, cx);
        cx.notify();
    }
    fn set_hour_picker(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Hour
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
        {
            return;
        }
        let Some(picker) = self.hour_picker.as_ref() else {
            return;
        };
        let id = picker.id;
        if !clear && picker.keyboard {
            let inputs = picker.inputs.clone();
            let hints = picker.hints.clone();
            let mut valid = true;
            for part in 0..2 {
                if inputs[part].read(cx).value().is_empty() {
                    inputs[part]
                        .update(cx, |input, cx| input.set_value(hints[part].clone(), w, cx));
                }
                valid = self.change_hour_input(id, part, w, cx) && valid;
            }
            self.hour_picker.as_mut().unwrap().error = !valid;
            if !valid {
                cx.notify();
                return;
            }
        }
        let time = self.hour_picker.as_ref().unwrap().candidate.read(cx).time();
        let raw = if clear {
            String::new()
        } else {
            format!("{:02}:{:02}", time.hour(), time.minute())
        };
        self.write_hour_raw(raw, w, cx);
        self.close_hour_picker(w, cx);
    }
    fn apply_hour(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Hour
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
            || self.hour_picker.is_some()
        {
            return;
        }
        let raw = if clear {
            String::new()
        } else if !self.presentation.is_touch() || self.time_text_fallback {
            let Some(raw) = self.hour_segments_raw(cx) else {
                self.native_validation = Some(
                    "Please enter a valid value. The field is incomplete or has an invalid date."
                        .into(),
                );
                if let Some(segments) = &self.hour_segments {
                    segments.inputs[0].update(cx, |input, cx| {
                        input.focus(w, cx);
                        input.select_all(w, cx);
                    });
                }
                cx.notify();
                return;
            };
            raw
        } else {
            self.current_raw(cx)
        };
        let value = self.scalar_value(&raw).unwrap();
        self.editing = false;
        self.hour_segments = None;
        self.native_validation = None;
        self.unsubmitted = None;
        self.error = None;
        if !raw.is_empty()
            && self
                .intent_preview
                .as_ref()
                .or(self.accepted.as_ref().map(|c| &c.value))
                == Some(&value)
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn open_time_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing || !self.editable || self.blocked {
            return;
        }
        self.ensure_date_inputs(w, cx);
        let raw = self.time_input.as_ref().unwrap().read(cx).value();
        let clock = self.binding.local_clock();
        let accepted = time_parts(&raw);
        let Some((hour, minute)) = accepted
            .map(|(hour, minute, _)| (hour, minute))
            .or_else(|| clock.map(|(hour, minute, _)| (hour, minute)))
        else {
            self.time_text_fallback = true;
            self.time_input
                .as_ref()
                .unwrap()
                .update(cx, |input, cx| input.focus(w, cx));
            cx.notify();
            return;
        };
        let cycle = clock
            .map(|(_, _, cycle)| cycle)
            .unwrap_or(self.binding.user_presentation().time_format);
        self.time_trigger_cycle = Some(cycle);
        self.time_picker_id += 1;
        let id = self.time_picker_id;
        self.time_picker = None;
        self.calendar_open = false;
        let candidate = cx.new(|cx| {
            let mut state = TimeFieldState::new(w, cx)
                .precision(TimePrecision::Second)
                .hour_cycle(if cycle == UserTimeFormat::TwelveHour {
                    HourCycle::H12
                } else {
                    HourCycle::H23
                });
            state.set_time(format!("{hour:02}:{minute:02}:00").parse().unwrap(), w, cx);
            state
        });
        let count = if cycle == UserTimeFormat::TwelveHour {
            4
        } else {
            3
        };
        let mut picker = TimeChooser {
            id,
            candidate,
            cycle,
            inputs: Vec::new(),
            wheels: Vec::new(),
            focus: cx.focus_handle(),
            rem_size: w.rem_size(),
            viewport: w.viewport_size(),
            active_part: 0,
            first_pointer_center: None,
            _events: Vec::new(),
        };
        for part in 0..count {
            let (min, max, wraps) = match part {
                0 if cycle == UserTimeFormat::TwelveHour => (1, 12, true),
                0 => (0, 23, true),
                1 | 2 => (0, 59, true),
                _ => (0, 1, false),
            };
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(picker.text(part, cx))
                    .validate(move |raw, _| {
                        if part == 3 {
                            ["am", "pm"]
                                .iter()
                                .any(|label| label.starts_with(&raw.to_ascii_lowercase()))
                        } else {
                            raw.chars().count() <= max.to_string().len()
                                && picker_digits(raw).is_some_and(|value| value <= max)
                        }
                    })
            });
            picker._events.push(
                cx.subscribe_in(&input, w, move |cell, input, event, w, cx| {
                    if !cell
                        .time_picker
                        .as_ref()
                        .is_some_and(|picker| picker.id == id)
                    {
                        return;
                    }
                    match event {
                        InputEvent::Focus => {
                            cell.time_picker.as_mut().unwrap().active_part = part;
                            input.update(cx, |input, cx| input.select_all(w, cx));
                        }
                        InputEvent::Change if part == 3 => {
                            let raw = input.read(cx).value();
                            if let Some(label) = ["AM", "PM"].into_iter().find(|label| {
                                !raw.is_empty()
                                    && label
                                        .to_ascii_lowercase()
                                        .starts_with(&raw.to_ascii_lowercase())
                            }) {
                                let length = raw.len();
                                input.update(cx, |input, cx| {
                                    input.set_value(label, w, cx);
                                    input.set_selected_range(length..label.len(), cx);
                                });
                            }
                        }
                        InputEvent::Blur => {
                            let picker = cell.time_picker.as_mut().unwrap();
                            if picker.first_pointer_center == Some(part) {
                                picker.first_pointer_center = None;
                            }
                            cell.commit_time_center(id, part, w, cx);
                        }
                        InputEvent::PressEnter { .. } => {
                            cell.commit_time_center(id, part, w, cx);
                            if let Some(picker) = &cell.time_picker {
                                picker.focus.focus(w, cx);
                            }
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }),
            );
            picker.inputs.push(input);
            let mut wheel = TimeWheel {
                scroll: VirtualListScrollHandle::new(),
                min,
                max,
                wraps,
                scrolling: false,
                settle: None,
                sizes: Rc::new(Vec::new()),
            };
            wheel.sizes = Rc::new(vec![
                gpui_kit::size(
                    gpui_kit::px(0.),
                    rems(3.75).to_pixels(w.rem_size())
                );
                wheel.count()
            ]);
            picker.wheels.push(wheel);
        }
        for part in 0..count {
            picker.center(part, w, cx);
        }
        picker.focus.focus(w, cx);
        self.time_picker = Some(picker);
        cx.notify();
    }
    fn update_time_part(
        &mut self,
        part: usize,
        value: u32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &self.time_picker else {
            return;
        };
        let time = picker.candidate.read(cx).time();
        let (mut hour, mut minute, mut second) = (
            time.hour() as u32,
            time.minute() as u32,
            time.second() as u32,
        );
        match part {
            0 if picker.cycle == UserTimeFormat::TwelveHour => hour = value % 12 + hour / 12 * 12,
            0 => hour = value,
            1 => minute = value,
            2 => second = value,
            _ => hour = hour % 12 + value * 12,
        }
        if let Ok(time) = format!("{hour:02}:{minute:02}:{second:02}").parse() {
            picker
                .candidate
                .update(cx, |candidate, cx| candidate.set_time(time, w, cx));
        }
    }
    fn commit_time_center(&mut self, id: u64, part: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.time_picker.as_ref().filter(|picker| picker.id == id) else {
            return;
        };
        let raw = picker.inputs[part].read(cx).value();
        let previous = picker.value(part, cx);
        let wheel = &picker.wheels[part];
        let value = if wheel.scrolling || raw.is_empty() {
            previous
        } else if part == 3 {
            if raw.to_ascii_lowercase().starts_with('p') {
                1
            } else {
                0
            }
        } else {
            let value = picker_digits(&raw).unwrap_or(previous);
            if wheel.wraps {
                (value as i64 - wheel.min as i64).rem_euclid((wheel.max - wheel.min + 1) as i64)
                    as u32
                    + wheel.min
            } else {
                value.clamp(wheel.min, wheel.max)
            }
        };
        self.update_time_part(part, value, w, cx);
        if let Some(picker) = &self.time_picker {
            let text = picker.text(part, cx);
            picker.inputs[part].update(cx, |input, cx| input.set_value(text, w, cx));
            picker.center(part, w, cx);
        }
        cx.notify();
    }
    fn close_time_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.drop_time_picker();
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn drop_time_picker(&mut self) {
        self.time_picker = None;
        self.time_picker_id += 1;
    }
    fn set_time_picker(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable || self.blocked || !self.editing {
            return;
        }
        let Some(picker) = &self.time_picker else {
            return;
        };
        let (id, count) = (picker.id, picker.inputs.len());
        for part in 0..count {
            self.commit_time_center(id, part, w, cx);
        }
        let value = if clear {
            String::new()
        } else {
            self.time_picker
                .as_ref()
                .unwrap()
                .candidate
                .read(cx)
                .time()
                .strftime("%H:%M:%S")
                .to_string()
        };
        let input = self.time_input.as_ref().unwrap();
        if input.read(cx).value().as_ref() != value {
            input.update(cx, |input, cx| input.set_value(value, w, cx));
            self.retain(w, cx);
        }
        self.close_time_picker(w, cx);
    }
    fn close_date_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.calendar_open = false;
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn set_date_picker(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable || self.blocked {
            return;
        }
        let date = if clear {
            String::new()
        } else {
            let Some(date) = self.calendar.as_ref().unwrap().read(cx).date().start() else {
                return;
            };
            date_input(&date.to_string())
        };
        if self.input.read(cx).value().as_ref() != date {
            self.input
                .update(cx, |input, cx| input.set_value(date, w, cx));
            self.retain(w, cx);
        }
        self.close_date_picker(w, cx);
    }
    fn show_date_years(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let calendar = self.calendar.as_ref().unwrap().clone();
        let year = calendar.read(cx).date().start().unwrap().year();
        calendar.update(cx, |calendar, cx| {
            calendar.set_view(CalendarView::Year);
            cx.notify();
        });
        let years = DateYears::new(year as i32, w, cx);
        years.focus.focus(w, cx);
        self.calendar_years = Some(years);
        cx.notify();
    }
    fn move_date_year_cursor(&mut self, delta: i32, cx: &mut Context<Self>) -> bool {
        if self.calendar.as_ref().unwrap().read(cx).view() != CalendarView::Year {
            return false;
        }
        let candidate = self
            .calendar
            .as_ref()
            .unwrap()
            .read(cx)
            .date()
            .start()
            .unwrap()
            .year() as i32;
        let years = self.calendar_years.as_mut().unwrap();
        let cursor = years
            .cursor
            .map_or(candidate, |cursor| (cursor + delta).clamp(1, 9999));
        years.cursor = Some(cursor);
        years
            .scroll
            .scroll_to_item(cursor as usize - 1, gpui_kit::ScrollStrategy::Nearest);
        cx.notify();
        true
    }
    fn confirm_date_year(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.calendar.as_ref().unwrap().read(cx).view() != CalendarView::Year {
            return false;
        }
        let years = self.calendar_years.as_ref().unwrap();
        if !years.focus.is_focused(w) {
            return false;
        }
        let year = years.cursor.unwrap_or_else(|| {
            self.calendar
                .as_ref()
                .unwrap()
                .read(cx)
                .date()
                .start()
                .unwrap()
                .year() as i32
        });
        self.choose_date_year(year, w, cx);
        true
    }
    fn date_year_rows(
        &mut self,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let candidate = self
            .calendar
            .as_ref()
            .unwrap()
            .read(cx)
            .date()
            .start()
            .unwrap()
            .year() as i32;
        let years = self.calendar_years.as_ref().unwrap();
        let cursor = years.cursor;
        range
            .map(|row| {
                let year = row as i32 + 1;
                Button::new(format!("date-year-{year}"))
                    .ghost()
                    .w_full()
                    .h(years.sizes[row].height)
                    .px_0()
                    .tab_stop(false)
                    .accessibility_label(year.to_string())
                    .when(cursor == Some(year), |button| button.bg(cx.theme().muted))
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(rems(if year == candidate { 1.625 } else { 1. }))
                            .when(year == candidate, |text| text.font_medium())
                            .line_height(rems(if year == candidate { 1.875 } else { 1.25 }))
                            .text_color(if year == candidate {
                                mobile_date_accent()
                            } else {
                                cx.theme().foreground
                            })
                            .child(year.to_string()),
                    )
                    .on_click(cx.listener(move |cell, _, w, cx| cell.choose_date_year(year, w, cx)))
                    .into_any_element()
            })
            .collect()
    }
    fn show_date_days(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.calendar.as_ref().unwrap().update(cx, |calendar, cx| {
            calendar.set_view(CalendarView::Day);
            cx.notify();
        });
        self.calendar_focus.focus(w, cx);
        cx.notify();
    }
    fn choose_date_year(&mut self, year: i32, w: &mut Window, cx: &mut Context<Self>) {
        if !(1..=9999).contains(&year) {
            return;
        }
        self.calendar.as_ref().unwrap().update(cx, |calendar, cx| {
            let date = calendar.date().start().unwrap();
            // February 29 becomes the final valid day of February if needed.
            let candidate = (1..=date.day()).rev().find_map(|day| {
                format!("{year:04}-{:02}-{day:02}", date.month())
                    .parse()
                    .ok()
            });
            calendar.set_date(Date::Single(candidate), w, cx);
            calendar.set_view(CalendarView::Day);
        });
        self.calendar_focus.focus(w, cx);
        cx.notify();
    }
    fn set_raw(&mut self, raw: &str, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.kind, ColumnKind::Rating | ColumnKind::ColorPicker) {
            return;
        }
        if destination_kind(self.kind) {
            self.ensure_destination_inputs(w, cx);
            if let Ok(pair) = serde_json::from_str::<DestinationDraft>(raw) {
                self.input.update(cx, |input, cx| {
                    input.set_value(
                        if self.kind == ColumnKind::Email {
                            email_projection(&pair.url)
                        } else {
                            pair.url
                        },
                        w,
                        cx,
                    )
                });
                self.link_label
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.set_value(pair.label, w, cx));
            }
        } else if self.kind == ColumnKind::Country {
            self.ensure_country_inputs(w, cx);
            if let Ok(pair) = serde_json::from_str::<CountryDraft>(raw) {
                self.input
                    .update(cx, |input, cx| input.set_value(pair.code, w, cx));
                self.country_name
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.set_value(pair.name, w, cx));
            }
        } else if self.kind == ColumnKind::Week {
            if let Ok(draft) = serde_json::from_str::<WeekDraft>(raw) {
                self.input
                    .update(cx, |input, cx| input.set_value(draft.week, w, cx));
            }
        } else if self.kind == ColumnKind::Location {
            self.ensure_location_inputs(w, cx);
            if let Ok(draft) = serde_json::from_str::<LocationDraft>(raw) {
                self.input
                    .update(cx, |input, cx| input.set_value(draft.address, w, cx));
                self.location_latitude
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.set_value(draft.latitude, w, cx));
                self.location_longitude
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.set_value(draft.longitude, w, cx));
            }
        } else if self.kind == ColumnKind::Timeline {
            self.ensure_timeline_inputs(w, cx);
            if let Ok(draft) = serde_json::from_str::<TimelineDraft>(raw) {
                self.input
                    .update(cx, |input, cx| input.set_value(draft.start, w, cx));
                self.timeline_end
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.set_value(draft.end, w, cx));
            }
        } else if self.kind == ColumnKind::Doc {
            self.ensure_long_text(w, cx);
            if let Ok(draft) = serde_json::from_str::<DocDraft>(raw) {
                self.input
                    .update(cx, |input, cx| input.set_value(draft.title, w, cx));
                if let Some(area) = &self.long_text {
                    area.update(cx, |state, cx| state.set_value(draft.content, w, cx));
                }
            }
        } else if self.kind == ColumnKind::People {
            if let Ok(draft) = serde_json::from_str::<PeopleDraft>(raw) {
                self.people_selected = draft
                    .people
                    .iter()
                    .filter_map(|id| Uuid::parse_str(id).ok())
                    .collect();
            }
        } else if self.kind == ColumnKind::Dropdown {
            if let Ok(draft) = serde_json::from_str::<DropdownDraft>(raw) {
                self.dropdown_selected = draft.label_ids;
            }
        } else if self.kind == ColumnKind::Tags {
            self.ensure_tags(w, cx);
            if let Ok(draft) = serde_json::from_str::<TagsDraft>(raw) {
                let tags = self.tags.as_mut().unwrap();
                tags.selected = draft.tags;
                tags.search
                    .update(cx, |search, cx| search.set_value(draft.search, w, cx));
            }
        } else if self.kind == ColumnKind::LongText {
            self.ensure_long_text(w, cx);
            self.long_text
                .as_ref()
                .unwrap()
                .update(cx, |state, cx| state.set_value(raw.to_owned(), w, cx));
        } else if self.kind == ColumnKind::Date {
            self.ensure_date_inputs(w, cx);
            if let Ok(pair) = serde_json::from_str::<DateDraft>(raw) {
                self.input
                    .update(cx, |input, cx| input.set_value(pair.date, w, cx));
                self.time_input
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.set_value(pair.time, w, cx));
            }
        } else {
            self.input
                .update(cx, |input, cx| input.set_value(raw.to_owned(), w, cx));
        }
    }
    #[cfg(all(test, not(target_family = "wasm")))]
    pub(super) fn accepted_number(&self) -> Option<&str> {
        self.accepted.as_ref().and_then(|cell| match &cell.value {
            CellValue::Number(value) => value.as_deref(),
            _ => None,
        })
    }
    fn accepted_revision(&self) -> i64 {
        self.accepted.as_ref().map_or(0, |cell| cell.revision)
    }
    pub(super) fn unavailable(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.stop_tags();
        self.hour_picker = None;
        self.phone_launch = None;
        self.drop_color_picker();
        if self.kind == ColumnKind::LongText {
            self.long_text_visit += 1;
            self.long_text_resize_start.set(None);
        }
        if self.time_picker.is_some() {
            self.close_time_picker(w, cx);
        }
        if self.editing {
            self.unsubmitted = Some(RetainedValue {
                value: self.current_raw(cx),
                revision: self.baseline,
                reason: None,
            });
            self.editing = false;
            self.retain(w, cx);
        }
        self.accepted = None;
        cx.notify();
    }

    pub(super) fn sync(
        &mut self,
        accepted: &TypedCell,
        title: &str,
        name: &str,
        labels: &[DropdownOption],
        cx: &mut Context<Self>,
    ) {
        if accepted.revision >= self.accepted_revision() {
            self.kind = accepted.value.kind();
            self.accepted = Some(accepted.clone());
            if matches!(
                self.kind,
                ColumnKind::ItemId
                    | ColumnKind::CreationLog
                    | ColumnKind::LastUpdated
                    | ColumnKind::AutoNumber
            ) {
                self.editable = false;
            }
        }
        self.title = title.into();
        self.name = name.into();
        self.dropdown_labels = labels.to_vec();
        cx.notify();
    }

    pub(super) fn sync_button_settings(
        &mut self,
        settings: Option<&ButtonColumnSettings>,
        cx: &mut Context<Self>,
    ) {
        let color = settings.map_or_else(
            || ButtonColumnSettings::default().color,
            |settings| settings.color.clone(),
        );
        if self.button_color != color {
            self.button_color = color;
            cx.notify();
        }
    }
    pub(super) fn configure(
        &mut self,
        presentation: UiPresentation,
        editable: bool,
        blocked: bool,
        cx: &mut Context<Self>,
    ) {
        if self.presentation == presentation && self.editable == editable && self.blocked == blocked
        {
            return;
        }
        self.presentation = presentation;
        self.editable = editable
            && !matches!(
                self.kind,
                ColumnKind::ItemId
                    | ColumnKind::CreationLog
                    | ColumnKind::LastUpdated
                    | ColumnKind::AutoNumber
            );
        self.blocked = blocked;
        if !editable || blocked {
            self.drop_color_picker();
            self.stop_tags();
        }
        if blocked {
            self.phone_launch = None;
        }
        if !editable || blocked || !presentation.is_touch() {
            self.hour_picker = None;
        }
        if self.kind == ColumnKind::LongText && (!editable || blocked) {
            self.long_text_visit += 1;
            self.long_text_resize_start.set(None);
        }
        if self.time_picker.is_some() && (!editable || blocked || !presentation.is_touch()) {
            self.drop_time_picker();
            let generation = self.time_picker_id;
            let owner = cx.weak_entity();
            let entity = cx.entity_id();
            cx.defer(move |cx| {
                cx.with_window(entity, |w, cx| {
                    let _ = owner.update(cx, |cell, cx| {
                        if cell.time_picker_id == generation
                            && cell.time_picker.is_none()
                            && cell.editing
                        {
                            cell.focus.focus(w, cx);
                        }
                    });
                });
            });
        }
        cx.notify();
    }
    pub(super) fn pending(&self) -> bool {
        self.saving || self.reading || !self.intent_requests.is_empty()
    }
    pub(super) fn has_work(&self) -> bool {
        self.editing || self.pending() || self.storing || self.phone_launch.is_some()
    }
    pub(super) fn is_editing(&self) -> bool {
        self.editing
    }

    fn recover(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let binding = self.binding.clone();
        let key = self.key.clone();
        self.loaded = false;
        self.storage = Some(cx.spawn_in(w, async move |cell, cx| {
            let result = binding.read_cell_draft(key).await;
            let _ = cell.update_in(cx, |cell, w, cx| cell.finish_recovery(result, w, cx));
        }));
    }
    fn finish_recovery(
        &mut self,
        result: Result<Option<String>, ()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.kind == ColumnKind::Hour {
            self.hour_segments = None;
            self.hour_picker = None;
            self.native_validation = None;
        }
        self.loaded = true;
        match result {
            Ok(raw) => {
                self.stored = raw.clone();
                self.wanted = raw.clone();
                let draft = raw
                    .as_deref()
                    .map(serde_json::from_str::<Draft>)
                    .transpose();
                match draft {
                    Ok(Some(draft))
                        if draft.revision > 0
                            && matches!(
                                draft.kind.unwrap_or(ColumnKind::Text),
                                ColumnKind::Text
                                    | ColumnKind::LongText
                                    | ColumnKind::Number
                                    | ColumnKind::Checkbox
                                    | ColumnKind::Rating
                                    | ColumnKind::ColorPicker
                                    | ColumnKind::Link
                                    | ColumnKind::Email
                                    | ColumnKind::Phone
                                    | ColumnKind::Hour
                                    | ColumnKind::Country
                                    | ColumnKind::Week
                                    | ColumnKind::Tags
                                    | ColumnKind::Date
                            )
                            && (draft.kind != Some(ColumnKind::Checkbox)
                                || (draft.failed
                                    && draft.previous_failure.is_none()
                                    && matches!(draft.value.as_str(), "true" | "false")))
                            && (draft.kind != Some(ColumnKind::Rating)
                                || (draft.failed
                                    && draft.previous_failure.is_none()
                                    && valid_rating_raw(&draft.value)))
                            && (draft.kind != Some(ColumnKind::Country)
                                || (serde_json::from_str::<CountryDraft>(&draft.value)
                                    .is_ok()
                                    && draft.previous_failure.as_ref().is_none_or(
                                        |failure| {
                                            serde_json::from_str::<CountryDraft>(&failure.value)
                                                .is_ok()
                                        },
                                    )))
                            && (draft.kind != Some(ColumnKind::Week)
                                || (serde_json::from_str::<WeekDraft>(&draft.value).is_ok()
                                    && draft.previous_failure.as_ref().is_none_or(
                                        |failure| {
                                            serde_json::from_str::<WeekDraft>(&failure.value)
                                                .is_ok()
                                        },
                                    )))
                            && (draft.kind != Some(ColumnKind::Tags)
                                || (serde_json::from_str::<TagsDraft>(&draft.value).is_ok()
                                    && draft.previous_failure.as_ref().is_none_or(
                                        |failure| {
                                            serde_json::from_str::<TagsDraft>(&failure.value)
                                                .is_ok()
                                        },
                                    )))
                            && (draft.kind != Some(ColumnKind::Date)
                                || (serde_json::from_str::<DateDraft>(&draft.value).is_ok()
                                    && draft.previous_failure.as_ref().is_none_or(
                                        |failure| {
                                            serde_json::from_str::<DateDraft>(&failure.value)
                                                .is_ok()
                                        },
                                    )))
                            && (!draft.kind.is_some_and(destination_kind)
                                || (serde_json::from_str::<DestinationDraft>(&draft.value)
                                    .is_ok()
                                    && draft.previous_failure.as_ref().is_none_or(|f| {
                                        serde_json::from_str::<DestinationDraft>(&f.value).is_ok()
                                    })))
                            && self.accepted.as_ref().is_none_or(|cell| {
                                cell.value.kind() == draft.kind.unwrap_or(ColumnKind::Text)
                            }) =>
                    {
                        self.kind = draft.kind.unwrap_or(ColumnKind::Text);
                        self.baseline = draft.revision;
                        self.set_raw(&draft.value, w, cx);
                        self.failed_value = if draft.failed {
                            Some(RetainedValue {
                                value: draft.value.clone(),
                                revision: draft.revision,
                                reason: draft.reason,
                            })
                        } else {
                            draft.previous_failure
                        };
                        self.failed = self.failed_value.is_some();
                        self.unsubmitted = (!draft.failed
                            && !matches!(self.kind, ColumnKind::Checkbox | ColumnKind::Rating))
                        .then(|| RetainedValue {
                            value: draft.value.clone(),
                            revision: draft.revision,
                            reason: None,
                        });
                        self.editing = !draft.failed
                            && self.accepted.is_some()
                            && !matches!(
                                self.kind,
                                ColumnKind::Checkbox
                                    | ColumnKind::Rating
                                    | ColumnKind::Date
                                    | ColumnKind::LongText
                                    | ColumnKind::ColorPicker
                                    | ColumnKind::Link
                                    | ColumnKind::Email
                                    | ColumnKind::Phone
                                    | ColumnKind::Hour
                                    | ColumnKind::Country
                                    | ColumnKind::Week
                                    | ColumnKind::Tags
                            );
                        if self.name.is_empty() || self.accepted.is_none() {
                            self.name = draft.item_name;
                        }
                        if self.title.is_empty() || self.accepted.is_none() {
                            self.title = draft.column_title;
                        }
                        self.error = self.failed_value.as_ref().map(|failure| {
                            failure
                                .reason
                                .clone()
                                .unwrap_or_else(|| RETAINED_FAILURE.into())
                        });
                        if self.editing {
                            self.input.update(cx, |input, cx| input.focus(w, cx));
                        }
                        self.unreadable = false;
                    }
                    Ok(None) => {
                        self.unreadable = false;
                    }
                    _ => {
                        self.unreadable = true;
                    }
                }
            }
            Err(()) => self.unreadable = true,
        }
        if std::mem::take(&mut self.open_after_recovery) && !self.unreadable {
            self.open(w, cx);
        }
        cx.notify();
    }

    pub(super) fn can_render_idle(value: &CellValue) -> bool {
        !destination_kind(value.kind())
            && !matches!(
                value,
                CellValue::Checkbox(_)
                    | CellValue::Rating(_)
                    | CellValue::Vote(_)
                    | CellValue::Button(_)
                    | CellValue::Week(Some(_))
            )
    }

    pub(super) fn idle(
        value: &CellValue,
        personal: &UserPresentation,
        column: &boardcraft_mobile_edit_client::BoardColumn,
        item: Uuid,
        name: &str,
        presentation: crate::UiPresentation,
        disabled: bool,
        style: &StyleRefinement,
        activate: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let kind = value.kind();
        let caption = match value {
            CellValue::Date(value) => date_summary(value.as_ref(), personal),
            CellValue::LongText(value) => value.clone().unwrap_or_default(),
            CellValue::Hour(value) => hour_caption(value.as_deref().unwrap_or_default(), personal),
            CellValue::Country(value) => country_summary(value.as_ref()),
            CellValue::Location(value) => location_summary(value.as_ref()),
            CellValue::Timeline(value) => timeline_summary(value.as_ref(), personal),
            CellValue::Doc(value) => doc_summary(value.as_ref()),
            CellValue::People(value) => people_summary(value.as_ref(), &[]),
            CellValue::Dropdown(value) => dropdown_summary(value.as_ref(), &column.labels),
            CellValue::Tags(value) => tags_summary(value.as_ref()),
            _ => value.content().unwrap_or_default().to_owned(),
        };
        let label = format!(
            "{} for {}: {}",
            column.title,
            name,
            if caption.is_empty() {
                "Empty"
            } else {
                &caption
            },
        );
        let hover = cx.theme().list_hover;
        let ring = cx.theme().ring;
        let button = gpui_kit::base::Button::new(key(format!("text-cell-{}-{item}", column.id)))
            .text_sm()
            .px_2()
            .hover(move |style| style.bg(hover))
            .focus_visible(move |style| style.border_1().border_color(ring))
            .w_full()
            .h_full()
            .min_h(rems(if presentation.is_touch() { 2.75 } else { 2.25 }))
            .disabled(
                disabled
                    || matches!(
                        kind,
                        ColumnKind::ItemId
                            | ColumnKind::CreationLog
                            | ColumnKind::LastUpdated
                            | ColumnKind::AutoNumber
                    ),
            )
            .accessibility_label(label)
            .on_click(activate)
            .refine_style(style);
        let button = if kind == ColumnKind::ColorPicker {
            button.child(
                div().w_full().flex().justify_center().children(
                    value
                        .color_hex()
                        .and_then(|hex| Hsla::parse_hex(hex).ok())
                        .map(|color| {
                            div()
                                .w(rems(2.5))
                                .h(rems(1.125))
                                .rounded(rems(0.1875))
                                .bg(color)
                        }),
                ),
            )
        } else if let CellValue::Tags(tags) = value {
            button.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .overflow_hidden()
                    .children(tags.iter().flat_map(|tags| tags.tags()).map(|tag| {
                        div()
                            .flex_shrink_0()
                            .px(rems(0.375))
                            .py(rems(0.125))
                            .rounded(rems(0.25))
                            .bg(cx.theme().selection)
                            .text_color(cx.theme().foreground)
                            .text_sm()
                            .line_height(rems(1.0625))
                            .child(format!("#{tag}"))
                    })),
            )
        } else {
            button
                .truncate()
                .when(
                    matches!(
                        kind,
                        ColumnKind::Text
                            | ColumnKind::Number
                            | ColumnKind::ItemId
                            | ColumnKind::CreationLog
                            | ColumnKind::LastUpdated
                            | ColumnKind::AutoNumber
                    ),
                    |button| button.justify_start(),
                )
                .children((!caption.is_empty()).then(|| {
                    if kind == ColumnKind::LongText {
                        long_text_caption(&caption)
                    } else {
                        caption
                    }
                }))
        };
        button.into_any_element()
    }

    pub(super) fn open_from_idle(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.loaded {
            self.open(w, cx);
        } else {
            self.open_after_recovery = true;
        }
    }

    pub(super) fn accepted_cell(&self) -> Option<&TypedCell> {
        self.accepted.as_ref()
    }

    pub(super) fn advance_revision(&mut self, revision: i64) {
        if let Some(cell) = &mut self.accepted {
            cell.revision = cell.revision.max(revision);
        }
    }

    fn open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.kind,
            ColumnKind::Checkbox
                | ColumnKind::Rating
                | ColumnKind::ItemId
                | ColumnKind::CreationLog
                | ColumnKind::LastUpdated
                | ColumnKind::AutoNumber
                | ColumnKind::Button
        ) || self.editing
            || !self.editable
            || self.blocked
            || (self.pending()
                && !matches!(
                    self.kind,
                    ColumnKind::Date
                        | ColumnKind::LongText
                        | ColumnKind::ColorPicker
                        | ColumnKind::Link
                        | ColumnKind::Email
                        | ColumnKind::Phone
                        | ColumnKind::Hour
                        | ColumnKind::Country
                        | ColumnKind::Week
                        | ColumnKind::People
                        | ColumnKind::Dropdown
                        | ColumnKind::Tags
                ))
            || !self.loaded
            || self.accepted.is_none()
        {
            return;
        }
        self.drop_time_picker();
        self.drop_color_picker();
        self.hour_picker = None;
        self.phone_launch = None;
        if self.kind == ColumnKind::Hour {
            self.hour_open_value = self
                .intent_preview
                .clone()
                .or_else(|| self.accepted.as_ref().map(|c| c.value.clone()));
        }
        if matches!(self.kind, ColumnKind::LongText | ColumnKind::Doc) {
            self.long_text_height = 6.75;
            self.long_text_visit += 1;
            self.long_text_resize_start = Rc::new(std::cell::Cell::new(None));
        }
        self.time_text_fallback = false;
        self.time_trigger_cycle = if (self.kind == ColumnKind::Hour
            || self.kind == ColumnKind::Date && self.presentation.is_touch())
            && self.binding.has_local_clock()
        {
            self.binding.local_clock().map(|(_, _, cycle)| cycle)
        } else {
            None
        };
        self.editing = true;
        self.baseline = self
            .unsubmitted
            .as_ref()
            .map_or(self.accepted_revision(), |draft| draft.revision);
        let value = self.unsubmitted.as_ref().map_or_else(
            || {
                if let Some(value) = self
                    .intent_preview
                    .as_ref()
                    .filter(|value| destination_kind(value.kind()))
                {
                    destination_raw(Some(value))
                } else if let Some(CellValue::Date(value)) = &self.intent_preview {
                    serde_json::to_string(&DateDraft {
                        date: value
                            .as_ref()
                            .map_or_else(String::new, |value| date_input(&value.date)),
                        time: value
                            .as_ref()
                            .and_then(|value| value.time.clone())
                            .unwrap_or_default(),
                    })
                    .unwrap()
                } else if let Some(CellValue::Week(value)) = &self.intent_preview {
                    week_raw(Some(&CellValue::Week(value.clone())))
                } else {
                    self.intent_preview
                        .as_ref()
                        .filter(|value| {
                            matches!(
                                value.kind(),
                                ColumnKind::LongText | ColumnKind::ColorPicker | ColumnKind::Hour
                            )
                        })
                        .map_or_else(
                            || self.accepted_raw(),
                            |value| value.content().unwrap_or_default().to_owned(),
                        )
                }
            },
            |draft| draft.value.clone(),
        );
        self.set_raw(&value, w, cx);
        if self.kind == ColumnKind::Hour {
            self.begin_hour_segments(w, cx);
        }
        if destination_kind(self.kind) {
            self.link_visit += 1;
            self.native_validation = None;
            // The single canonical pair retains bytes the single-line controls
            // cannot display. Opening does not write a recovery journal.
            self.unsubmitted = Some(RetainedValue {
                value,
                revision: self.baseline,
                reason: None,
            });
        }
        if !self.failed
            || matches!(
                self.kind,
                ColumnKind::Date
                    | ColumnKind::LongText
                    | ColumnKind::ColorPicker
                    | ColumnKind::Link
                    | ColumnKind::Email
                    | ColumnKind::Phone
                    | ColumnKind::Hour
                    | ColumnKind::Country
                    | ColumnKind::Week
                    | ColumnKind::People
                    | ColumnKind::Dropdown
                    | ColumnKind::Tags
            )
        {
            self.error = None;
        }
        if self.kind == ColumnKind::Hour && !self.presentation.is_touch() {
            self.hour_segments.as_ref().unwrap().inputs[0].update(cx, |input, cx| {
                input.focus(w, cx);
                input.select_all(w, cx);
            });
        } else if matches!(self.kind, ColumnKind::LongText | ColumnKind::Hour) {
            self.scalar_apply.focus(w, cx);
        } else if self.kind == ColumnKind::ColorPicker {
            self.color_focus.focus(w, cx);
        } else if self.kind == ColumnKind::Date && self.presentation.is_touch() {
            self.focus.focus(w, cx);
        } else if self.kind == ColumnKind::People {
            if let Some(search) = &self.people_search {
                search.update(cx, |input, cx| input.focus(w, cx));
            }
        } else if self.kind == ColumnKind::Dropdown {
            self.ensure_dropdown(w, cx);
            if let Some(search) = &self.dropdown_search {
                search.update(cx, |input, cx| input.focus(w, cx));
            }
        } else if self.kind == ColumnKind::Tags {
            self.ensure_tags(w, cx);
            self.tags
                .as_ref()
                .unwrap()
                .search
                .update(cx, |input, cx| input.focus(w, cx));
            self.load_tags(w, cx);
        } else {
            self.input.update(cx, |input, cx| input.focus(w, cx));
        }
        cx.notify();
    }

    pub(super) fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.hour_picker.is_some() {
            self.close_hour_picker(w, cx);
            return true;
        }
        if self.phone_launch.is_some() {
            self.close_phone_launch(w, cx);
            return true;
        }
        if destination_kind(self.kind) && self.editing {
            if self.input.read(cx).focus_handle(cx).is_focused(w)
                || self
                    .link_label
                    .as_ref()
                    .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(w))
            {
                self.link_visit += 1;
                self.discard_scalar(w, cx);
            }
            // A rejected outside close can leave focus elsewhere. Consume the
            // global Escape/Back route without dismissing or navigating away.
            return true;
        }
        if self.kind == ColumnKind::Tags && self.editing {
            self.close_scalar(true, w, cx);
            return true;
        }
        if matches!(
            self.kind,
            ColumnKind::Date
                | ColumnKind::LongText
                | ColumnKind::ColorPicker
                | ColumnKind::Link
                | ColumnKind::Email
                | ColumnKind::Phone
                | ColumnKind::Hour
                | ColumnKind::Country
                | ColumnKind::Week
        ) && self.editing
        {
            if self.color_picker.is_some() {
                self.escape_color_picker(w, cx);
            } else if self.time_picker.is_some() {
                self.close_time_picker(w, cx);
            } else if self.calendar_open {
                self.close_date_picker(w, cx);
            } else {
                self.close_scalar(true, w, cx);
            }
            return true;
        }
        if !self.editing || self.pending() {
            return false;
        }
        self.editing = false;
        self.unsubmitted = None;
        if self.failed {
            self.error = self.failed_value.as_ref().map(|failure| {
                failure
                    .reason
                    .clone()
                    .unwrap_or_else(|| RETAINED_FAILURE.into())
            });
            self.retain(w, cx);
        } else {
            self.error = None;
            self.wanted = None;
            self.pump_storage(w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
        true
    }

    fn close_scalar(&mut self, return_focus: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        if self.kind == ColumnKind::LongText {
            self.long_text_visit += 1;
            self.long_text_resize_start.set(None);
        }
        if self.current_raw(cx) != self.accepted_raw() || self.unsubmitted.is_some() {
            self.retain(w, cx);
        }
        self.editing = false;
        self.calendar_open = false;
        self.stop_tags();
        self.hour_picker = None;
        if self.kind == ColumnKind::Hour {
            self.hour_segments = None;
            self.native_validation = None;
        }
        self.drop_time_picker();
        self.drop_color_picker();
        if return_focus {
            self.focus.focus(w, cx);
        }
        cx.notify();
    }
    fn discard_scalar(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind == ColumnKind::LongText {
            self.long_text_visit += 1;
            self.long_text_resize_start.set(None);
        }
        self.editing = false;
        self.native_validation = None;
        self.calendar_open = false;
        self.hour_picker = None;
        if self.kind == ColumnKind::Hour {
            self.hour_segments = None;
        }
        self.drop_time_picker();
        self.drop_color_picker();
        self.unsubmitted = None;
        self.error = None;
        self.retain(w, cx);
        self.focus.focus(w, cx);
    }
    fn drop_color_picker(&mut self) {
        self.color_events = None;
        self.color_picker = None;
    }
    fn open_color_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::ColorPicker || !self.editing || !self.editable || self.blocked {
            return;
        }
        self.drop_color_picker();
        let raw = CellValue::ColorPicker(Some(self.current_raw(cx)));
        let color = raw
            .color_hex()
            .and_then(|hex| gpui_kit::Hsla::parse_hex(hex).ok())
            .unwrap_or_else(|| gpui_kit::rgb(0).into());
        let state = cx.new(|cx| ColorPickerState::new(w, cx).default_value(color));
        state.update(cx, |state, cx| {
            state.sync_pending_value(w, cx);
            state.set_open(true, cx);
        });
        let id = state.entity_id();
        let values = color_hsv(color);
        let progress = color_progress(values);
        let channels = std::array::from_fn(|part| {
            cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(if part == 0 { 360. } else { 100. })
                    .step(1.)
                    .default_value(if !self.presentation.is_touch() && part == 0 {
                        360. - values[0]
                    } else {
                        progress[part]
                    })
            })
        });
        let events = channels
            .iter()
            .map(|channel| {
                cx.subscribe_in(channel, w, move |cell, _, event: &SliderEvent, w, cx| {
                    if matches!(event, SliderEvent::Change(_)) {
                        cell.sync_color_channels(id, w, cx);
                    }
                })
            })
            .collect();
        let inputs = std::array::from_fn(|part| {
            cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(color_manual_text(color, 0, part))
                    .validate(|value, _| value.encode_utf16().count() <= 3)
            })
        });
        let input_events = inputs
            .iter()
            .enumerate()
            .map(|(part, input)| {
                cx.subscribe_in(input, w, move |cell, input, event, w, cx| {
                    if !cell
                        .color_picker
                        .as_ref()
                        .is_some_and(|picker| picker.state.entity_id() == id)
                    {
                        return;
                    }
                    match event {
                        InputEvent::Focus => input.update(cx, |input, cx| input.select_all(w, cx)),
                        InputEvent::Change => cell.change_color_manual(id, part, w, cx),
                        InputEvent::Blur => cell.restore_color_manual(id, part, w, cx),
                        InputEvent::PressEnter { .. } => {
                            cell.close_color_picker(w, cx);
                            cx.stop_propagation();
                        }
                    }
                })
            })
            .collect();
        self.color_picker = Some(ColorChooser {
            state: state.clone(),
            hsv: values,
            opening: color,
            channels,
            focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            custom: false,
            format: 0,
            inputs,
            manual: color_manual_values(color, 0),
            well_bounds: Rc::new(std::cell::Cell::new(gpui_kit::Bounds::default())),
            drag: None,
            screen_pick: None,
            _sliders: events,
            _inputs: input_events,
        });
        self.color_events = Some(cx.observe_in(&state, w, |cell, candidate, _, cx| {
            if cell.editing
                && cell
                    .color_picker
                    .as_ref()
                    .is_some_and(|current| current.state.entity_id() == candidate.entity_id())
            {
                cx.notify();
            }
        }));
        if self.presentation.is_touch() {
            state.read(cx).focus_handle(cx).focus(w, cx);
        } else {
            self.color_picker.as_ref().unwrap().focus[0].focus(w, cx);
        }
        cx.notify();
    }
    fn close_color_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.drop_color_picker();
        if self.editing {
            self.color_focus.focus(w, cx);
        }
        cx.notify();
    }
    fn sync_color_channels(
        &mut self,
        expected: gpui_kit::EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing || !self.editable || self.blocked {
            return;
        }
        let Some(picker) = self
            .color_picker
            .as_mut()
            .filter(|picker| picker.state.entity_id() == expected)
        else {
            return;
        };
        if self.presentation.is_touch() {
            picker.hsv = picker.values(cx);
        } else {
            picker.hsv[0] = 360. - picker.channels[0].read(cx).value().start();
        }
        let color = hsv_color(picker.hsv);
        picker
            .state
            .update(cx, |state, cx| state.set_value(color, w, cx));
        if !self.presentation.is_touch() {
            self.refresh_color_manual(w, cx);
            self.commit_color_raw(expected, w, cx);
        }
        cx.notify();
    }
    fn choose_color(
        &mut self,
        expected: gpui_kit::EntityId,
        color: gpui_kit::Hsla,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing || !self.editable || self.blocked {
            return;
        }
        let Some(picker) = self
            .color_picker
            .as_mut()
            .filter(|picker| picker.state.entity_id() == expected)
        else {
            return;
        };
        let values = color_hsv(color);
        picker.hsv = values;
        let mut progress = color_progress(values);
        if !self.presentation.is_touch() {
            progress[0] = 360. - values[0];
        }
        for (channel, value) in picker.channels.iter().zip(progress) {
            channel.update(cx, |state, cx| state.set_value(value, w, cx));
        }
        picker
            .state
            .update(cx, |state, cx| state.set_value(color, w, cx));
        cx.notify();
    }
    fn set_color_picker(
        &mut self,
        expected: gpui_kit::EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing || !self.editable || self.blocked || self.kind != ColumnKind::ColorPicker {
            return;
        }
        self.commit_color_raw(expected, w, cx);
        if self
            .color_picker
            .as_ref()
            .is_some_and(|picker| picker.state.entity_id() == expected)
        {
            self.close_color_picker(w, cx);
        }
    }
    fn commit_color_raw(
        &mut self,
        expected: gpui_kit::EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing || !self.editable || self.blocked {
            return;
        }
        let Some(state) = self
            .color_picker
            .as_ref()
            .filter(|picker| picker.state.entity_id() == expected)
        else {
            return;
        };
        let Some(mut color) = state.state.read(cx).value() else {
            return;
        };
        color.a = 1.;
        let hex = rounded_color_hex(color);
        let raw = CellValue::ColorPicker(Some(self.current_raw(cx)));
        let shown = raw.color_hex().unwrap_or("#000000");
        if !shown.eq_ignore_ascii_case(&hex) {
            self.unsubmitted = Some(RetainedValue {
                value: hex,
                revision: self.baseline,
                reason: None,
            });
            self.retain(w, cx);
        }
        cx.notify();
    }
    fn escape_color_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.color_picker.as_ref() else {
            return;
        };
        let id = picker.state.entity_id();
        if self.presentation.is_touch() {
            self.set_color_picker(id, w, cx);
        } else if rounded_color_hex(picker.state.read(cx).value().unwrap())
            != rounded_color_hex(picker.opening)
        {
            let opening = picker.opening;
            self.choose_color(id, opening, w, cx);
            self.refresh_color_manual(w, cx);
            self.commit_color_raw(id, w, cx);
        } else {
            self.close_color_picker(w, cx);
        }
    }
    fn refresh_color_manual(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.color_picker.as_mut() else {
            return;
        };
        let color = picker.state.read(cx).value().unwrap();
        picker.manual = color_manual_values(color, picker.format);
        for (part, input) in picker.inputs.iter().enumerate() {
            input.update(cx, |input, cx| {
                let limit = if picker.format == 2 {
                    7
                } else if picker.format == 1 && part > 0 {
                    4
                } else {
                    3
                };
                input.set_validator(move |value, _| value.encode_utf16().count() <= limit, cx);
                input.set_value(color_manual_text(color, picker.format, part), w, cx)
            });
        }
    }
    fn restore_color_manual(
        &mut self,
        id: gpui_kit::EntityId,
        part: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self
            .color_picker
            .as_ref()
            .filter(|picker| picker.state.entity_id() == id)
        else {
            return;
        };
        let color = picker.state.read(cx).value().unwrap();
        let raw = picker.inputs[part].read(cx).value().to_string();
        let number = |raw: &str| {
            let raw = raw.trim();
            if raw.is_empty() {
                Some(0.)
            } else if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
                u32::from_str_radix(hex, 16).ok().map(|n| n as f32)
            } else if let Some(binary) = raw.strip_prefix("0b").or_else(|| raw.strip_prefix("0B")) {
                u32::from_str_radix(binary, 2).ok().map(|n| n as f32)
            } else if let Some(octal) = raw.strip_prefix("0o").or_else(|| raw.strip_prefix("0O")) {
                u32::from_str_radix(octal, 8).ok().map(|n| n as f32)
            } else {
                raw.parse::<f32>().ok()
            }
        };
        let shown = if picker.format == 2 {
            let expected = rounded_color_hex(color);
            if raw.to_ascii_lowercase() == expected {
                return;
            }
            expected.to_ascii_uppercase()
        } else {
            let percent = picker.format == 1 && part > 0;
            let compared = if percent {
                raw.chars()
                    .take(raw.chars().count().saturating_sub(1))
                    .collect::<String>()
            } else {
                raw.clone()
            };
            if number(&compared) == Some(picker.manual[part]) {
                return;
            }
            format!(
                "{:.0}{}",
                picker.manual[part],
                if percent { "%" } else { "" }
            )
        };
        picker.inputs[part].update(cx, |input, cx| input.set_value(shown, w, cx));
    }
    fn change_color_manual(
        &mut self,
        id: gpui_kit::EntityId,
        part: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable || self.blocked || !self.editing {
            return;
        }
        let Some(picker) = self
            .color_picker
            .as_mut()
            .filter(|picker| picker.state.entity_id() == id)
        else {
            return;
        };
        let raw = picker.inputs[part].read(cx).value().to_string();
        let color = if picker.format == 2 {
            let value = raw
                .strip_prefix('#')
                .map(str::to_ascii_lowercase)
                .unwrap_or(raw);
            if value.is_empty()
                || !value
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            {
                return;
            }
            let value = format!("000000{value}");
            gpui_kit::Hsla::parse_hex(&format!("#{}", &value[value.len() - 6..])).unwrap()
        } else {
            let value = if picker.format == 1 && part > 0 {
                raw.strip_suffix('%').unwrap_or(&raw)
            } else {
                &raw
            };
            let max = if picker.format == 0 {
                255.
            } else if part == 0 {
                359.
            } else {
                100.
            };
            let Some(value) = (!value.is_empty() && value.bytes().all(|c| c.is_ascii_digit()))
                .then(|| value.parse::<f32>().ok())
                .flatten()
                .filter(|v| *v <= max)
            else {
                return;
            };
            picker.manual[part] = value;
            let [a, b, c] = picker.manual;
            if picker.format == 1 {
                gpui_kit::Hsla {
                    h: a / 360.,
                    s: b / 100.,
                    l: c / 100.,
                    a: 1.,
                }
            } else {
                gpui_kit::Rgba {
                    r: a / 255.,
                    g: b / 255.,
                    b: c / 255.,
                    a: 1.,
                }
                .into()
            }
        };
        self.choose_color(id, color, w, cx);
        self.commit_color_raw(id, w, cx);
    }
    fn cycle_color_format(
        &mut self,
        id: gpui_kit::EntityId,
        back: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self
            .color_picker
            .as_mut()
            .filter(|picker| picker.state.entity_id() == id)
        else {
            return;
        };
        picker.format = (picker.format + if back { 2 } else { 1 }) % 3;
        self.refresh_color_manual(w, cx);
        cx.notify();
    }
    fn pick_screen_color(
        &mut self,
        id: gpui_kit::EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable
            || self.blocked
            || !self.editing
            || !self
                .color_picker
                .as_ref()
                .is_some_and(|p| p.state.entity_id() == id && p.screen_pick.is_none())
        {
            return;
        }
        // Start in the pointer/keyboard gesture, before spawning or polling the browser request.
        let Some(request) = self.binding.pick_screen_color() else {
            return;
        };
        let task = cx.spawn_in(w, async move |owner, cx| {
            let color = request.await;
            let _ = owner.update_in(cx, |cell, w, cx| {
                if !cell
                    .color_picker
                    .as_ref()
                    .is_some_and(|p| p.state.entity_id() == id)
                    || !cell.editing
                    || !cell.editable
                    || cell.blocked
                {
                    return;
                }
                if let Some(color) = color.and_then(|hex| gpui_kit::Hsla::parse_hex(&hex).ok()) {
                    cell.choose_color(id, color, w, cx);
                    cell.refresh_color_manual(w, cx);
                    cell.commit_color_raw(id, w, cx);
                }
                if let Some(picker) = cell.color_picker.as_mut() {
                    picker.screen_pick = None;
                }
                cx.notify();
            });
        });
        self.color_picker.as_mut().unwrap().screen_pick = Some(task);
        cx.notify();
    }
    fn date_value(raw: &str) -> Result<CellValue, &'static str> {
        let pair: DateDraft = serde_json::from_str(raw).map_err(|_| "Choose a valid date.")?;
        if pair.date.is_empty() && !pair.time.is_empty() {
            return Err("Choose a date before adding a time.");
        }
        let date = date_key(&pair.date).ok_or("Choose a valid date.")?;
        let time = if pair.time.is_empty() {
            None
        } else {
            let time = if pair.time.len() == 5 {
                format!("{}:00", pair.time)
            } else {
                pair.time
            };
            let valid = time.is_ascii()
                && time.len() == 8
                && time.as_bytes()[2] == b':'
                && time.as_bytes()[5] == b':'
                && time
                    .as_bytes()
                    .iter()
                    .enumerate()
                    .all(|(i, byte)| i == 2 || i == 5 || byte.is_ascii_digit())
                && time[..2].parse::<u8>().is_ok_and(|v| v < 24)
                && time[3..5].parse::<u8>().is_ok_and(|v| v < 60)
                && time[6..].parse::<u8>().is_ok_and(|v| v < 60);
            if !valid {
                return Err("Choose a valid time.");
            }
            Some(time)
        };
        Ok(CellValue::Date(
            (!date.is_empty()).then(|| DateValue::new(date, time)),
        ))
    }
    fn scalar_value(&self, raw: &str) -> Result<CellValue, &'static str> {
        if self.kind == ColumnKind::Hour {
            Ok(CellValue::Hour((!raw.is_empty()).then(|| raw.to_owned())))
        } else if destination_kind(self.kind) {
            let pair: DestinationDraft = serde_json::from_str(raw)
                .map_err(|_| "Enter a destination for this display text.")?;
            let label = (!pair.label.is_empty()).then_some(pair.label);
            Ok(if self.kind == ColumnKind::Phone {
                CellValue::Phone((!pair.url.is_empty()).then(|| PhoneValue::new(pair.url, label)))
            } else if self.kind == ColumnKind::Email {
                CellValue::Email((!pair.url.is_empty()).then(|| EmailValue::new(pair.url, label)))
            } else {
                CellValue::Link((!pair.url.is_empty()).then(|| LinkValue::new(pair.url, label)))
            })
        } else if self.kind == ColumnKind::Country {
            let pair: CountryDraft = serde_json::from_str(raw).map_err(|_| COUNTRY_FORMAT_ERROR)?;
            Ok(CellValue::Country(
                (!pair.code.is_empty() || !pair.name.is_empty())
                    .then(|| CountryValue::new(pair.code, pair.name)),
            ))
        } else if self.kind == ColumnKind::Week {
            week_value(raw).map_err(|()| WEEK_START_ERROR)
        } else if self.kind == ColumnKind::Timeline {
            timeline_value(raw).map_err(|()| TIMELINE_RANGE_ERROR)
        } else if self.kind == ColumnKind::Doc {
            doc_value(raw).map_err(|()| DOC_FORMAT_ERROR)
        } else if self.kind == ColumnKind::People {
            people_value(raw).map_err(|()| PEOPLE_FORMAT_ERROR)
        } else if self.kind == ColumnKind::Dropdown {
            dropdown_value(raw).map_err(|()| DROPDOWN_FORMAT_ERROR)
        } else if self.kind == ColumnKind::Tags {
            tags_value(raw).map_err(|()| TAGS_FORMAT_ERROR)
        } else if self.kind == ColumnKind::WorldClock {
            Ok(CellValue::WorldClock(
                (!raw.is_empty()).then(|| raw.to_owned()),
            ))
        } else if self.kind == ColumnKind::Location {
            let draft: LocationDraft =
                serde_json::from_str(raw).map_err(|_| LOCATION_FORMAT_ERROR)?;
            if draft.address.is_empty() && draft.latitude.is_empty() && draft.longitude.is_empty() {
                Ok(CellValue::Location(None))
            } else if draft.address.trim().is_empty()
                || draft.address.encode_utf16().count() > 4_000
                || draft.latitude.is_empty()
                || draft.longitude.is_empty()
            {
                Err(LOCATION_FORMAT_ERROR)
            } else {
                let coordinate = |value: &str, maximum: f64| {
                    value.len() <= 40
                        && value == value.trim()
                        && value.parse::<f64>().is_ok_and(|parsed| {
                            parsed.is_finite() && parsed >= -maximum && parsed <= maximum
                        })
                };
                if !coordinate(&draft.latitude, 90.0) || !coordinate(&draft.longitude, 180.0) {
                    return Err(LOCATION_COORDINATE_ERROR);
                }
                Ok(CellValue::Location(Some(LocationValue::new(
                    draft.address,
                    draft.latitude,
                    draft.longitude,
                ))))
            }
        } else if self.kind == ColumnKind::LongText {
            Ok(CellValue::LongText(
                (!raw.is_empty()).then(|| raw.to_owned()),
            ))
        } else if self.kind == ColumnKind::ColorPicker {
            Ok(CellValue::ColorPicker(
                (!raw.is_empty()).then(|| raw.to_owned()),
            ))
        } else {
            Self::date_value(raw)
        }
    }
    fn scalar_matches(&self, raw: &str, value: &CellValue) -> bool {
        if destination_kind(self.kind) {
            if value.kind() == self.kind
                && let Ok(pair) = serde_json::from_str::<DestinationDraft>(raw)
            {
                let accepted = destination_pair(Some(value));
                pair.url == accepted.url && pair.label == accepted.label
            } else {
                false
            }
        } else if self.kind == ColumnKind::Country {
            if value.kind() == self.kind
                && let Ok(pair) = serde_json::from_str::<CountryDraft>(raw)
            {
                let accepted = country_pair(Some(value));
                pair.code == accepted.code && pair.name == accepted.name
            } else {
                false
            }
        } else if self.kind == ColumnKind::Week {
            week_value(raw).ok().as_ref() == Some(value)
        } else if self.kind == ColumnKind::Timeline {
            timeline_value(raw).ok().as_ref() == Some(value)
        } else if self.kind == ColumnKind::Doc {
            doc_value(raw).ok().as_ref() == Some(value)
        } else if self.kind == ColumnKind::People {
            people_value(raw).ok().as_ref() == Some(value)
        } else if self.kind == ColumnKind::Dropdown {
            dropdown_value(raw).ok().as_ref() == Some(value)
        } else if self.kind == ColumnKind::Tags {
            tags_value(raw).ok().as_ref() == Some(value)
        } else if self.kind == ColumnKind::WorldClock {
            value.kind() == self.kind && raw == value.content().unwrap_or_default()
        } else if self.kind == ColumnKind::Location {
            if value.kind() == self.kind
                && let Ok(draft) = serde_json::from_str::<LocationDraft>(raw)
            {
                let accepted = location_pair(Some(value));
                draft.address == accepted.address
                    && draft.latitude == accepted.latitude
                    && draft.longitude == accepted.longitude
            } else {
                false
            }
        } else if matches!(
            self.kind,
            ColumnKind::LongText | ColumnKind::ColorPicker | ColumnKind::Hour
        ) {
            value.kind() == self.kind && raw == value.content().unwrap_or_default()
        } else {
            self.scalar_value(raw).ok().as_ref() == Some(value)
        }
    }
    fn apply_long_text(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing || !self.editable || self.blocked || self.accepted.is_none() {
            return;
        }
        self.long_text_visit += 1;
        self.long_text_resize_start.set(None);
        let raw = if clear {
            String::new()
        } else {
            self.current_raw(cx)
        };
        let value = self.scalar_value(&raw).unwrap();
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|accepted| self.scalar_matches(&raw, accepted))
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn apply_color(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::ColorPicker
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
        {
            return;
        }
        let raw = if clear {
            String::new()
        } else {
            let raw = self.current_raw(cx);
            if raw.is_empty() {
                "#000000".into()
            } else {
                raw
            }
        };
        let value = self.scalar_value(&raw).unwrap();
        self.drop_color_picker();
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            == Some(&value)
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn apply_date(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing || !self.editable || self.blocked || self.accepted.is_none() {
            return;
        }
        self.drop_time_picker();
        let raw = if clear {
            serde_json::to_string(&DateDraft::default()).unwrap()
        } else {
            self.current_raw(cx)
        };
        let value = match Self::date_value(&raw) {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        self.editing = false;
        self.calendar_open = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            == Some(&value)
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn apply_people(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::People
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
        {
            return;
        }
        let raw = if clear {
            people_raw(None)
        } else {
            self.current_raw(cx)
        };
        let value = match self.scalar_value(&raw) {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|value| self.scalar_matches(&raw, value))
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn apply_dropdown(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Dropdown
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
        {
            return;
        }
        if clear {
            self.dropdown_selected.clear();
        }
        let raw = self.current_raw(cx);
        let value = match self.scalar_value(&raw) {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|value| self.scalar_matches(&raw, value))
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn apply_doc(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Doc
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
        {
            return;
        }
        self.ensure_long_text(w, cx);
        let raw = if clear {
            doc_raw(None)
        } else {
            self.current_raw(cx)
        };
        let value = match self.scalar_value(&raw) {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|value| self.scalar_matches(&raw, value))
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn apply_world_clock(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::WorldClock
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
        {
            return;
        }
        let raw = if clear {
            String::new()
        } else {
            self.current_raw(cx)
        };
        let value = self.scalar_value(&raw).unwrap();
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|value| self.scalar_matches(&raw, value))
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn apply_timeline(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Timeline
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
        {
            return;
        }
        self.ensure_timeline_inputs(w, cx);
        let raw = if clear {
            timeline_raw(None)
        } else {
            self.current_raw(cx)
        };
        let value = match self.scalar_value(&raw) {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|value| self.scalar_matches(&raw, value))
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn apply_location(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Location
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
        {
            return;
        }
        self.ensure_location_inputs(w, cx);
        let raw = if clear {
            location_raw(None)
        } else {
            self.current_raw(cx)
        };
        let value = match self.scalar_value(&raw) {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|value| self.scalar_matches(&raw, value))
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn apply_country(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing || !self.editable || self.blocked || self.accepted.is_none() {
            return;
        }
        self.ensure_country_inputs(w, cx);
        let raw = if clear {
            serde_json::to_string(&CountryDraft::default()).unwrap()
        } else {
            self.current_raw(cx)
        };
        let value = match self.scalar_value(&raw) {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|value| self.scalar_matches(&raw, value))
        {
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn apply_week(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Week
            || !self.editing
            || !self.editable
            || self.blocked
            || self.accepted.is_none()
        {
            return;
        }
        let raw = if clear {
            week_raw(None)
        } else {
            self.current_raw(cx)
        };
        let value = match week_value(&raw) {
            Ok(value) => value,
            Err(()) => {
                self.error = Some(WEEK_START_ERROR.into());
                cx.notify();
                return;
            }
        };
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value))
            .is_some_and(|value| self.scalar_matches(&raw, value))
        {
            // A no-op commit discards the retained draft instead of saving.
            self.retain(w, cx);
        } else {
            self.unsubmitted = Some(RetainedValue {
                value: raw.clone(),
                revision: self.baseline,
                reason: None,
            });
            self.begin_scalar(raw, value, self.baseline, w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn shift_week(&mut self, days: i64, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Week
            || !self.editable
            || self.blocked
            || self.pending()
            || !self.loaded
        {
            return;
        }
        let Some(monday) = self.accepted_week().map(str::to_owned) else {
            return;
        };
        let Some(next) = week_shift(&monday, days) else {
            return;
        };
        if self.editing {
            self.discard_scalar(w, cx);
        }
        let value = CellValue::Week(Some(next));
        let raw = week_raw(Some(&value));
        let revision = self.accepted_revision();
        self.unsubmitted = Some(RetainedValue {
            value: raw.clone(),
            revision,
            reason: None,
        });
        self.begin_scalar(raw, value, revision, w, cx);
    }

    fn begin_scalar(
        &mut self,
        raw: String,
        value: CellValue,
        revision: i64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_time_picker();
        self.drop_color_picker();
        self.intent_generation += 1;
        let generation = self.intent_generation;
        self.intent_preview = Some(value.clone());
        self.failed = false;
        self.failed_value = None;
        self.retain(w, cx);
        let (binding, board, column, item, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.item,
            cx.background_executor().clone(),
        );
        let task = cx.spawn_in(w, async move |cell, cx| {
            let result = session::save_cell(
                &binding,
                board,
                column,
                item,
                &CellEdit { revision, value },
                &executor,
            )
            .await;
            let reread = if result.as_ref().is_err_and(|error| !access_error(error)) {
                Some(session::read_columns(&binding, board, &executor).await)
            } else {
                None
            };
            let _ = cell.update_in(cx, |cell, w, cx| {
                cell.finish_intent(generation, raw, revision, result, reread, w, cx)
            });
        });
        self.intent_requests.push((generation, task));
        cx.notify();
    }

    fn retain(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.unreadable = false;
        self.storage_failed = false;
        if self.editing && !matches!(self.kind, ColumnKind::Checkbox | ColumnKind::Rating) {
            self.unsubmitted = Some(RetainedValue {
                value: self.current_raw(cx),
                revision: self.baseline,
                reason: None,
            });
        }
        let pending = (self.saving
            && !matches!(self.kind, ColumnKind::Checkbox | ColumnKind::Rating))
        .then(|| RetainedValue {
            value: self.input.read(cx).value().to_string(),
            revision: self.baseline,
            reason: None,
        });
        let failure = pending.or_else(|| self.failed_value.clone());
        let journal = if let Some(draft) = &self.unsubmitted {
            Some(Draft {
                kind: Some(self.kind),
                value: draft.value.clone(),
                revision: draft.revision,
                failed: false,
                reason: None,
                previous_failure: failure,
                item_name: self.name.clone(),
                column_title: self.title.clone(),
            })
        } else {
            failure.map(|failure| Draft {
                kind: Some(self.kind),
                value: failure.value,
                revision: failure.revision,
                failed: true,
                reason: failure.reason,
                previous_failure: None,
                item_name: self.name.clone(),
                column_title: self.title.clone(),
            })
        };
        self.wanted = journal.and_then(|journal| serde_json::to_string(&journal).ok());
        self.pump_storage(w, cx);
        cx.notify();
    }

    fn pump_storage(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.storing || self.storage_failed || !self.loaded {
            return;
        }
        if self.stored == self.wanted {
            return;
        }
        self.storing = true;
        let (binding, key, expected, wanted) = (
            self.binding.clone(),
            self.key.clone(),
            self.stored.clone(),
            self.wanted.clone(),
        );
        self.storage = Some(cx.spawn_in(w, async move |cell, cx| {
            let result = binding
                .update_cell_draft(key, expected, wanted.clone())
                .await;
            let _ = cell.update_in(cx, |cell, w, cx| {
                cell.storing = false;
                if result == Ok(true) {
                    cell.stored = wanted;
                    cell.pump_storage(w, cx);
                } else {
                    cell.storage_failed = true;
                }
                cx.notify();
            });
        }));
    }

    fn submit(&mut self, return_focus: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing
            || !self.editable
            || self.blocked
            || self.pending()
            || self.accepted.is_none()
        {
            return;
        }
        let value = self.input.read(cx).value().to_string();
        if self.kind == ColumnKind::Number
            && !value.trim().is_empty()
            && !plain_number(value.trim())
        {
            self.error = Some(NUMBER_ERROR.into());
            cx.notify();
            return;
        }
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if value == self.accepted_text() {
            if self.failed {
                self.retain(w, cx);
            } else {
                self.wanted = None;
                self.pump_storage(w, cx);
            }
        } else {
            self.begin_save(value, self.baseline, w, cx);
        }
        if return_focus {
            self.focus.focus(w, cx);
        }
        cx.notify();
    }

    fn begin_save(&mut self, value: String, revision: i64, w: &mut Window, cx: &mut Context<Self>) {
        self.saving = true;
        self.failed = false;
        self.failed_value = None;
        self.baseline = revision;
        self.pending = Some(CellEdit {
            revision,
            value: if self.kind == ColumnKind::Number {
                CellValue::Number((!value.trim().is_empty()).then(|| value.trim().to_owned()))
            } else {
                CellValue::Text((!value.is_empty()).then_some(value))
            },
        });
        self.retain(w, cx);
        self.send_pending(w, cx);
    }

    fn run_button(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Button
            || !self.editable
            || self.blocked
            || self.running
            || self.accepted.is_none()
        {
            return;
        }
        self.button_focus.focus(w, cx);
        let click_id = *self.button_click_id.get_or_insert_with(Uuid::new_v4);
        self.running = true;
        self.button_error = None;
        self.button_outcome = None;
        let (binding, board, column, item, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.item,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            let result =
                session::run_button(&binding, board, column, item, click_id, &executor).await;
            let _ = cell.update_in(cx, |cell, w, cx| {
                cell.running = false;
                match result {
                    Ok(outcome) => {
                        cell.button_click_id = None;
                        cell.button_outcome = Some(outcome);
                        cell.button_focus.focus(w, cx);
                        cx.emit(TextEvent::Changed);
                    }
                    Err(error) => {
                        cell.button_error = Some(button_error_message(&error).into());
                        cell.button_dialog_focus.focus(w, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn button_error_dialog(&mut self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let title = self.title.clone();
        let error = self.button_error.clone().unwrap_or_default();
        let owner = cx.weak_entity();
        let closed = owner.clone();
        let panel = div()
            .id(key(format!(
                "button-error-panel-{}-{}",
                self.column, self.item
            )))
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .w(rems(22.5)
                .to_pixels(w.rem_size())
                .min(w.viewport_size().width - w.rem_size() * 2.))
            .max_w(rems(28.))
            .p_4()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .shadow_lg()
            .occlude()
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .id(key(format!(
                        "button-error-title-{}-{}",
                        self.column, self.item
                    )))
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .font_bold()
                    .child(title.clone().test_text(title.clone())),
            )
            .child(
                div()
                    .id(key(format!(
                        "button-error-message-{}-{}",
                        self.column, self.item
                    )))
                    .role(Role::Alert)
                    .test_support()
                    .aria_label(error.clone())
                    .min_w_0()
                    .whitespace_normal()
                    .text_color(cx.theme().danger)
                    .child(error.clone().test_text(error)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new(key(format!(
                            "button-error-close-{}-{}",
                            self.column, self.item
                        )))
                        .label("Close")
                        .ghost()
                        .on_click(cx.listener(|cell, _, w, cx| {
                            cell.button_error = None;
                            cell.button_focus.focus(w, cx);
                            cx.notify();
                        })),
                    )
                    .child(
                        Button::new(key(format!(
                            "button-error-retry-{}-{}",
                            self.column, self.item
                        )))
                        .label("Retry")
                        .on_click(cx.listener(|cell, _, w, cx| cell.run_button(w, cx))),
                    ),
            );
        gpui_kit::base::Dialog::new(cx)
            .layer(gpui_kit::base::POPUP_PRIORITY, true)
            .focus_handle(self.button_dialog_focus.clone())
            .accessibility_label(title)
            .open(true)
            .on_open_change(move |shown, _, w, cx| {
                if !shown {
                    let _ = closed.update(cx, |cell, cx| {
                        cell.button_error = None;
                        cell.button_focus.focus(w, cx);
                        cx.notify();
                    });
                }
            })
            .backdrop(div().size_full().bg(cx.theme().overlay.alpha(0.6)))
            .popup(panel)
            .into_any_element()
    }
    fn choose_vote(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind == ColumnKind::Vote {
            let (voters, checked) = match self.accepted.as_ref().map(|cell| &cell.value) {
                Some(CellValue::Vote(Some(value))) => (value.voters().to_vec(), value.checked()),
                _ => (Vec::new(), false),
            };
            self.choose_direct(
                CellValue::Vote(Some(VoteValue::new(voters, !checked))),
                w,
                cx,
            );
        }
    }
    fn choose_checkbox(&mut self, checked: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind == ColumnKind::Checkbox {
            self.choose_direct(CellValue::Checkbox(Some(checked)), w, cx);
        }
    }
    fn choose_rating(&mut self, stars: Option<u8>, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind == ColumnKind::Rating {
            self.choose_direct(
                CellValue::Rating(stars.map(|stars| stars.to_string())),
                w,
                cx,
            );
        }
    }
    fn choose_direct(&mut self, value: CellValue, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(
            self.kind,
            ColumnKind::Checkbox | ColumnKind::Rating | ColumnKind::Vote
        ) || value.kind() != self.kind
            || !self.editable
            || self.blocked
            || !self.loaded
            || self.accepted.is_none()
        {
            return;
        }
        self.intent_generation += 1;
        let generation = self.intent_generation;
        let revision = self.accepted_revision();
        self.intent_preview = Some(value.clone());
        self.failed = false;
        self.failed_value = None;
        self.error = None;
        self.retain(w, cx);
        let (binding, board, column, item, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.item,
            cx.background_executor().clone(),
        );
        let task = cx.spawn_in(w, async move |cell, cx| {
            let result = session::save_cell(
                &binding,
                board,
                column,
                item,
                &CellEdit {
                    revision,
                    value: value.clone(),
                },
                &executor,
            )
            .await;
            let reread = if result.as_ref().is_err_and(|error| !access_error(error)) {
                Some(session::read_columns(&binding, board, &executor).await)
            } else {
                None
            };
            let _ = cell.update_in(cx, |cell, w, cx| {
                if let CellValue::Checkbox(Some(checked)) = value {
                    cell.finish_checkbox(generation, checked, revision, result, reread, w, cx)
                } else {
                    cell.finish_intent(
                        generation,
                        value.content().unwrap_or("").to_owned(),
                        revision,
                        result,
                        reread,
                        w,
                        cx,
                    )
                }
            });
        });
        // Session owns ordering; retain every admitted intent until it finishes.
        self.intent_requests.push((generation, task));
        cx.notify();
    }

    fn finish_checkbox(
        &mut self,
        generation: u64,
        checked: bool,
        revision: i64,
        result: Result<TypedCell, EditError>,
        reread: Option<Result<boardcraft_mobile_edit_client::ColumnTable, EditError>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_intent(
            generation,
            checked.to_string(),
            revision,
            result,
            reread,
            w,
            cx,
        );
    }
    fn finish_intent(
        &mut self,
        generation: u64,
        raw: String,
        revision: i64,
        result: Result<TypedCell, EditError>,
        reread: Option<Result<boardcraft_mobile_edit_client::ColumnTable, EditError>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.intent_requests
            .retain(|(pending, _)| *pending != generation);
        if generation == self.intent_generation {
            self.intent_preview = None;
            if matches!(self.kind, ColumnKind::Checkbox | ColumnKind::Rating) {
                self.baseline = revision;
                if self.kind == ColumnKind::Checkbox {
                    self.set_raw(&raw, w, cx);
                }
            }
            // Reopening during a request projects this same canonical pair
            // into both Inputs. Keep it until the effective accepted value
            // agrees, so a failure or different ACK cannot detach the fields
            // from the pair used by a subsequent one-field edit.
            let preserve_open_link = destination_kind(self.kind)
                && self.editing
                && !result.as_ref().is_ok_and(|saved| {
                    let effective = self
                        .accepted
                        .as_ref()
                        .filter(|current| current.revision > saved.revision)
                        .unwrap_or(saved);
                    self.scalar_matches(&raw, &effective.value)
                });
            if !preserve_open_link
                && (matches!(
                    self.kind,
                    ColumnKind::LongText
                        | ColumnKind::ColorPicker
                        | ColumnKind::Link
                        | ColumnKind::Email
                        | ColumnKind::Phone
                        | ColumnKind::Hour
                ) || self.kind == ColumnKind::Date
                    && result.as_ref().is_ok_and(|saved| {
                        let effective = self
                            .accepted
                            .as_ref()
                            .filter(|current| current.revision > saved.revision)
                            .unwrap_or(saved);
                        self.scalar_matches(&raw, &effective.value)
                    }))
                && self
                    .unsubmitted
                    .as_ref()
                    .is_some_and(|draft| draft.value == raw && draft.revision <= revision)
            {
                self.unsubmitted = None;
            }
            if matches!(
                self.kind,
                ColumnKind::Country | ColumnKind::Week | ColumnKind::Tags
            ) && result.as_ref().is_ok_and(|saved| {
                let effective = self
                    .accepted
                    .as_ref()
                    .filter(|current| current.revision > saved.revision)
                    .unwrap_or(saved);
                self.scalar_matches(&raw, &effective.value)
            }) && self
                .unsubmitted
                .as_ref()
                .is_some_and(|draft| draft.value == raw && draft.revision <= revision)
            {
                self.unsubmitted = None;
            }
            self.finish_captured_save(
                result,
                reread,
                Some(RetainedValue {
                    value: raw,
                    revision,
                    reason: None,
                }),
                w,
                cx,
            );
            return;
        }
        // A newer choice owns the preview and failure, while an older reply
        // can still advance the accepted server snapshot.
        let accepted = result.as_ref().ok().or_else(|| {
            reread
                .as_ref()
                .and_then(|read| read.as_ref().ok())
                .and_then(|read| {
                    read.cells
                        .iter()
                        .find(|cell| cell.column_id == self.column && cell.item_id == self.item)
                })
        });
        if let Some(accepted) = accepted
            && accepted.revision >= self.accepted_revision()
        {
            self.accepted = Some(accepted.clone());
        }
        let denied = result
            .as_ref()
            .err()
            .filter(|error| access_error(error))
            .or_else(|| {
                reread
                    .as_ref()
                    .and_then(|read| read.as_ref().err())
                    .filter(|error| access_error(error))
            });
        if let Some(error) = denied {
            self.editable = false;
            self.drop_color_picker();
            if self.kind == ColumnKind::LongText {
                self.long_text_visit += 1;
                self.long_text_resize_start.set(None);
            }
            cx.emit(TextEvent::AccessLost(*error));
        } else if result.is_ok() {
            cx.emit(TextEvent::Saved);
        } else {
            cx.emit(TextEvent::Changed);
        }
        cx.notify();
    }

    fn send_pending(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.pending.take() else {
            return;
        };
        let (binding, board, column, item, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.item,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            let result = session::save_cell(&binding, board, column, item, &edit, &executor).await;
            let reread = if result.as_ref().is_err_and(|error| !access_error(error)) {
                Some(session::read_columns(&binding, board, &executor).await)
            } else {
                None
            };
            let _ = cell.update_in(cx, |cell, w, cx| cell.finish_save(result, reread, w, cx));
        }));
    }

    fn finish_save(
        &mut self,
        result: Result<TypedCell, EditError>,
        reread: Option<Result<boardcraft_mobile_edit_client::ColumnTable, EditError>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_captured_save(result, reread, None, w, cx);
    }
    fn finish_captured_save(
        &mut self,
        result: Result<TypedCell, EditError>,
        reread: Option<Result<boardcraft_mobile_edit_client::ColumnTable, EditError>>,
        captured: Option<RetainedValue>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.saving = false;
        match result {
            Ok(saved) => {
                if saved.revision >= self.accepted_revision() {
                    self.accepted = Some(saved);
                }
                self.failed = false;
                self.failed_value = None;
                if !(matches!(
                    self.kind,
                    ColumnKind::Date
                        | ColumnKind::LongText
                        | ColumnKind::ColorPicker
                        | ColumnKind::Link
                        | ColumnKind::Email
                        | ColumnKind::Phone
                        | ColumnKind::Hour
                        | ColumnKind::Country
                        | ColumnKind::Week
                ) && self.editing)
                {
                    self.error = None;
                }
                self.retain(w, cx);
                cx.emit(TextEvent::Saved);
            }
            Err(error) => {
                self.failed = true;
                let reason: String = match error {
                    EditError::NumberFormat => NUMBER_FORMAT_ERROR,
                    EditError::NumberInexact => NUMBER_INEXACT_ERROR,
                    EditError::DateClock => "Choose an unambiguous Brisbane time. This historical clock transition is not supported.",
                    EditError::DateRange => "The Brisbane time falls outside the source UTC calendar.",
                    EditError::EmailFormat => "Enter an email address.",
                    EditError::PhoneFormat => "Enter a phone number.",
                    EditError::PhoneCountry => "Use an uppercase two-letter country code for the phone number.",
                    EditError::CountryFormat => COUNTRY_FORMAT_ERROR,
                    EditError::TagsFormat => TAGS_FORMAT_ERROR,
                    EditError::WeekStart => WEEK_START_ERROR,
                    EditError::HourFormat => "Use a 24-hour time in HH:mm format.",
                    EditError::TextLimit => "Text cells support up to 100,000 characters.",
                    EditError::LinkFormat => "A link needs a URL up to 8,192 characters and an optional label up to 1,000 characters. Unsupported URLs are stored without an Open action.",
                    EditError::InvalidDraft if self.kind == ColumnKind::Date => "This date could not be saved. Your draft is retained.",
                    EditError::InvalidDraft if self.kind == ColumnKind::Number => "This number could not be saved. Your draft is retained.",
                    EditError::InvalidDraft if self.kind == ColumnKind::Checkbox => "This change could not be saved. Your choice is retained.",
                    EditError::InvalidDraft if self.kind == ColumnKind::Rating => "Choose one to five stars, or clear the rating.",
                    EditError::InvalidDraft if self.kind == ColumnKind::ColorPicker => "Choose a six-digit hex color.",
                    EditError::InvalidDraft if destination_kind(self.kind) => "A link needs a URL up to 8,192 characters and an optional label up to 1,000 characters. Unsupported URLs are stored without an Open action.",
                    EditError::InvalidDraft => "Text cells support up to 100,000 characters. Your draft is retained.",
                    EditError::Conflict => "This item changed. Review the current value before retrying your retained draft.",
                    EditError::Missing => "This column or item is unavailable. Your draft is retained.",
                    EditError::Transport => "The server could not be reached. Retry when the connection is restored.",
                    EditError::HostFault if self.kind == ColumnKind::LongText => "We couldn't complete that request. Please try again.",
                    _ => "This change could not be confirmed. Your draft is retained.",
                }.into();
                let mut failure = captured.unwrap_or_else(|| RetainedValue {
                    value: self.current_raw(cx),
                    revision: self.baseline,
                    reason: None,
                });
                failure.reason = Some(reason.clone());
                self.failed_value = Some(failure);
                if !(matches!(
                    self.kind,
                    ColumnKind::Date
                        | ColumnKind::LongText
                        | ColumnKind::ColorPicker
                        | ColumnKind::Link
                        | ColumnKind::Email
                        | ColumnKind::Phone
                        | ColumnKind::Hour
                        | ColumnKind::Country
                        | ColumnKind::Week
                ) && self.editing)
                {
                    self.error = Some(reason);
                }
                if access_error(&error) {
                    self.editable = false;
                    self.drop_color_picker();
                    if self.kind == ColumnKind::LongText {
                        self.long_text_visit += 1;
                        self.long_text_resize_start.set(None);
                    }
                    cx.emit(TextEvent::AccessLost(error));
                } else {
                    if let Some(Ok(read)) = &reread
                        && let Some(saved) = read
                            .cells
                            .iter()
                            .find(|cell| cell.column_id == self.column && cell.item_id == self.item)
                        && saved.revision >= self.accepted_revision()
                    {
                        self.accepted = Some(saved.clone());
                    }
                    if let Some(Err(error)) = reread
                        .as_ref()
                        .filter(|read| read.as_ref().is_err_and(access_error))
                    {
                        self.editable = false;
                        self.drop_color_picker();
                        if self.kind == ColumnKind::LongText {
                            self.long_text_visit += 1;
                            self.long_text_resize_start.set(None);
                        }
                        cx.emit(TextEvent::AccessLost(*error));
                    } else {
                        cx.emit(TextEvent::Changed);
                    }
                }
                self.retain(w, cx);
            }
        }
        cx.notify();
    }

    fn retry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editing {
            if matches!(
                self.kind,
                ColumnKind::Date
                    | ColumnKind::LongText
                    | ColumnKind::ColorPicker
                    | ColumnKind::Link
                    | ColumnKind::Email
                    | ColumnKind::Phone
                    | ColumnKind::Hour
                    | ColumnKind::Country
                    | ColumnKind::Week
                    | ColumnKind::Tags
            ) {
                self.close_scalar(false, w, cx);
            } else {
                self.submit(false, w, cx);
            }
        }
        if self.pending() || !self.editable || self.blocked {
            return;
        }
        self.reading = true;
        let failure = self.failed_value.clone().unwrap_or(RetainedValue {
            value: self.current_raw(cx),
            revision: self.baseline,
            reason: None,
        });
        let generation = self.intent_generation;
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            let result = session::read_columns(&binding, board, &executor).await;
            let _ = cell.update_in(cx, |cell, w, cx| {
                cell.reading = false;
                if matches!(
                    cell.kind,
                    ColumnKind::Checkbox
                        | ColumnKind::Rating
                        | ColumnKind::Date
                        | ColumnKind::ColorPicker
                        | ColumnKind::Link
                        | ColumnKind::Email
                        | ColumnKind::Phone
                        | ColumnKind::Hour
                        | ColumnKind::Country
                        | ColumnKind::Week
                        | ColumnKind::Tags
                ) && cell.intent_generation != generation
                {
                    if let Err(error) = &result
                        && access_error(error)
                    {
                        cell.editable = false;
                        cell.drop_color_picker();
                        if cell.kind == ColumnKind::LongText {
                            cell.long_text_visit += 1;
                            cell.long_text_resize_start.set(None);
                        }
                        cx.emit(TextEvent::AccessLost(*error));
                    }
                    cx.notify();
                    return;
                }
                match result {
                    Ok(read) => {
                        if let Some(saved) = read.cells.into_iter().find(|saved| {
                            saved.column_id == cell.column && saved.item_id == cell.item
                        }) {
                            let value = failure.value;
                            cell.accepted = Some(saved);
                            let matches = if matches!(
                                cell.kind,
                                ColumnKind::Date
                                    | ColumnKind::LongText
                                    | ColumnKind::ColorPicker
                                    | ColumnKind::Link
                                    | ColumnKind::Email
                                    | ColumnKind::Phone
                                    | ColumnKind::Hour
                                    | ColumnKind::Country
                                    | ColumnKind::Week
                                    | ColumnKind::Tags
                            ) {
                                cell.accepted.as_ref().is_some_and(|accepted| {
                                    cell.scalar_matches(&value, &accepted.value)
                                })
                            } else {
                                value == cell.accepted_text()
                            };
                            if matches {
                                cell.failed = false;
                                cell.failed_value = None;
                                cell.error = None;
                                cell.retain(w, cx);
                                cx.emit(TextEvent::Changed);
                            } else {
                                cell.error = None;
                                if cell.kind == ColumnKind::Checkbox {
                                    if let Ok(checked) = value.parse::<bool>() {
                                        cell.choose_checkbox(checked, w, cx);
                                    }
                                } else if cell.kind == ColumnKind::Rating {
                                    cell.choose_direct(
                                        CellValue::Rating((!value.is_empty()).then_some(value)),
                                        w,
                                        cx,
                                    );
                                } else if matches!(
                                    cell.kind,
                                    ColumnKind::Date
                                        | ColumnKind::LongText
                                        | ColumnKind::ColorPicker
                                        | ColumnKind::Link
                                        | ColumnKind::Email
                                        | ColumnKind::Phone
                                        | ColumnKind::Hour
                                        | ColumnKind::Country
                                        | ColumnKind::Week
                                        | ColumnKind::Tags
                                ) {
                                    if let Ok(edit) = cell.scalar_value(&value) {
                                        cell.begin_scalar(
                                            value,
                                            edit,
                                            cell.accepted_revision(),
                                            w,
                                            cx,
                                        );
                                    }
                                } else {
                                    cell.input.update(cx, |input, cx| {
                                        input.set_value(value.clone(), w, cx)
                                    });
                                    cell.begin_save(value, cell.accepted_revision(), w, cx);
                                }
                            }
                        } else {
                            cell.error = Some(
                                "This column or item is unavailable. Your draft is retained."
                                    .into(),
                            );
                            cx.emit(TextEvent::RetryReadFailed(EditError::Missing));
                        }
                    }
                    Err(error) => {
                        cell.error = Some(
                            "Could not read the current value. Your draft is retained.".into(),
                        );
                        cx.emit(TextEvent::RetryReadFailed(error));
                        if access_error(&error) {
                            cell.editable = false;
                            cell.drop_color_picker();
                            if cell.kind == ColumnKind::LongText {
                                cell.long_text_visit += 1;
                                cell.long_text_resize_start.set(None);
                            }
                            cx.emit(TextEvent::AccessLost(error));
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn boundary_date_month(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let calendar = self.calendar.as_ref()?.clone();
        let state = calendar.read(cx);
        let (year, month) = (state.current_year(), state.current_month());
        if state.view() != CalendarView::Day || !matches!((year, month), (1, 1) | (9999, 12)) {
            return None;
        }
        // Kit's month grid includes adjacent civil days. At December9999 that
        // would construct year10000, outside Jiff's range. Keep only valid days
        // at the two endpoints, using this same calendar candidate.
        let Date::Single(Some(first)) =
            Date::Single(format!("{year:04}-{month:02}-01").parse().ok())
        else {
            unreachable!()
        };
        let touch = self.presentation.is_touch();
        let monday = Date::Single("2026-11-30".parse().ok())
            .start()
            .unwrap()
            .weekday();
        let offset = if touch {
            first.weekday().to_sunday_zero_offset() as usize
        } else {
            first.weekday().since(monday) as usize
        };
        let days = first.days_in_month() as usize;
        let side = rems(if touch { 2.25 } else { 2. });
        let row_height = if touch { rems(2.5) } else { side };
        let mut header = div().flex().items_center().justify_between();
        for previous in [true, false] {
            let controls = calendar.clone();
            let button = Button::new(if touch {
                if previous {
                    "date-picker-prev"
                } else {
                    "date-picker-next"
                }
            } else if previous {
                "calendar-prev"
            } else {
                "calendar-next"
            })
            .ghost()
            .icon(if previous {
                IconName::ChevronLeft
            } else {
                IconName::ChevronRight
            })
            .accessibility_label(if previous {
                "Previous month"
            } else {
                "Next month"
            })
            .min_w(if touch { rems(2.75) } else { rems(2.) })
            .min_h(if touch { rems(3.5) } else { rems(2.) })
            .disabled(if previous { year == 1 } else { year == 9999 })
            .on_click(move |_, _, cx| {
                controls.update(cx, |calendar, cx| {
                    if previous {
                        calendar.prev_month();
                    } else {
                        calendar.next_month();
                    }
                    cx.notify();
                })
            });
            header = header.child(button);
            if previous {
                let title = if month == 1 { "January" } else { "December" };
                if touch {
                    header = header.child(div().text_sm().child(format!("{title} {year}")));
                } else {
                    for (label, view) in [
                        (title.to_owned(), CalendarView::Month),
                        (year.to_string(), CalendarView::Year),
                    ] {
                        let controls = calendar.clone();
                        header = header.child(
                            Button::new(format!("boundary-calendar-{label}"))
                                .ghost()
                                .small()
                                .label(label)
                                .on_click(move |_, _, cx| {
                                    controls.update(cx, |calendar, cx| {
                                        calendar.set_view(view);
                                        cx.notify();
                                    })
                                }),
                        );
                    }
                }
            }
        }
        let selected = state.date();
        let mut grid = div()
            .grid()
            .grid_cols(7)
            .when(touch, |grid| grid.w(rems(15.75)).mx_auto());
        for day in 0..7 {
            let index = (day + usize::from(!touch)) % 7;
            grid = grid.child(
                div()
                    .size(side)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if touch {
                        ["S", "M", "T", "W", "T", "F", "S"][index]
                    } else {
                        ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"][index]
                    }),
            );
        }
        for index in 0..(offset + days).div_ceil(7) * 7 {
            if index < offset || index >= offset + days {
                grid = grid.child(div().w(side).h(row_height));
                continue;
            }
            let day = index - offset + 1;
            let Date::Single(Some(date)) =
                Date::Single(format!("{year:04}-{month:02}-{day:02}").parse().ok())
            else {
                unreachable!()
            };
            let controls = calendar.clone();
            let active = selected.is_active(&date);
            let button = Button::new(format!("boundary-calendar-{date}"))
                .ghost()
                .w(side)
                .h(row_height)
                .px_0()
                .when(!touch, |button| button.label(day.to_string()))
                .when(touch, |button| {
                    button.child(
                        div()
                            .w_full()
                            .text_center()
                            .text_xs()
                            .text_color(if active {
                                cx.theme().danger_foreground
                            } else if date == state.today() {
                                mobile_date_accent()
                            } else {
                                cx.theme().foreground
                            })
                            .child(day.to_string()),
                    )
                })
                .accessibility_label(date.to_string())
                .when(!touch && active, |button| {
                    button
                        .bg(if touch {
                            mobile_date_accent()
                        } else {
                            cx.theme().primary
                        })
                        .text_color(if touch {
                            cx.theme().danger_foreground
                        } else {
                            cx.theme().primary_foreground
                        })
                })
                .when(touch && !active && date == state.today(), |button| {
                    button.text_color(mobile_date_accent())
                })
                .when(touch && active, |button| {
                    button.custom(
                        gpui_kit::component::button::ButtonCustomVariant::new(cx)
                            .foreground(cx.theme().danger_foreground),
                    )
                })
                .on_click(move |_, _, cx| {
                    controls.update(cx, |calendar, cx| {
                        calendar.activate_date(date, cx);
                    })
                });
            grid = if touch && active {
                grid.child(
                    div()
                        .relative()
                        .w(side)
                        .h(row_height)
                        .child(date_selection_circle(key(format!(
                            "date-picker-selection-{}-{}",
                            self.column, self.item
                        ))))
                        .child(button.relative()),
                )
            } else {
                grid.child(button)
            };
        }
        Some(
            div()
                .flex()
                .flex_col()
                .when(!touch, |panel| {
                    panel
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded(cx.theme().radius_lg)
                        .p_3()
                })
                .child(header)
                .child(grid)
                .into_any_element(),
        )
    }

    fn step_time_part(&mut self, part: usize, delta: i32, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable || self.blocked || !self.editing {
            return;
        }
        let Some(picker) = &self.time_picker else {
            return;
        };
        let (id, count) = (picker.id, picker.inputs.len());
        for center in 0..count {
            self.commit_time_center(id, center, w, cx);
        }
        let picker = self.time_picker.as_ref().unwrap();
        let wheel = &picker.wheels[part];
        let value = picker.value(part, cx) as i64 + i64::from(delta);
        let value = if wheel.wraps {
            (value - i64::from(wheel.min)).rem_euclid(i64::from(wheel.max - wheel.min + 1))
                + i64::from(wheel.min)
        } else {
            value.clamp(i64::from(wheel.min), i64::from(wheel.max))
        } as u32;
        self.update_time_part(part, value, w, cx);
        let picker = self.time_picker.as_mut().unwrap();
        picker.active_part = part;
        picker.wheels[part].settle = None;
        picker.wheels[part].scrolling = false;
        let text = picker.text(part, cx);
        picker.inputs[part].update(cx, |input, cx| input.set_value(text, w, cx));
        picker.center(part, w, cx);
        picker.focus.focus(w, cx);
        cx.notify();
    }

    fn sample_time_wheel(
        &mut self,
        id: u64,
        part: usize,
        snap: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.time_picker.as_ref().filter(|picker| picker.id == id) else {
            return;
        };
        let wheel = &picker.wheels[part];
        let row_height = rems(3.75).to_pixels(w.rem_size());
        let row = ((TimeChooser::body_height(w) / 2. - wheel.scroll.offset().y) / row_height - 0.5)
            .round()
            .max(0.) as usize;
        let row = if wheel.wraps {
            row.min(wheel.count() - 1)
        } else {
            row.clamp(1, 2)
        };
        let Some(value) = wheel.value(row) else {
            return;
        };
        self.update_time_part(part, value, w, cx);
        if snap {
            let picker = self.time_picker.as_mut().unwrap();
            picker.wheels[part].scrolling = false;
            let text = picker.text(part, cx);
            picker.inputs[part].update(cx, |input, cx| input.set_value(text, w, cx));
            // Recenter into the middle repetition after the Kit gesture settles.
            // Kit continues to own touch velocity, inertia and scroll clamping.
            picker.center(part, w, cx);
        }
        cx.notify();
    }

    fn scroll_time_wheel(&mut self, id: u64, part: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable || self.blocked || !self.editing {
            return;
        }
        let Some(picker) = self.time_picker.as_ref().filter(|picker| picker.id == id) else {
            return;
        };
        if !picker.wheels[part].scrolling {
            let height = rems(3.75).to_pixels(w.rem_size());
            let expected = TimeChooser::body_height(w) / 2.
                - height * (picker.wheels[part].index(picker.value(part, cx)) as f32 + 0.5);
            let delta = picker.wheels[part].scroll.offset().y - expected;
            let count = picker.inputs.len();
            for center in 0..count {
                self.commit_time_center(id, center, w, cx);
            }
            let picker = self.time_picker.as_mut().unwrap();
            let offset = picker.wheels[part].scroll.offset();
            picker.wheels[part]
                .scroll
                .set_offset(gpui_kit::point(offset.x, offset.y + delta));
            picker.wheels[part].scrolling = true;
            picker.active_part = part;
            picker.focus.focus(w, cx);
        }
        self.sample_time_wheel(id, part, false, w, cx);
        let delay = cx.background_executor().timer(Duration::from_millis(150));
        let settle = cx.spawn_in(w, async move |cell, cx| {
            delay.await;
            let _ = cell.update_in(cx, |cell, w, cx| {
                cell.sample_time_wheel(id, part, true, w, cx)
            });
        });
        self.time_picker.as_mut().unwrap().wheels[part].settle = Some(settle);
    }

    fn time_wheel_rows(
        &mut self,
        id: u64,
        part: usize,
        range: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(picker) = self.time_picker.as_ref().filter(|picker| picker.id == id) else {
            return Vec::new();
        };
        let wheel = &picker.wheels[part];
        let centered = wheel.index(picker.value(part, cx));
        let editing = !wheel.scrolling;
        range
            .map(|row| {
                if editing && row == centered {
                    return div().h(rems(3.75)).into_any_element();
                }
                let Some(value) = wheel.value(row) else {
                    return div().h(rems(3.75)).into_any_element();
                };
                let label = if part == 3 {
                    if value == 0 { "AM".into() } else { "PM".into() }
                } else if part == 0 {
                    value.to_string()
                } else {
                    format!("{value:02}")
                };
                let height = rems(3.75).to_pixels(w.rem_size());
                let visible_center =
                    ((TimeChooser::body_height(w) / 2. - wheel.scroll.offset().y) / height - 0.5)
                        .round()
                        .max(0.) as usize;
                let direction = match row.cmp(&visible_center) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                };
                Button::new(key(format!(
                    "time-row-{id}-{part}-{row}-{}-{}",
                    self.column, self.item
                )))
                .ghost()
                .tab_stop(false)
                .rounded_none()
                .w_full()
                .h(rems(3.75))
                .p_0()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .accessibility_label(format!(
                    "{} {}",
                    ["Hour", "Minute", "Second", "Period"][part],
                    label
                ))
                .child(if editing && row == centered {
                    String::new()
                } else {
                    label
                })
                .on_click(cx.listener(move |cell, _, w, cx| {
                    if cell
                        .time_picker
                        .as_ref()
                        .is_some_and(|picker| picker.id == id)
                    {
                        cell.step_time_part(part, direction, w, cx);
                    }
                }))
                .into_any_element()
            })
            .collect()
    }

    fn mobile_time_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let picker = self.time_picker.as_mut().unwrap();
        if picker.rem_size != w.rem_size() || picker.viewport != w.viewport_size() {
            picker.rem_size = w.rem_size();
            picker.viewport = w.viewport_size();
            for part in 0..picker.wheels.len() {
                if picker.wheels[part].scrolling {
                    let text = picker.text(part, cx);
                    picker.inputs[part].update(cx, |input, cx| input.set_value(text, w, cx));
                }
                let wheel = &mut picker.wheels[part];
                wheel.sizes = Rc::new(vec![
                    gpui_kit::size(
                        gpui_kit::px(0.),
                        rems(3.75).to_pixels(w.rem_size())
                    );
                    wheel.count()
                ]);
                wheel.scrolling = false;
                wheel.settle = None;
                picker.center(part, w, cx);
            }
        }
        let (id, focus, count) = (picker.id, picker.focus.clone(), picker.inputs.len());
        let height = TimeChooser::body_height(w);
        let columns = (0..count)
            .map(|part| {
                let picker = self.time_picker.as_ref().unwrap();
                let wheel = &picker.wheels[part];
                let scroll = wheel.scroll.clone();
                let input = picker.inputs[part].clone();
                let editing = !wheel.scrolling;
                let active = input.read(cx).focus_handle(cx).is_focused(w);
                div()
                    .id(key(format!(
                        "time-wheel-{part}-{}-{}",
                        self.column, self.item
                    )))
                    .test_support()
                    .relative()
                    .min_w_0()
                    .flex_1()
                    .max_w(rems(4.))
                    .mx(rems(0.25))
                    .h(height)
                    .when(active, |wheel| wheel.bg(cx.theme().muted))
                    .on_scroll(
                        cx.listener(move |cell, _, w, cx| cell.scroll_time_wheel(id, part, w, cx)),
                    )
                    .child(
                        gpui_kit::component::v_virtual_list(
                            cx.entity(),
                            key(format!(
                                "time-rows-{id}-{part}-{}-{}",
                                self.column, self.item
                            )),
                            wheel.sizes.clone(),
                            move |cell, range, w, cx| cell.time_wheel_rows(id, part, range, w, cx),
                        )
                        .track_scroll(&scroll)
                        .size_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(height / 2. - rems(1.5625).to_pixels(w.rem_size()))
                            .left_0()
                            .w_full()
                            .h(rems(3.125))
                            .border_t_1()
                            .border_b_1()
                            .border_color(cx.theme().muted_foreground)
                            .capture_any_mouse_down(cx.listener(
                                move |cell, event: &gpui_kit::MouseDownEvent, w, cx| {
                                    if event.button == gpui_kit::MouseButton::Left
                                        && let Some(picker) = cell
                                            .time_picker
                                            .as_mut()
                                            .filter(|picker| picker.id == id)
                                    {
                                        picker.first_pointer_center = (!picker.inputs[part]
                                            .read(cx)
                                            .focus_handle(cx)
                                            .is_focused(w))
                                        .then_some(part);
                                    }
                                },
                            ))
                            .on_mouse_up(
                                gpui_kit::MouseButton::Left,
                                cx.listener(move |cell, _, w, cx| {
                                    if let Some(picker) =
                                        cell.time_picker.as_mut().filter(|picker| picker.id == id)
                                        && picker.first_pointer_center.take() == Some(part)
                                        && picker.inputs[part].read(cx).selected_range().is_empty()
                                    {
                                        picker.inputs[part]
                                            .update(cx, |input, cx| input.select_all(w, cx));
                                    }
                                }),
                            )
                            .when(editing, |frame| {
                                frame.child(
                                    Input::new(&input)
                                        .appearance(false)
                                        .bordered(false)
                                        .id(key(format!(
                                            "time-center-{part}-{}-{}",
                                            self.column, self.item
                                        )))
                                        .aria_label(["Hour", "Minute", "Second", "Period"][part])
                                        .w_full()
                                        .h_full()
                                        .px_0()
                                        .text_sm()
                                        .text_align(gpui_kit::TextAlign::Center),
                                )
                            }),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let mut body = div()
            .flex()
            .items_center()
            .justify_center()
            .h(height)
            .min_h_0();
        for (part, column) in columns.into_iter().enumerate() {
            if part == 1 || part == 2 {
                body = body.child(div().flex_none().text_xs().child(":"));
            }
            body = body.child(column);
        }
        let window_fraction = if w.viewport_size().width > w.viewport_size().height {
            0.65
        } else {
            0.95
        };
        let width = (w.viewport_size().width * window_fraction - rems(2.).to_pixels(w.rem_size()))
            .max(gpui_kit::px(0.));
        let panel = div()
            .id(key(format!("time-picker-{}-{}", self.column, self.item)))
            .test_support()
            .track_focus(&focus)
            .flex()
            .flex_col()
            .w(width)
            .max_w(w.viewport_size().width - gpui_kit::px(16.))
            .h(height + rems(6.).to_pixels(w.rem_size()))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .rounded(cx.theme().radius)
            .shadow_lg()
            .occlude()
            .overflow_hidden()
            .capture_key_down(cx.listener(|cell, event: &gpui_kit::KeyDownEvent, w, cx| {
                match event.keystroke.key.as_str() {
                    "up" | "down" => {
                        let part = cell.time_picker.as_ref().unwrap().active_part;
                        cell.step_time_part(
                            part,
                            if event.keystroke.key == "up" { -1 } else { 1 },
                            w,
                            cx,
                        );
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                    "escape" => {
                        cell.close_time_picker(w, cx);
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                    _ => (),
                }
            }))
            .child(
                div()
                    .h(rems(2.375))
                    .flex_none()
                    .px(rems(0.3125))
                    .flex()
                    .items_center()
                    .border_b_2()
                    .border_color(gpui_kit::rgb(0x33B5E5))
                    .text_size(rems(1.25))
                    .text_color(gpui_kit::rgb(0x33B5E5))
                    .child("Set time"),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .px(rems(0.75))
                    .gap(rems(0.25))
                    .child(
                        Button::new(key(format!(
                            "time-picker-clear-{}-{}",
                            self.column, self.item
                        )))
                        .ghost()
                        .text_sm()
                        .text_color(mobile_date_accent())
                        .w(rems(4.))
                        .min_w_0()
                        .label("Clear")
                        .on_click(cx.listener(|cell, _, w, cx| cell.set_time_picker(true, w, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new(key(format!(
                            "time-picker-cancel-{}-{}",
                            self.column, self.item
                        )))
                        .ghost()
                        .text_sm()
                        .text_color(mobile_date_accent())
                        .w(rems(4.))
                        .min_w_0()
                        .label("Cancel")
                        .on_click(cx.listener(|cell, _, w, cx| cell.close_time_picker(w, cx))),
                    )
                    .child(
                        Button::new(key(format!(
                            "time-picker-set-{}-{}",
                            self.column, self.item
                        )))
                        .ghost()
                        .text_sm()
                        .text_color(mobile_date_accent())
                        .w(rems(4.))
                        .min_w_0()
                        .label("Set")
                        .on_click(cx.listener(|cell, _, w, cx| cell.set_time_picker(false, w, cx))),
                    ),
            );
        let close_owner = cx.weak_entity();
        let set_owner = close_owner.clone();
        gpui_kit::base::Dialog::new(cx)
            .layer(gpui_kit::base::POPUP_PRIORITY, true)
            .focus_handle(self.calendar_focus.clone())
            .accessibility_label("Set time")
            .open(true)
            .on_open_change(move |shown, _, w, cx| {
                if !shown {
                    let _ = close_owner.update(cx, |cell, cx| {
                        if cell
                            .time_picker
                            .as_ref()
                            .is_some_and(|picker| picker.id == id)
                        {
                            cell.close_time_picker(w, cx);
                        }
                    });
                }
            })
            .on_ok(move |_, w, cx| {
                let _ = set_owner.update(cx, |cell, cx| {
                    if cell
                        .time_picker
                        .as_ref()
                        .is_some_and(|picker| picker.id == id)
                    {
                        cell.set_time_picker(false, w, cx);
                    }
                });
                true
            })
            .backdrop(div().size_full().bg(cx.theme().overlay.alpha(0.6)))
            .popup(panel)
            .into_any_element()
    }

    fn mobile_date_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let calendar = self.calendar.as_ref().unwrap().clone();
        let candidate = calendar.read(cx).date().start().unwrap();
        let year_view = calendar.read(cx).view() == CalendarView::Year;
        let mut panel = div()
            .id(key(format!("date-picker-{}-{}", self.column, self.item)))
            .test_support()
            .flex()
            .flex_col()
            .w(rems(18.125)
                .to_pixels(w.rem_size())
                .min(w.viewport_size().width - gpui_kit::px(16.)))
            .h(rems(36.5625)
                .to_pixels(w.rem_size())
                .min(w.viewport_size().height - gpui_kit::px(16.)))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .rounded(cx.theme().radius_lg)
            .shadow_lg()
            .occlude()
            .overflow_hidden()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::base::actions::SelectUp, _, cx| {
                    if cell.move_date_year_cursor(-1, cx) {
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::base::actions::SelectDown, _, cx| {
                    if cell.move_date_year_cursor(1, cx) {
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::base::actions::Confirm, w, cx| {
                    if cell.confirm_date_year(w, cx) {
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::base::actions::Cancel, w, cx| {
                    cell.close_date_picker(w, cx);
                    cx.stop_propagation();
                }),
            )
            // Enter belongs to the chooser until it closes, never outer Apply.
            .capture_action(cx.listener(
                move |cell, _: &gpui_kit::component::input::Enter, w, cx| {
                    if !year_view {
                        cell.set_date_picker(false, w, cx);
                        cx.stop_propagation();
                    }
                },
            ))
            .child(
                div()
                    .id(key(format!(
                        "date-picker-header-{}-{}",
                        self.column, self.item
                    )))
                    .test_support()
                    .flex()
                    .flex_col()
                    .px_6()
                    .pt_4()
                    .pb(rems(1.125))
                    .bg(mobile_date_accent())
                    .text_color(cx.theme().danger_foreground)
                    .child(
                        Button::new(key(format!(
                            "date-picker-year-{}-{}",
                            self.column, self.item
                        )))
                        .ghost()
                        .w_full()
                        .h(rems(2.1875))
                        .my(rems(-0.5))
                        .px_0()
                        .justify_start()
                        .text_color(if year_view {
                            cx.theme().danger_foreground
                        } else {
                            cx.theme().danger_foreground.opacity(0.7)
                        })
                        .child(
                            div()
                                .id(key(format!(
                                    "date-picker-year-caption-{}-{}",
                                    self.column, self.item
                                )))
                                .test_support()
                                .w_full()
                                .text_left()
                                .text_size(rems(1.))
                                .font_medium()
                                .line_height(rems(1.1875))
                                .text_color(if year_view {
                                    cx.theme().danger_foreground
                                } else {
                                    cx.theme().danger_foreground.opacity(0.7)
                                })
                                .child(
                                    candidate
                                        .year()
                                        .to_string()
                                        .test_text(candidate.year().to_string()),
                                ),
                        )
                        .accessibility_label("Choose year")
                        .on_click(cx.listener(|cell, _, w, cx| cell.show_date_years(w, cx))),
                    )
                    .child(
                        Button::new(key(format!(
                            "date-picker-day-{}-{}",
                            self.column, self.item
                        )))
                        .ghost()
                        .w_full()
                        .h(rems(2.5))
                        .py_0()
                        .px_0()
                        .justify_start()
                        .text_color(if year_view {
                            cx.theme().danger_foreground.opacity(0.7)
                        } else {
                            cx.theme().danger_foreground
                        })
                        .child(
                            div()
                                .id(key(format!(
                                    "date-picker-day-caption-{}-{}",
                                    self.column, self.item
                                )))
                                .test_support()
                                .w_full()
                                .text_left()
                                .text_size(rems(2.125))
                                .line_height(rems(2.5))
                                .font_medium()
                                .text_color(if year_view {
                                    cx.theme().danger_foreground.opacity(0.7)
                                } else {
                                    cx.theme().danger_foreground
                                })
                                .child(
                                    candidate
                                        .strftime("%a, %b %-d")
                                        .to_string()
                                        .test_text(candidate.strftime("%a, %b %-d").to_string()),
                                ),
                        )
                        .accessibility_label("Choose day")
                        .on_click(cx.listener(|cell, _, w, cx| cell.show_date_days(w, cx))),
                    ),
            );
        if year_view {
            let years = self.calendar_years.as_mut().unwrap();
            years.layout(candidate.year() as i32, w.rem_size(), w.viewport_size());
            let focus = years.focus.clone();
            let scroll = years.scroll.clone();
            let sizes = years.sizes.clone();
            panel = panel.child(
                div()
                    .id(key(format!(
                        "date-picker-years-{}-{}",
                        self.column, self.item
                    )))
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .track_focus(&focus)
                    .role(Role::List)
                    .aria_label("Choose year")
                    .key_context("List")
                    .child(
                        gpui_kit::component::v_virtual_list(
                            cx.entity(),
                            key(format!(
                                "date-picker-year-scroll-{}-{}",
                                self.column, self.item
                            )),
                            sizes,
                            |cell, range, w, cx| cell.date_year_rows(range, w, cx),
                        )
                        .track_scroll(&scroll),
                    ),
            );
        } else if let Some(boundary) = self.boundary_date_month(cx) {
            panel = panel.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .pt(rems(0.375))
                    .child(boundary),
            );
        } else {
            let month = calendar.read(cx).current_month();
            let year = calendar.read(cx).current_year();
            let month_name = [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ][month as usize - 1];
            let controls = calendar.clone();
            let selection_id = key(format!(
                "date-picker-selection-{}-{}",
                self.column, self.item
            ));
            panel = panel.child(
                div()
                    .id(key(format!(
                        "date-picker-month-{}-{}",
                        self.column, self.item
                    )))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_3()
                    .pt(rems(0.375))
                    .child(
                        gpui_kit::base::Calendar::new(
                            key(format!(
                                "date-picker-calendar-{}-{}",
                                self.column, self.item
                            )),
                            &calendar,
                        )
                        .label(move |kind, value| match kind {
                            CalendarItemKind::MonthToggle => format!("{month_name} {year}").into(),
                            CalendarItemKind::Weekday => {
                                ["S", "M", "T", "W", "T", "F", "S"][value as usize].into()
                            }
                            _ => value.to_string().into(),
                        })
                        .item(move |item, state, _, cx| match state.kind() {
                            CalendarItemKind::Previous | CalendarItemKind::Next => {
                                let previous = state.kind() == CalendarItemKind::Previous;
                                let controls = controls.clone();
                                Button::new(if previous {
                                    "date-picker-prev"
                                } else {
                                    "date-picker-next"
                                })
                                .ghost()
                                .icon(if previous {
                                    IconName::ChevronLeft
                                } else {
                                    IconName::ChevronRight
                                })
                                .accessibility_label(if previous {
                                    "Previous month"
                                } else {
                                    "Next month"
                                })
                                .min_w(rems(2.75))
                                .min_h(rems(3.5))
                                .disabled(if previous {
                                    year == 1 && month == 1
                                } else {
                                    year == 9999 && month == 12
                                })
                                .on_click(move |_, _, cx| {
                                    controls.update(cx, |calendar, cx| {
                                        if previous {
                                            calendar.prev_month();
                                        } else {
                                            calendar.next_month();
                                        }
                                        cx.notify();
                                    })
                                })
                                .into_any_element()
                            }
                            CalendarItemKind::YearToggle => div().size_0().into_any_element(),
                            CalendarItemKind::MonthToggle => div()
                                .text_sm()
                                .child(format!("{month_name} {year}"))
                                .into_any_element(),
                            CalendarItemKind::Day if state.is_muted() => {
                                div().w(rems(2.25)).h(rems(2.5)).into_any_element()
                            }
                            CalendarItemKind::Day if state.is_active() => item
                                .clear_children()
                                .relative()
                                .w(rems(2.25))
                                .h(rems(2.5))
                                .child(date_selection_circle(selection_id.clone()))
                                .child(
                                    div()
                                        .relative()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .text_color(cx.theme().danger_foreground)
                                        .child(
                                            candidate
                                                .day()
                                                .to_string()
                                                .test_text(candidate.day().to_string()),
                                        ),
                                )
                                .into_any_element(),
                            _ => item
                                .w(rems(2.25))
                                .h(if state.kind() == CalendarItemKind::Weekday {
                                    rems(2.25)
                                } else {
                                    rems(2.5)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .text_xs()
                                .when(state.kind() == CalendarItemKind::Weekday, |item| {
                                    item.text_xs().text_color(cx.theme().muted_foreground)
                                })
                                .when(state.is_today() && !state.is_active(), |item| {
                                    item.text_color(mobile_date_accent())
                                })
                                .when(
                                    !state.is_active() && state.kind() == CalendarItemKind::Day,
                                    |item| item.hover(|item| item.bg(cx.theme().accent)),
                                )
                                .into_any_element(),
                        })
                        .w_full(),
                    ),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .items_end()
                .px_6()
                .pt(rems(0.3125))
                .pb(rems(0.3125))
                .child(
                    Button::new(key(format!(
                        "date-picker-set-{}-{}",
                        self.column, self.item
                    )))
                    .ghost()
                    .min_w(rems(4.))
                    .min_h(rems(3.))
                    .text_color(mobile_date_accent())
                    .label("Set")
                    .disabled(!self.editable || self.blocked)
                    .on_click(cx.listener(|cell, _, w, cx| cell.set_date_picker(false, w, cx))),
                )
                .child(
                    Button::new(key(format!(
                        "date-picker-cancel-{}-{}",
                        self.column, self.item
                    )))
                    .ghost()
                    .min_w(rems(4.))
                    .min_h(rems(3.))
                    .text_color(mobile_date_accent())
                    .label("Cancel")
                    .on_click(cx.listener(|cell, _, w, cx| cell.close_date_picker(w, cx))),
                )
                .child(
                    Button::new(key(format!(
                        "date-picker-clear-{}-{}",
                        self.column, self.item
                    )))
                    .ghost()
                    .min_w(rems(4.))
                    .min_h(rems(3.))
                    .text_color(mobile_date_accent())
                    .label("Clear")
                    .disabled(!self.editable || self.blocked)
                    .on_click(cx.listener(|cell, _, w, cx| cell.set_date_picker(true, w, cx))),
                ),
        );
        let close_owner = cx.weak_entity();
        let set_owner = close_owner.clone();
        gpui_kit::base::Dialog::new(cx)
            // The parent cell Popover is priority100. Keep this existing modal
            // host above it while preserving the outer editor beneath the dim.
            .layer(gpui_kit::base::POPUP_PRIORITY, true)
            .focus_handle(self.calendar_focus.clone())
            .accessibility_label("Choose date")
            .open(self.calendar_open)
            .on_open_change(move |shown, _, w, cx| {
                if !shown {
                    let _ = close_owner.update(cx, |cell, cx| cell.close_date_picker(w, cx));
                }
            })
            .on_ok(move |_, w, cx| {
                let _ = set_owner.update(cx, |cell, cx| cell.set_date_picker(false, w, cx));
                true
            })
            .backdrop(div().size_full().bg(cx.theme().overlay.alpha(0.6)))
            .popup(panel)
            .into_any_element()
    }

    fn date_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_date_inputs(w, cx);
        let owner = cx.weak_entity();
        let calendar_owner = owner.clone();
        let calendar = self.calendar.as_ref().unwrap().clone();
        let desktop_owner = owner.clone();
        let popup = Popover::new(key(format!("date-calendar-{}-{}", self.column, self.item)))
            .open(self.calendar_open)
            .on_open_change(move |shown, w, cx| {
                let _ = calendar_owner.update(cx, |cell, cx| {
                    cell.calendar_open = *shown;
                    if *shown {
                        cell.refresh_date_calendar(w, cx);
                        let date = Date::Single(
                            date_key(&cell.input.read(cx).value())
                                .and_then(|value| value.parse().ok()),
                        );
                        cell.calendar
                            .as_ref()
                            .unwrap()
                            .update(cx, |calendar, cx| calendar.set_date(date, w, cx));
                    }
                    cx.notify();
                });
            })
            .trigger(
                Button::new(key(format!(
                    "date-calendar-button-{}-{}",
                    self.column, self.item
                )))
                .icon(IconName::Calendar)
                .xsmall()
                .ghost()
                .accessibility_label("Choose date")
                .disabled(!self.editable || self.blocked)
                .when(self.presentation.is_touch(), |button| {
                    button.min_w(rems(2.75)).min_h(rems(2.75))
                }),
            )
            .content(move |_, _, cx| {
                let Date::Single(Some(monday)) = Date::Single("2026-11-30".parse().ok()) else {
                    unreachable!()
                };
                desktop_owner
                    .update(cx, |cell, cx| cell.boundary_date_month(cx))
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| {
                        Calendar::new(&calendar)
                            .first_day_of_week(monday.weekday())
                            .into_any_element()
                    })
            });
        let mut panel = div()
            .id(key(format!("date-editor-{}-{}", self.column, self.item)))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .when(self.presentation.is_touch(), |panel| {
                panel.track_focus(&self.focus)
            })
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w((w.viewport_size().width - gpui_kit::px(16.)).min(gpui_kit::px(360.)))
            .max_h(gpui_kit::px(380.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.cancel(w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Enter, w, cx| {
                    if !cell.calendar_open && cell.time_picker.is_none() {
                        cell.apply_date(false, w, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(rems(0.375))
                    .child(div().text_sm().line_height(rems(1.)).child("Date"))
                    .child(if self.presentation.is_touch() {
                        let raw = self.input.read(cx).value();
                        Button::new(key(format!("date-input-{}-{}", self.column, self.item)))
                            .outline()
                            .w_full()
                            .h(rems(2.75))
                            .justify_start()
                            .accessibility_label(format!(
                                "Date: {}",
                                if raw.is_empty() {
                                    "Empty"
                                } else {
                                    raw.as_ref()
                                }
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .w_full()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .child(raw.clone().test_text(raw)),
                                    )
                                    .child(
                                        gpui_kit::component::Icon::new(IconName::ChevronDown)
                                            .size_4(),
                                    ),
                            )
                            .disabled(!self.editable || self.blocked)
                            .on_click(cx.listener(|cell, _, w, cx| cell.open_date_picker(w, cx)))
                            .into_any_element()
                    } else {
                        Input::new(&self.input)
                            .small()
                            .id(key(format!("date-input-{}-{}", self.column, self.item)))
                            .aria_label("Date")
                            .disabled(!self.editable || self.blocked)
                            .suffix(popup)
                            .when(self.presentation.is_touch(), |input| input.large())
                            .map(|input| {
                                Styled::h(
                                    input,
                                    rems(if self.presentation.is_touch() {
                                        2.75
                                    } else {
                                        1.375
                                    }),
                                )
                            })
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(rems(0.375))
                    .child(
                        div()
                            .text_sm()
                            .line_height(rems(1.))
                            .child("Time (optional, Australia/Brisbane)"),
                    )
                    .child(
                        if self.presentation.is_touch()
                            && self.binding.has_local_clock()
                            && !self.time_text_fallback
                        {
                            let raw = self.time_input.as_ref().unwrap().read(cx).value();
                            Button::new(key(format!("date-time-{}-{}", self.column, self.item)))
                                .outline()
                                .w_full()
                                .h(rems(2.75))
                                .justify_start()
                                .accessibility_label(format!(
                                    "Time (optional, Australia/Brisbane): {}",
                                    if raw.is_empty() {
                                        "Empty".into()
                                    } else {
                                        time_trigger_caption(&raw, self.time_trigger_cycle)
                                    }
                                ))
                                .disabled(!self.editable || self.blocked)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .w_full()
                                        .min_w_0()
                                        .child(div().min_w_0().truncate().child(
                                            time_trigger_caption(&raw, self.time_trigger_cycle),
                                        ))
                                        .child(
                                            gpui_kit::component::Icon::new(IconName::ChevronDown)
                                                .size_4(),
                                        ),
                                )
                                .on_click(
                                    cx.listener(|cell, _, w, cx| cell.open_time_picker(w, cx)),
                                )
                                .into_any_element()
                        } else {
                            Input::new(self.time_input.as_ref().unwrap())
                                .small()
                                .id(key(format!("date-time-{}-{}", self.column, self.item)))
                                .aria_label("Time (optional, Australia/Brisbane)")
                                .disabled(!self.editable || self.blocked)
                                .when(self.presentation.is_touch(), |input| input.large())
                                .map(|input| {
                                    Styled::h(
                                        input,
                                        rems(if self.presentation.is_touch() {
                                            2.75
                                        } else {
                                            1.375
                                        }),
                                    )
                                })
                                .into_any_element()
                        },
                    ),
            );
        if self.accepted_revision() > self.baseline {
            let message = format!(
                "Changed while you were editing. Latest saved: {}. Your draft is unchanged.",
                self.accepted_date()
                    .map_or("Empty".into(), |value| date_summary(
                        Some(value),
                        &self.binding.user_presentation()
                    ))
            );
            panel = panel.child(
                div()
                    .id(key(format!("date-changed-{}-{}", self.column, self.item)))
                    .role(Role::Status)
                    .test_support()
                    .text_sm()
                    .child(message.clone().test_text(message)),
            );
        }
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!("date-error-{}-{}", self.column, self.item)))
                    .role(Role::Alert)
                    .test_support()
                    .text_color(cx.theme().danger)
                    .text_sm()
                    .child(error.clone()),
            );
        }
        let panel = panel.child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .gap_2()
                .child(
                    Button::new(key(format!("date-apply-{}-{}", self.column, self.item)))
                        .label("Apply")
                        .disabled(!self.editable || self.blocked)
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .when(self.presentation.is_touch(), |button| {
                            button.min_h(rems(2.75))
                        })
                        .on_click(cx.listener(|cell, _, w, cx| cell.apply_date(false, w, cx))),
                )
                .child(
                    Button::new(key(format!("date-clear-{}-{}", self.column, self.item)))
                        .label("Clear value")
                        .disabled(!self.editable || self.blocked)
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .when(self.presentation.is_touch(), |button| {
                            button.min_h(rems(2.75))
                        })
                        .on_click(cx.listener(|cell, _, w, cx| cell.apply_date(true, w, cx))),
                )
                .child(
                    Button::new(key(format!("date-cancel-{}-{}", self.column, self.item)))
                        .label("Cancel")
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .when(self.presentation.is_touch(), |button| {
                            button.min_h(rems(2.75))
                        })
                        .on_click(move |_, w, cx| {
                            let _ = owner.update(cx, |cell, cx| cell.discard_scalar(w, cx));
                        }),
                ),
        );
        if self.presentation.is_touch() && self.calendar_open {
            panel
                .child(self.mobile_date_picker(w, cx))
                .into_any_element()
        } else if self.presentation.is_touch() && self.time_picker.is_some() {
            panel
                .child(self.mobile_time_picker(w, cx))
                .into_any_element()
        } else {
            panel.into_any_element()
        }
    }

    fn resize_long_text(
        &mut self,
        drag: &LongTextResize,
        y: gpui_kit::Pixels,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if drag.owner != cx.entity_id()
            || drag.visit != self.long_text_visit
            || !self.editing
            || !self.editable
            || self.blocked
            || self.kind != ColumnKind::LongText
        {
            return;
        }
        let Some((start, height)) = drag.start.get() else {
            return;
        };
        let height = (height + (y - start.y) / w.rem_size()).max(0.875);
        if self.long_text_height != height {
            self.long_text_height = height;
            cx.notify();
        }
    }
    fn long_text_grip(&self, cx: &mut Context<Self>) -> AnyElement {
        use gpui_kit::{Axis, Empty, base::HandleEdge, component::resize_handle};
        let drag = LongTextResize {
            owner: cx.entity_id(),
            visit: self.long_text_visit,
            start: self.long_text_resize_start.clone(),
        };
        let start = drag.start.clone();
        let height = self.long_text_height;
        let owner = cx.weak_entity();
        let touch_owner = owner.clone();
        let touch_drag = drag.clone();
        div()
            .absolute()
            .right_0()
            .bottom_0()
            .size(rems(0.875))
            .child(
                resize_handle(
                    key(format!("long-text-grip-{}-{}", self.column, self.item)),
                    Axis::Vertical,
                )
                .inside(HandleEdge::Trailing)
                .capture_any_mouse_down(move |event, _, _| {
                    if event.button == gpui_kit::MouseButton::Left {
                        start.set(Some((event.position, height)));
                    }
                })
                .with_appearance(Rc::new(|_, _, cx| {
                    let color = cx.theme().muted_foreground;
                    Some(
                        gpui_kit::canvas(
                            |_, _, _| (),
                            move |bounds, _, w, _| {
                                let unit = rems(0.1875).to_pixels(w.rem_size());
                                let stroke = rems(0.0625).to_pixels(w.rem_size());
                                let mut path = gpui_kit::PathBuilder::stroke(stroke);
                                for length in [unit, unit * 2., unit * 3.] {
                                    path.move_to(gpui_kit::point(
                                        bounds.right() - length,
                                        bounds.bottom() - stroke,
                                    ));
                                    path.line_to(gpui_kit::point(
                                        bounds.right() - stroke,
                                        bounds.bottom() - length,
                                    ));
                                }
                                if let Ok(path) = path.build() {
                                    w.paint_path(path, color);
                                }
                            },
                        )
                        .absolute()
                        .right_0()
                        .bottom_0()
                        .size(rems(0.75))
                        .into_any_element(),
                    )
                }))
                .on_drag(drag, move |drag, _, w, cx| {
                    let _ = owner.update(cx, |cell, cx| {
                        cell.resize_long_text(drag, w.mouse_position().y, w, cx)
                    });
                    cx.new(|_| Empty)
                }),
            )
            .child(
                gpui_kit::canvas(
                    |bounds, w, _| w.insert_hitbox(bounds, gpui_kit::HitboxBehavior::Normal),
                    move |_, hitbox, w, _| {
                        let owner = touch_owner.clone();
                        let drag = touch_drag.clone();
                        w.on_mouse_event(move |event: &gpui_kit::TouchDragEvent, phase, w, cx| {
                            if !phase.bubble() {
                                return;
                            }
                            let _ = owner.update(cx, |cell, cx| {
                                if drag.owner != cx.entity_id()
                                    || drag.visit != cell.long_text_visit
                                    || !cell.editing
                                    || !cell.editable
                                    || cell.blocked
                                {
                                    return;
                                }
                                if event.phase == gpui_kit::TouchPhase::Started {
                                    drag.start.set(None);
                                    if w.default_prevented() || !hitbox.is_hovered(w) {
                                        return;
                                    }
                                    drag.start
                                        .set(Some((event.start_position, cell.long_text_height)));
                                    w.prevent_default();
                                }
                                if !drag
                                    .start
                                    .get()
                                    .is_some_and(|(start, _)| start == event.start_position)
                                {
                                    return;
                                }
                                cx.stop_propagation();
                                match event.phase {
                                    gpui_kit::TouchPhase::Started | gpui_kit::TouchPhase::Moved => {
                                        cell.resize_long_text(&drag, event.position.y, w, cx)
                                    }
                                    gpui_kit::TouchPhase::Ended => {
                                        cell.resize_long_text(&drag, event.position.y, w, cx);
                                        drag.start.set(None);
                                    }
                                    gpui_kit::TouchPhase::Cancelled => drag.start.set(None),
                                }
                            });
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }
    fn move_color_well(
        &mut self,
        id: gpui_kit::EntityId,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing || !self.editable || self.blocked {
            return;
        }
        let Some(picker) = self
            .color_picker
            .as_mut()
            .filter(|p| p.state.entity_id() == id)
        else {
            return;
        };
        let bounds = picker.well_bounds.get();
        if bounds.size.width <= gpui_kit::px(0.) || bounds.size.height <= gpui_kit::px(0.) {
            return;
        }
        picker.hsv[1] = ((position.x - bounds.left()) / bounds.size.width * 100.).clamp(0., 100.);
        picker.hsv[2] =
            (100. - (position.y - bounds.top()) / bounds.size.height * 100.).clamp(0., 100.);
        let color = hsv_color(picker.hsv);
        picker
            .state
            .update(cx, |state, cx| state.set_value(color, w, cx));
        self.refresh_color_manual(w, cx);
        self.commit_color_raw(id, w, cx);
    }
    fn color_well(&self, cx: &mut Context<Self>) -> AnyElement {
        let picker = self.color_picker.as_ref().unwrap();
        let id = picker.state.entity_id();
        let hsv = picker.hsv;
        let bounds = picker.well_bounds.clone();
        let owner = cx.weak_entity();
        let white: gpui_kit::Hsla = gpui_kit::rgb(0xffffff).into();
        let black: gpui_kit::Hsla = gpui_kit::rgb(0).into();
        div()
            .id(key(format!("color-well-{}-{}", self.column, self.item)))
            .test_support()
            .track_focus(&picker.focus[0])
            .tab_stop(true)
            .role(Role::Slider)
            .aria_label("Color well")
            .relative()
            .w_full()
            .h(rems(8.602))
            .overflow_hidden()
            .bg(gpui_kit::linear_gradient(
                90.,
                gpui_kit::linear_color_stop(white, 0.),
                gpui_kit::linear_color_stop(hsv_color([hsv[0], 100., 100.]), 1.),
            ))
            .child(div().absolute().inset_0().bg(gpui_kit::linear_gradient(
                180.,
                gpui_kit::linear_color_stop(black.alpha(0.), 0.),
                gpui_kit::linear_color_stop(black, 1.),
            )))
            .child(
                div()
                    .absolute()
                    .left(gpui_kit::relative(hsv[1] / 100.))
                    .top(gpui_kit::relative(1. - hsv[2] / 100.))
                    .ml(rems(-0.375))
                    .mt(rems(-0.375))
                    .size(rems(0.75))
                    .rounded_full()
                    .border_2()
                    .border_color(white)
                    .shadow_sm(),
            )
            .on_key_down(
                cx.listener(move |cell, event: &gpui_kit::KeyDownEvent, w, cx| {
                    let Some(p) = cell
                        .color_picker
                        .as_ref()
                        .filter(|p| p.state.entity_id() == id)
                    else {
                        return;
                    };
                    if !p.focus[0].is_focused(w) {
                        return;
                    }
                    let bounds = p.well_bounds.get();
                    let mut pos = gpui_kit::point(
                        bounds.left() + bounds.size.width * (p.hsv[1] / 100.),
                        bounds.top() + bounds.size.height * (1. - p.hsv[2] / 100.),
                    );
                    let step = gpui_kit::px(if event.keystroke.modifiers.control {
                        20.
                    } else {
                        1.
                    });
                    match event.keystroke.key.as_str() {
                        "left" => pos.x -= step,
                        "right" => pos.x += step,
                        "up" => pos.y -= step,
                        "down" => pos.y += step,
                        _ => return,
                    }
                    cell.move_color_well(id, pos, w, cx);
                    cx.stop_propagation();
                    w.prevent_default();
                }),
            )
            .child(
                gpui_kit::canvas(
                    move |rect, w, _| {
                        bounds.set(rect);
                        w.insert_hitbox(rect, gpui_kit::HitboxBehavior::Normal)
                    },
                    move |_, hit, w, _| {
                        let down = owner.clone();
                        let hit_down = hit.clone();
                        w.on_mouse_event(move |event: &gpui_kit::MouseDownEvent, phase, w, cx| {
                            if !phase.bubble()
                                || event.button != gpui_kit::MouseButton::Left
                                || !hit_down.is_hovered(w)
                            {
                                return;
                            }
                            let _ = down.update(cx, |cell, cx| {
                                if let Some(p) = cell
                                    .color_picker
                                    .as_mut()
                                    .filter(|p| p.state.entity_id() == id)
                                {
                                    p.drag = Some(event.position);
                                    p.focus[0].focus(w, cx);
                                }
                                cell.move_color_well(id, event.position, w, cx);
                            });
                            w.prevent_default();
                            cx.stop_propagation();
                        });
                        let moved = owner.clone();
                        w.on_mouse_event(move |event: &gpui_kit::MouseMoveEvent, phase, w, cx| {
                            if !phase.bubble() || !event.dragging() {
                                return;
                            }
                            let _ =
                                moved.update(cx, |cell, cx| {
                                    if cell.color_picker.as_ref().is_some_and(|p| {
                                        p.state.entity_id() == id && p.drag.is_some()
                                    }) {
                                        cell.move_color_well(id, event.position, w, cx);
                                        cx.stop_propagation();
                                    }
                                });
                        });
                        let up = owner.clone();
                        w.on_mouse_event(move |_: &gpui_kit::MouseUpEvent, phase, _, cx| {
                            if phase.bubble() {
                                let _ = up.update(cx, |cell, _| {
                                    if let Some(p) = cell
                                        .color_picker
                                        .as_mut()
                                        .filter(|p| p.state.entity_id() == id)
                                    {
                                        p.drag = None;
                                    }
                                });
                            }
                        });
                        let touch = owner.clone();
                        w.on_mouse_event(move |event: &gpui_kit::TouchDragEvent, phase, w, cx| {
                            if !phase.bubble() {
                                return;
                            }
                            let _ = touch.update(cx, |cell, cx| {
                                let Some(p) = cell
                                    .color_picker
                                    .as_mut()
                                    .filter(|p| p.state.entity_id() == id)
                                else {
                                    return;
                                };
                                if !cell.editing || !cell.editable || cell.blocked {
                                    return;
                                }
                                if event.phase == gpui_kit::TouchPhase::Started {
                                    if w.default_prevented() || !hit.is_hovered(w) {
                                        return;
                                    }
                                    p.drag = Some(event.start_position);
                                    p.focus[0].focus(w, cx);
                                    w.prevent_default();
                                }
                                if p.drag != Some(event.start_position) {
                                    return;
                                }
                                cx.stop_propagation();
                                match event.phase {
                                    gpui_kit::TouchPhase::Started | gpui_kit::TouchPhase::Moved => {
                                        cell.move_color_well(id, event.position, w, cx)
                                    }
                                    gpui_kit::TouchPhase::Ended => {
                                        cell.move_color_well(id, event.position, w, cx);
                                        if let Some(p) = cell.color_picker.as_mut() {
                                            p.drag = None;
                                        }
                                    }
                                    gpui_kit::TouchPhase::Cancelled => p.drag = None,
                                }
                            });
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }
    fn desktop_color_picker(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let picker = self.color_picker.as_ref().unwrap();
        let id = picker.state.entity_id();
        let chosen = picker.state.read(cx).value().unwrap();
        let format = picker.format;
        let inputs = picker.inputs.clone();
        let hue = picker.channels[0].clone();
        let huefocus = picker.focus[1].clone();
        let formatfocus = picker.focus[2].clone();
        let reverse = 1. - picker.hsv[0] / 360.;
        let dark = cx.theme().is_dark();
        let background: gpui_kit::Hsla =
            gpui_kit::rgb(if dark { 0x3b3b3b } else { 0xffffff }).into();
        let border: gpui_kit::Hsla = gpui_kit::rgb(if dark { 0x858585 } else { 0xbfbfbf }).into();
        let foreground: gpui_kit::Hsla = gpui_kit::rgb(if dark { 0xffffff } else { 0 }).into();
        let well = self.color_well(cx);
        let eye = self.binding.has_screen_color_picker();
        let picking = self.color_picker.as_ref().unwrap().screen_pick.is_some();
        div()
            .id(key(format!("color-desktop-{}-{}", self.column, self.item)))
            .test_support()
            .role(Role::Dialog)
            .aria_label("Color picker")
            .occlude()
            .w(rems(14.5))
            .h(rems(15.625))
            .border_1()
            .border_color(border)
            .bg(background)
            .text_color(foreground)
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::base::actions::Cancel, w, cx| {
                    cell.escape_color_picker(w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_key_down(
                cx.listener(move |cell, event: &gpui_kit::KeyDownEvent, w, cx| {
                    if !cell
                        .color_picker
                        .as_ref()
                        .is_some_and(|p| p.state.entity_id() == id)
                    {
                        return;
                    }
                    match event.keystroke.key.as_str() {
                        "enter" => cell.close_color_picker(w, cx),
                        "tab" => {
                            let p = cell.color_picker.as_ref().unwrap();
                            let mut handles = vec![p.focus[0].clone(), p.focus[1].clone()];
                            if eye {
                                handles.push(p.state.read(cx).focus_handle(cx));
                            }
                            handles.extend(
                                p.inputs
                                    .iter()
                                    .take(if p.format == 2 { 1 } else { 3 })
                                    .map(|i| i.read(cx).focus_handle(cx)),
                            );
                            handles.push(p.focus[2].clone());
                            let current = handles.iter().position(|h| h.is_focused(w));
                            let count = handles.len();
                            let next = if event.keystroke.modifiers.shift {
                                current.map_or(count - 1, |i| (i + count - 1) % count)
                            } else {
                                current.map_or(0, |i| (i + 1) % count)
                            };
                            handles[next].focus(w, cx);
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                    w.prevent_default();
                }),
            )
            .child(well)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(rems(2.5625))
                    .mt(rems(0.3125))
                    .child(
                        gpui_kit::base::Button::new(key(format!(
                            "color-eye-{}-{}",
                            self.column, self.item
                        )))
                        .accessibility_label("Eyedropper")
                        .track_focus(
                            &self
                                .color_picker
                                .as_ref()
                                .unwrap()
                                .state
                                .read(cx)
                                .focus_handle(cx),
                        )
                        .disabled(!eye || picking)
                        .when(!eye, |b| b.invisible())
                        .size(rems(2.))
                        .ml(rems(0.29))
                        .p(rems(0.375))
                        .child(
                            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Pipette)
                                .size(rems(1.25)),
                        )
                        .on_click(
                            cx.listener(move |cell, _, w, cx| cell.pick_screen_color(id, w, cx)),
                        ),
                    )
                    .child(
                        div()
                            .size(rems(2.))
                            .ml(rems(0.29))
                            .rounded_full()
                            .border_1()
                            .border_color(border)
                            .bg(chosen),
                    )
                    .child(
                        div()
                            .capture_key_down(cx.listener(
                                move |cell, event: &gpui_kit::KeyDownEvent, w, cx| {
                                    let Some(picker) = cell
                                        .color_picker
                                        .as_ref()
                                        .filter(|p| p.state.entity_id() == id)
                                    else {
                                        return;
                                    };
                                    if !picker.focus[1].is_focused(w) {
                                        return;
                                    }
                                    let direction = match event.keystroke.key.as_str() {
                                        "left" => -1.,
                                        "right" => 1.,
                                        "up" | "down" | "home" | "end" => 0.,
                                        _ => return,
                                    };
                                    if direction != 0. {
                                        let width = picker.channels[0].read(cx).bounds().size.width;
                                        if width > gpui_kit::px(0.) {
                                            let delta = gpui_kit::px(
                                                if event.keystroke.modifiers.control {
                                                    20.
                                                } else {
                                                    1.
                                                },
                                            ) / width
                                                * 360.
                                                * direction;
                                            let value =
                                                (picker.channels[0].read(cx).value().start()
                                                    + delta)
                                                    .clamp(0., 360.);
                                            picker.channels[0].update(cx, |state, cx| {
                                                state.set_value(value, w, cx)
                                            });
                                            cell.sync_color_channels(id, w, cx);
                                        }
                                    }
                                    cx.stop_propagation();
                                    w.prevent_default();
                                },
                            ))
                            .child(
                                gpui_kit::base::Slider::new(&hue)
                                    .accessibility_label("Hue")
                                    .track_focus(&huefocus)
                                    .w(rems(8.125))
                                    .h(rems(1.))
                                    .ml(rems(0.87))
                                    .child(
                                        gpui_kit::base::SliderTrack::new(&hue)
                                            .relative()
                                            .w_full()
                                            .h(rems(0.75))
                                            .child(
                                                gpui_kit::base::SliderIndicator::new(&hue)
                                                    .absolute()
                                                    .inset_0(),
                                            )
                                            .child(div().absolute().inset_0().flex().children(
                                                (0..6).map(|part| {
                                                    div().flex_1().h_full().bg(
                                                        gpui_kit::linear_gradient(
                                                            90.,
                                                            gpui_kit::linear_color_stop(
                                                                hsv_color([
                                                                    360. - part as f32 * 60.,
                                                                    100.,
                                                                    100.,
                                                                ]),
                                                                0.,
                                                            ),
                                                            gpui_kit::linear_color_stop(
                                                                hsv_color([
                                                                    300. - part as f32 * 60.,
                                                                    100.,
                                                                    100.,
                                                                ]),
                                                                1.,
                                                            ),
                                                        ),
                                                    )
                                                }),
                                            ))
                                            .child(
                                                gpui_kit::base::SliderThumb::new(&hue)
                                                    .absolute()
                                                    .top(rems(-0.125))
                                                    .left(gpui_kit::relative(reverse))
                                                    .ml(rems(-0.5))
                                                    .size(rems(1.))
                                                    .rounded_full()
                                                    .border_2()
                                                    .border_color(gpui_kit::rgb(0xffffff))
                                                    .bg(hsv_color([
                                                        self.color_picker.as_ref().unwrap().hsv[0],
                                                        100.,
                                                        100.,
                                                    ])),
                                            ),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(rems(0.4275))
                    .ml(rems(1.45))
                    .mt(rems(0.3125))
                    .w(rems(10.6875))
                    .h(rems(2.))
                    .children((0..if format == 2 { 1 } else { 3 }).map(|part| {
                        Input::new(&inputs[part])
                            .id(key(format!(
                                "color-manual-{part}-{}-{}",
                                self.column, self.item
                            )))
                            .aria_label(if format == 2 {
                                "Hexadecimal"
                            } else if format == 1 {
                                ["Hue", "Saturation", "Lightness"][part]
                            } else {
                                ["Red", "Green", "Blue"][part]
                            })
                            .appearance(false)
                            .bordered(false)
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .px_0()
                            .text_sm()
                            .text_align(gpui_kit::TextAlign::Center)
                            .border_1()
                            .border_color(gpui_kit::rgb(if dark { 0x858585 } else { 0xcecece }))
                            .rounded(rems(0.125))
                    })),
            )
            .child(
                gpui_kit::base::Button::new(key(format!(
                    "color-format-{}-{}",
                    self.column, self.item
                )))
                .accessibility_label("Color format")
                .track_focus(&formatfocus)
                .ml(rems(1.45))
                .mt(rems(0.3125))
                .w(rems(12.5))
                .h(rems(1.5))
                .text_xs()
                .child(
                    div()
                        .w(rems(10.75))
                        .flex()
                        .justify_around()
                        .children(if format == 2 {
                            vec!["HEX"]
                        } else if format == 1 {
                            vec!["H", "S", "L"]
                        } else {
                            vec!["R", "G", "B"]
                        }),
                )
                .child(
                    gpui_kit::component::Icon::new(gpui_kit::assets::IconName::ChevronsUpDown)
                        .size(rems(0.5)),
                )
                .on_key_down(
                    cx.listener(move |cell, event: &gpui_kit::KeyDownEvent, w, cx| {
                        match event.keystroke.key.as_str() {
                            "up" => cell.cycle_color_format(id, true, w, cx),
                            "down" | "space" => cell.cycle_color_format(id, false, w, cx),
                            _ => return,
                        };
                        cx.stop_propagation();
                        w.prevent_default();
                    }),
                )
                .on_click(
                    cx.listener(move |cell, _, w, cx| cell.cycle_color_format(id, false, w, cx)),
                ),
            )
            .into_any_element()
    }
    fn mobile_color_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let picker = self.color_picker.as_ref().unwrap();
        let id = picker.state.entity_id();
        let focus = picker.state.read(cx).focus_handle(cx);
        let chosen = picker.state.read(cx).value().unwrap();
        let custom = picker.custom;
        let values = picker.hsv;
        let progress = picker.values(cx);
        let channels = picker.channels.clone();
        let channel_focus = picker.focus.clone();
        let frame_stroke = gpui_kit::px(2. / w.scale_factor());
        let mut panel = div()
            .id(key(format!("color-picker-{}-{}", self.column, self.item)))
            .test_support()
            .flex()
            .flex_col()
            .occlude()
            .w(w.viewport_size().width
                * if w.viewport_size().width > w.viewport_size().height {
                    0.65
                } else {
                    0.95
                }
                - rems(2.).to_pixels(w.rem_size()))
            .h(rems(if custom { 29.8125 } else { 17.75 })
                .to_pixels(w.rem_size())
                .min(w.viewport_size().height - gpui_kit::px(16.)))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .rounded(cx.theme().radius_lg)
            .shadow_lg()
            .overflow_hidden()
            .child(
                div()
                    .h(rems(2.75))
                    .flex_none()
                    .px_6()
                    .flex()
                    .items_center()
                    .text_size(rems(1.25))
                    .font_medium()
                    .child("Select color"),
            );
        if custom {
            panel = panel.child(
                div()
                    .id(key(format!(
                        "color-picker-body-{}-{}",
                        self.column, self.item
                    )))
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_6()
                    .py(rems(0.625))
                    .flex()
                    .flex_col()
                    .children((0..3).map(|part| {
                        let stops = if part == 0 {
                            (0..=6)
                                .map(|index| {
                                    gpui_kit::linear_color_stop(
                                        hsv_color([index as f32 * 60., 100., 100.]),
                                        index as f32 / 6.,
                                    )
                                })
                                .collect::<Vec<_>>()
                        } else {
                            let (start, end) = if part == 1 {
                                ([values[0], 0., 100.], [values[0], 100., 100.])
                            } else {
                                ([values[0], values[1], 0.], [values[0], values[1], 100.])
                            };
                            vec![
                                gpui_kit::linear_color_stop(hsv_color(start), 0.),
                                gpui_kit::linear_color_stop(hsv_color(end), 1.),
                            ]
                        };
                        let label = ["Hue", "Saturation", "Value"][part];
                        let maximum = if part == 0 { 360. } else { 100. };
                        div()
                            .id(key(format!(
                                "color-component-{}-{}-{part}",
                                self.column, self.item
                            )))
                            .test_support()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(rems(1.125))
                                    .h(rems(1.375))
                                    .mx(rems(0.90625))
                                    .child(label),
                            )
                            .child(
                                div().relative().h(rems(4.6875)).child(
                                    gpui_kit::base::Slider::new(&channels[part])
                                        .accessibility_label(label)
                                        .track_focus(&channel_focus[part])
                                        .disabled(!self.editable || self.blocked)
                                        .absolute()
                                        .left(rems(0.90625))
                                        .right(rems(0.90625))
                                        .top_0()
                                        .h(rems(4.6875))
                                        .child(
                                            gpui_kit::base::SliderTrack::new(&channels[part])
                                                .disabled(!self.editable || self.blocked)
                                                .relative()
                                                .w_full()
                                                .h_full()
                                                .child(
                                                    gpui_kit::base::SliderIndicator::new(
                                                        &channels[part],
                                                    )
                                                    .absolute()
                                                    .inset_0(),
                                                )
                                                .child(
                                                    div()
                                                        .id(key(format!("color-gradient-{part}-{}-{}",self.column,self.item)))
                                                        .test_support()
                                                        .absolute()
                                                        .top(rems(0.1875))
                                                        .left_0()
                                                        .right_0()
                                                        .h(rems(3.125))
                                                        .p(rems(0.0625))
                                                        .bg(gpui_kit::rgb(0xffffff))
                                                        .child(div().id(key(format!("color-gradient-ink-{part}-{}-{}",self.column,self.item))).test_support().size_full().flex().children(stops.windows(2).map(|colors| {
                                                            div().flex_1().h_full().bg(
                                                                gpui_kit::linear_gradient(
                                                                    90.,
                                                                    gpui_kit::linear_color_stop(
                                                                        colors[0].color,
                                                                        0.,
                                                                    ),
                                                                    gpui_kit::linear_color_stop(
                                                                        colors[1].color,
                                                                        1.,
                                                                    ),
                                                                ),
                                                            )
                                                        })))
                                                        .child(mobile_color_frame(frame_stroke)),
                                                )
                                                .child(
                                                    gpui_kit::base::SliderThumb::new(
                                                        &channels[part],
                                                    )
                                                    .disabled(!self.editable || self.blocked)
                                                    .absolute()
                                                    .top(rems(1.5625))
                                                    .left(gpui_kit::relative(
                                                        progress[part] / maximum,
                                                    ))
                                                    .ml(rems(-1.46875))
                                                    .w(rems(2.9375))
                                                    .h(rems(3.625))
                                                    .child(color_slider_handle()),
                                                ),
                                        ),
                                ),
                            )
                    })),
            );
        } else {
            panel = panel.child(
                div()
                    .id(key(format!(
                        "color-picker-body-{}-{}",
                        self.column, self.item
                    )))
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_6()
                    .py(rems(0.625))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(
                        [
                            [0xff0000, 0x00ffff, 0x0000ff, 0x00ff00],
                            [0xff00ff, 0xffff00, 0x000000, 0xffffff],
                        ]
                        .into_iter()
                        .map(|row| {
                            div()
                                .h(rems(3.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_2()
                                .children(row.into_iter().map(|value| {
                                    let color: gpui_kit::Hsla = gpui_kit::rgb(value).into();
                                    let owner = cx.weak_entity();
                                    div().flex_1().min_w_0().flex().justify_center().child(
                                        div()
                                            .id(key(format!(
                                                "color-choice-{}-{}-{value:06x}",
                                                self.column, self.item
                                            )))
                                            .test_support()
                                            .size(rems(3.))
                                            .child(
                                                gpui_kit::base::ColorSwatch::new(
                                                    key(format!(
                                                        "color-swatch-{}-{}-{value:06x}",
                                                        self.column, self.item
                                                    )),
                                                    color,
                                                )
                                                .selected(
                                                    rounded_color_hex(color)
                                                        == rounded_color_hex(chosen),
                                                )
                                                .disabled(!self.editable || self.blocked)
                                                .size(rems(3.))
                                                .relative()
                                                .rounded(rems(0.25))
                                                .bg(gpui_kit::rgb(0xffffff))
                                                .p(rems(0.375))
                                                .child(
                                                    div()
                                                        .id(key(format!(
                                                            "color-ink-{}-{}-{value:06x}",
                                                            self.column, self.item
                                                        )))
                                                        .test_support()
                                                        .size_full()
                                                        .bg(color),
                                                )
                                                .child(mobile_color_frame(frame_stroke))
                                                .on_click(move |color, _, w, cx| {
                                                    let _ = owner.update(cx, |cell, cx| {
                                                        cell.choose_color(id, color, w, cx)
                                                    });
                                                }),
                                            ),
                                    )
                                }))
                        }),
                    ),
            );
        }
        panel = panel
            .child(
                div()
                    .h(rems(4.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_6()
                    .pt(rems(0.625))
                    .pb(rems(0.375))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(rems(0.6875))
                            .mr(rems(1.25))
                            .child(
                                gpui_kit::base::Button::new(key(format!(
                                    "color-picker-switch-{}-{}",
                                    self.column, self.item
                                )))
                                .accessibility_label(if custom { "Suggestions" } else { "Custom" })
                                .h(rems(3.))
                                .w_full()
                                .min_w_0()
                                .px_2()
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(rems(0.875))
                                        .line_height(rems(1.25))
                                        .font_medium()
                                        .text_color(gpui_kit::rgb(0x0b57d0))
                                        .whitespace_normal()
                                        .child(if custom { "Suggestions" } else { "Custom" }),
                                )
                                .on_click(cx.listener(
                                    move |cell, _, _, cx| {
                                        if let Some(p) = cell
                                            .color_picker
                                            .as_mut()
                                            .filter(|p| p.state.entity_id() == id)
                                        {
                                            p.custom = !p.custom;
                                            cx.notify();
                                        }
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .id(key(format!(
                                "color-chosen-row-{}-{}",
                                self.column, self.item
                            )))
                            .test_support()
                            .flex_none()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id(key(format!(
                                        "color-chosen-label-{}-{}",
                                        self.column, self.item
                                    )))
                                    .test_support()
                                    .max_w(rems(9.375))
                                    .text_size(rems(1.))
                                    .line_height(rems(1.5))
                                    .font_normal()
                                    .child("Chosen color"),
                            )
                            .child(
                                div()
                                    .id(key(format!("color-preview-{}-{}", self.column, self.item)))
                                    .test_support()
                                    .aria_label(rounded_color_hex(chosen))
                                    .size(rems(3.))
                                    .relative()
                                    .rounded(rems(0.25))
                                    .bg(gpui_kit::rgb(0xffffff))
                                    .ml(rems(0.5))
                                    .mr(rems(0.8125))
                                    .p(rems(0.375))
                                    .child(
                                        div()
                                            .id(key(format!(
                                                "color-preview-ink-{}-{}",
                                                self.column, self.item
                                            )))
                                            .test_support()
                                            .size_full()
                                            .bg(chosen),
                                    )
                                    .child(mobile_color_frame(frame_stroke)),
                            ),
                    ),
            )
            .child(
                div()
                    .h(rems(3.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .px_2()
                    .child(
                        Button::new(key(format!(
                            "color-picker-cancel-{}-{}",
                            self.column, self.item
                        )))
                        .ghost()
                        .w(rems(4.))
                        .h_full()
                        .text_sm()
                        .text_color(mobile_date_accent())
                        .label("Cancel")
                        .on_click(cx.listener(move |cell, _, w, cx| {
                            if cell
                                .color_picker
                                .as_ref()
                                .is_some_and(|picker| picker.state.entity_id() == id)
                            {
                                cell.close_color_picker(w, cx);
                            }
                        })),
                    )
                    .child(
                        Button::new(key(format!(
                            "color-picker-set-{}-{}",
                            self.column, self.item
                        )))
                        .ghost()
                        .w(rems(4.))
                        .h_full()
                        .text_sm()
                        .text_color(mobile_date_accent())
                        .label("Set")
                        .disabled(!self.editable || self.blocked)
                        .on_click(
                            cx.listener(move |cell, _, w, cx| cell.set_color_picker(id, w, cx)),
                        ),
                    ),
            );
        let close = cx.weak_entity();
        let set = close.clone();
        gpui_kit::base::Dialog::new(cx)
            .layer(gpui_kit::base::POPUP_PRIORITY, true)
            .focus_handle(focus)
            .accessibility_label("Select color")
            .open(true)
            .on_open_change(move |shown, _, w, cx| {
                if !shown {
                    let _ = close.update(cx, |cell, cx| {
                        if cell
                            .color_picker
                            .as_ref()
                            .is_some_and(|picker| picker.state.entity_id() == id)
                        {
                            cell.set_color_picker(id, w, cx);
                        }
                    });
                }
            })
            .on_ok(move |_, w, cx| {
                let _ = set.update(cx, |cell, cx| cell.set_color_picker(id, w, cx));
                true
            })
            .backdrop(div().size_full().bg(cx.theme().overlay.alpha(0.6)))
            .popup(panel)
            .into_any_element()
    }
    fn destination_outside(
        &mut self,
        visit: u64,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing
            || self.link_visit != visit
            || self.link_trigger_bounds.get().contains(&position)
        {
            return;
        }
        self.commit_destination(false, w, cx);
        if self.native_validation.is_some() {
            return;
        }
        // The document outside pointer handler does not refocus a rejected
        // editor. The actual outside target can receive focus normally.
        if self.input.read(cx).focus_handle(cx).is_focused(w)
            || self
                .link_label
                .as_ref()
                .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(w))
        {
            w.blur(cx);
        }
    }
    fn input_feedback(
        &self,
        field: impl IntoElement,
        prefix: &str,
        part: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut feedback = gpui_kit::base::Popup::new(
            key(format!(
                "{prefix}-feedback-{part}-{}-{}",
                self.column, self.item
            )),
            field,
        )
        .w_full()
        .anchor(gpui_kit::Anchor::TopCenter);
        if let Some(message) = &self.native_validation {
            let (main, sub) =
                if let Some(sub) = message.strip_prefix("Please enter a valid value. ") {
                    (
                        "Please enter a valid value.".to_owned(),
                        Some(sub.to_owned()),
                    )
                } else {
                    message.split_once(". '").map_or_else(
                        || (message.clone(), None),
                        |(main, sub)| (format!("{main}."), Some(format!("'{sub}"))),
                    )
                };
            let dark = cx.theme().is_dark();
            let background: gpui_kit::Hsla =
                gpui_kit::rgb(if dark { 0x3b3b3b } else { 0xffffff }).into();
            let border: gpui_kit::Hsla =
                gpui_kit::rgb(if dark { 0x858585 } else { 0x808080 }).into();
            let foreground: gpui_kit::Hsla = gpui_kit::rgb(if dark { 0xffffff } else { 0 }).into();
            let sub_color: gpui_kit::Hsla =
                gpui_kit::rgb(if dark { 0xefefef } else { 0x444444 }).into();
            let arrow_trigger = Rc::new(std::cell::Cell::new(
                gpui_kit::Bounds::<gpui_kit::Pixels>::default(),
            ));
            let positioned_trigger = arrow_trigger.clone();
            feedback = feedback.on_position(move |_, trigger| {
                positioned_trigger.set(trigger);
            });
            feedback = feedback.content(
                div()
                    .id(key(format!(
                        "{prefix}-validation-{}-{}",
                        self.column, self.item
                    )))
                    .role(Role::Alert)
                    .aria_label(message.clone())
                    .test_support()
                    .relative()
                    .max_w(w.viewport_size().width / 2.)
                    .pt(rems(0.5))
                    .child(
                        div()
                            .id(key(format!(
                                "{prefix}-validation-body-{}-{}",
                                self.column, self.item
                            )))
                            .test_support()
                            .p_2()
                            .flex()
                            .items_start()
                            .gap_2()
                            .bg(background)
                            .text_color(foreground)
                            .border_1()
                            .border_color(border)
                            .rounded(rems(0.25))
                            .shadow(vec![
                                gpui_kit::BoxShadow::new(
                                    rems(0.25).to_pixels(w.rem_size()),
                                    rems(0.25).to_pixels(w.rem_size()),
                                    gpui_kit::rgba(0x00000033).into(),
                                )
                                .blur_radius(rems(0.25).to_pixels(w.rem_size())),
                            ])
                            .child(
                                div()
                                    .id(key(format!(
                                        "{prefix}-validation-icon-{}-{}",
                                        self.column, self.item
                                    )))
                                    .test_support()
                                    .flex_none()
                                    .w(rems(1.4375))
                                    .h(rems(1.4375))
                                    .rounded(rems(0.125))
                                    .relative()
                                    .bg(gpui_kit::rgb(0xed5d00))
                                    // Chromium158 input_alert.svg is a 23px
                                    // passive icon with a 47-unit view box.
                                    .child(
                                        div()
                                            .absolute()
                                            .left(gpui_kit::relative(19. / 47.))
                                            .top(gpui_kit::relative(10. / 47.))
                                            .w(gpui_kit::relative(9. / 47.))
                                            .h(gpui_kit::relative(15. / 47.))
                                            .bg(gpui_kit::rgb(0xdf7900)),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .left(gpui_kit::relative(20. / 47.))
                                            .top(gpui_kit::relative(10. / 47.))
                                            .w(gpui_kit::relative(7. / 47.))
                                            .h(gpui_kit::relative(15. / 47.))
                                            .bg(gpui_kit::rgb(0xffffff)),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .left(gpui_kit::relative(20. / 47.))
                                            .top(gpui_kit::relative(29.5 / 47.))
                                            .w(gpui_kit::relative(7. / 47.))
                                            .h(gpui_kit::relative(7. / 47.))
                                            .rounded_full()
                                            .bg(gpui_kit::rgb(0xffffff)),
                                    ),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .id(key(format!(
                                                "{prefix}-validation-main-{}-{}",
                                                self.column, self.item
                                            )))
                                            .test_support()
                                            .aria_label(main.clone())
                                            .mt(rems(0.1875))
                                            .mb(rems(0.25))
                                            .text_size(rems(0.875))
                                            .line_height(rems(1.25))
                                            .child(main),
                                    )
                                    .when_some(sub, |text, sub| {
                                        text.child(
                                            div()
                                                .id(key(format!(
                                                    "{prefix}-validation-sub-{}-{}",
                                                    self.column, self.item
                                                )))
                                                .test_support()
                                                .aria_label(sub.clone())
                                                .text_size(rems(0.8125))
                                                .line_height(rems(1.0625))
                                                .text_color(sub_color)
                                                .child(sub),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id(key(format!(
                                "{prefix}-validation-arrow-{}-{}",
                                self.column, self.item
                            )))
                            .test_support()
                            .absolute()
                            .top_0()
                            .left_0()
                            .w_full()
                            .h(rems(0.5))
                            .child(
                                gpui_kit::canvas(
                                    |_, _, _| (),
                                    move |bounds, _, w, _| {
                                        // Passive Chromium bubble arrow; the
                                        // existing Popup owns placement.
                                        let unit = w.rem_size() / 16.;
                                        let tip = (arrow_trigger.get().left() + unit * 8.)
                                            .max(bounds.left() + unit * 18.)
                                            .min(bounds.right() - unit * 18.);
                                        for (inset, color) in [(0., border), (1., background)] {
                                            let mut triangle = gpui_kit::PathBuilder::fill();
                                            triangle.move_to(gpui_kit::point(
                                                tip,
                                                bounds.top() + unit * inset,
                                            ));
                                            triangle.line_to(gpui_kit::point(
                                                tip + unit * 8.,
                                                bounds.bottom() + unit * inset,
                                            ));
                                            triangle.line_to(gpui_kit::point(
                                                tip - unit * 8.,
                                                bounds.bottom() + unit * inset,
                                            ));
                                            triangle.close();
                                            if let Ok(path) = triangle.build() {
                                                w.paint_path(path, color);
                                            }
                                        }
                                    },
                                )
                                .size_full(),
                            ),
                    ),
            );
        }
        feedback.into_any_element()
    }
    fn destination_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let visit = self.link_visit;
        let prefix = destination_prefix(self.kind);
        let trigger = self.link_trigger_bounds.clone();
        let owner = cx.weak_entity();
        let mut panel = div()
            .id(key(format!(
                "{prefix}-editor-{}-{}",
                self.column, self.item
            )))
            .test_support()
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .w(rems(18.75)
                .to_pixels(w.rem_size())
                .min(w.viewport_size().width - gpui_kit::px(16.)))
            .max_h(
                rems(23.75)
                    .to_pixels(w.rem_size())
                    .min(w.viewport_size().height - gpui_kit::px(16.)),
            )
            .min_w_0()
            .overflow_y_scroll()
            .relative()
            .flex()
            .flex_col()
            .gap_2()
            .p(rems(0.875))
            .border_1()
            .border_color(cx.theme().border)
            .rounded(rems(0.5))
            .shadow_lg()
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .text_size(rems(0.875))
            .line_height(rems(1.0625))
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.cancel(w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Enter, w, cx| {
                    cell.commit_destination(true, w, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down_out(
                cx.listener(move |cell, event: &gpui_kit::MouseDownEvent, w, cx| {
                    cell.destination_outside(visit, event.position, w, cx)
                }),
            )
            .child(div().font_bold().child(match self.kind {
                ColumnKind::Phone => "Phone",
                ColumnKind::Email => "Email",
                _ => "Link",
            }));
        for (part, input) in [
            self.input.clone(),
            self.link_label.as_ref().unwrap().clone(),
        ]
        .into_iter()
        .enumerate()
        {
            let focused =
                self.editable && !self.blocked && input.read(cx).focus_handle(cx).is_focused(w);
            let focus_color = cx.theme().ring;
            let label = if part == 0 {
                match self.kind {
                    ColumnKind::Phone => "Phone number",
                    ColumnKind::Email => "Email address",
                    _ => "Write or paste a link",
                }
            } else if self.kind == ColumnKind::Phone {
                "Country code (optional)"
            } else {
                "Text to display"
            };
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(rems(0.375))
                    .min_w_0()
                    .child(div().child(label))
                    .child({
                        let field = Input::new(&input)
                            .id(key(format!(
                                "{prefix}-input-{part}-{}-{}",
                                self.column, self.item
                            )))
                            .aria_label(format!("{label} for {}", self.title))
                            .small()
                            .bg(cx.theme().popover)
                            .rounded(rems(0.25))
                            .focus_bordered(false)
                            .when(focused, |input| input.border_color(focus_color))
                            .w_full()
                            // Input::h is multiline-only; style the ordinary
                            // single-line frame through its public Styled API.
                            .map(|input| gpui_kit::Styled::h(input, rems(1.3125)))
                            .px(rems(0.125))
                            .py(rems(0.0625))
                            .text_size(rems(0.875))
                            .line_height(rems(1.0625))
                            .when(self.kind == ColumnKind::Email && part == 0, |input| {
                                input.content_type(
                                    gpui_kit::component::input::InputContentType::EmailAddress,
                                )
                            })
                            .when(self.kind == ColumnKind::Phone && part == 0, |input| {
                                input.content_type(
                                    gpui_kit::component::input::InputContentType::TelephoneNumber,
                                )
                            })
                            .disabled(!self.editable || self.blocked);
                        if self.kind != ColumnKind::Email || part != 0 {
                            field.into_any_element()
                        } else {
                            self.input_feedback(field, prefix, 0, w, cx)
                        }
                    }),
            );
        }
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!("{prefix}-error-{}-{}", self.column, self.item)))
                    .role(Role::Alert)
                    .test_support()
                    .my(rems(0.875))
                    .child(error.clone()),
            );
        }
        panel
            .child(
                gpui_kit::canvas(
                    |bounds, _, _| bounds,
                    move |_, bounds, w, _| {
                        let owner = owner.clone();
                        let trigger = trigger.clone();
                        w.on_mouse_event(move |event: &gpui_kit::TouchDragEvent, phase, w, cx| {
                            if !phase.capture()
                                || event.phase != gpui_kit::TouchPhase::Started
                                || bounds.contains(&event.position)
                                || trigger.get().contains(&event.position)
                            {
                                return;
                            }
                            let _ = owner.update(cx, |cell, cx| {
                                cell.destination_outside(visit, event.position, w, cx)
                            });
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }
    fn open_phone_launch(&mut self, url: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.kind != ColumnKind::Phone
            || self.phone_launch.is_some()
            || self.blocked
            || !self.loaded
            || self.accepted.is_none()
        {
            return;
        }
        if self.binding.has_external_url_opener() {
            self.binding
                .open_external_url(&url, session::ExternalUrlTarget::CurrentContext, cx);
            return;
        }
        self.phone_launch_id += 1;
        self.phone_launch = Some(PhoneLaunch {
            id: self.phone_launch_id,
            visit: self.link_visit,
            stage: PhoneLaunchStage::Confirm(url),
            request: None,
            return_focus: w.focused(cx),
        });
        self.phone_focus.focus(w, cx);
        cx.notify();
    }
    fn close_phone_launch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(launch) = self.phone_launch.take() {
            launch
                .return_focus
                .unwrap_or_else(|| self.focus.clone())
                .focus(w, cx);
            cx.notify();
        }
    }
    fn confirm_phone_launch(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(launch) = self
            .phone_launch
            .as_mut()
            .filter(|launch| launch.id == id && launch.visit == self.link_visit)
        else {
            return;
        };
        let PhoneLaunchStage::Confirm(url) = &launch.stage else {
            return;
        };
        if self.blocked || !self.loaded || self.accepted.is_none() {
            self.close_phone_launch(w, cx);
            return;
        }
        let future = self.binding.launch_external_url(url.clone());
        launch.stage = PhoneLaunchStage::Launching;
        let request = cx.spawn_in(w, async move |cell, cx| {
            let result = future.await;
            let _ = cell.update_in(cx, |cell, w, cx| {
                let current = cell.phone_launch.as_ref().is_some_and(|launch| {
                    launch.id == id
                        && launch.visit == cell.link_visit
                        && matches!(launch.stage, PhoneLaunchStage::Launching)
                });
                if !current || cell.blocked || !cell.loaded || cell.accepted.is_none() {
                    return;
                }
                if result == Ok(true) {
                    cell.close_phone_launch(w, cx);
                } else {
                    let launch = cell.phone_launch.as_mut().unwrap();
                    launch.request = None;
                    launch.stage = PhoneLaunchStage::Failure(if result == Ok(false) {
                        "No application is available for this link."
                    } else {
                        "The external application could not be opened."
                    });
                    cell.phone_focus.focus(w, cx);
                    cx.notify();
                }
            });
        });
        self.phone_launch.as_mut().unwrap().request = Some(request);
        cx.notify();
    }
    fn phone_launch_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let launch = self.phone_launch.as_ref().unwrap();
        let id = launch.id;
        let (title, message, confirm) = match launch.stage {
            PhoneLaunchStage::Confirm(_) => (
                "Open outside the reference app?",
                "This link will open in another application.",
                true,
            ),
            PhoneLaunchStage::Failure(message) => ("Cannot open link", message, false),
            PhoneLaunchStage::Launching => return div().into_any_element(),
        };
        let mut panel = div()
            .id(key(format!(
                "phone-launch-dialog-{}-{}",
                self.column, self.item
            )))
            .test_support()
            .occlude()
            .w((w.viewport_size().width
                * if w.viewport_size().width < w.viewport_size().height {
                    0.95
                } else {
                    0.65
                }
                - rems(2.).to_pixels(w.rem_size()))
            .max(gpui_kit::px(0.)))
            .max_w(w.viewport_size().width - gpui_kit::px(16.))
            .max_h(w.viewport_size().height - gpui_kit::px(16.))
            .overflow_y_scroll()
            .p(rems(1.5))
            .bg(gpui_kit::rgb(0xffffff))
            .text_color(gpui_kit::rgb(0x212121))
            .flex()
            .flex_col()
            .gap(rems(1.))
            .child(
                div()
                    .text_size(rems(1.))
                    .line_height(rems(1.25))
                    .font_medium()
                    .child(title),
            )
            .child(
                div()
                    .text_size(rems(0.875))
                    .line_height(rems(1.25))
                    .child(message),
            );
        let mut actions = div().flex().items_center().justify_end().gap_2();
        if confirm {
            actions = actions.child(
                Button::new(key(format!(
                    "phone-launch-cancel-{}-{}",
                    self.column, self.item
                )))
                .ghost()
                .text_sm()
                .text_color(gpui_kit::rgb(0x212121))
                .label("Cancel")
                .on_click(cx.listener(move |cell, _, w, cx| {
                    if cell.phone_launch.as_ref().is_some_and(|launch| {
                        launch.id == id && matches!(launch.stage, PhoneLaunchStage::Confirm(_))
                    }) {
                        cell.close_phone_launch(w, cx);
                    }
                })),
            );
        }
        actions = actions.child(
            Button::new(key(format!(
                "phone-launch-{}-{}-{}",
                if confirm { "open" } else { "ok" },
                self.column,
                self.item
            )))
            .ghost()
            .text_sm()
            .text_color(gpui_kit::rgb(0x212121))
            .label(if confirm { "Open" } else { "OK" })
            .on_click(cx.listener(move |cell, _, w, cx| {
                if confirm {
                    cell.confirm_phone_launch(id, w, cx);
                } else if cell.phone_launch.as_ref().is_some_and(|launch| {
                    launch.id == id && matches!(launch.stage, PhoneLaunchStage::Failure(_))
                }) {
                    cell.close_phone_launch(w, cx);
                }
            })),
        );
        panel = panel.child(actions);
        let closed = cx.weak_entity();
        let accepted = closed.clone();
        gpui_kit::base::Dialog::new(cx)
            .layer(gpui_kit::base::POPUP_PRIORITY, true)
            .focus_handle(self.phone_focus.clone())
            .accessibility_label(title)
            .open(true)
            .on_open_change(move |shown, _, w, cx| {
                if !shown {
                    let _ = closed.update(cx, |cell, cx| {
                        if cell.phone_launch.as_ref().is_some_and(|launch| {
                            launch.id == id
                                && if confirm {
                                    matches!(launch.stage, PhoneLaunchStage::Confirm(_))
                                } else {
                                    matches!(launch.stage, PhoneLaunchStage::Failure(_))
                                }
                        }) {
                            cell.close_phone_launch(w, cx);
                        }
                    });
                }
            })
            .on_ok(move |_, w, cx| {
                let _ = accepted.update(cx, |cell, cx| {
                    if confirm {
                        cell.confirm_phone_launch(id, w, cx);
                    } else if cell.phone_launch.as_ref().is_some_and(|launch| {
                        launch.id == id && matches!(launch.stage, PhoneLaunchStage::Failure(_))
                    }) {
                        cell.close_phone_launch(w, cx);
                    }
                });
                true
            })
            .backdrop(div().size_full().bg(gpui_kit::rgba(0x00000099)))
            .popup(panel)
            .into_any_element()
    }
    fn destination_cell(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let prefix = destination_prefix(self.kind);
        let value = self
            .intent_preview
            .as_ref()
            .or(self.accepted.as_ref().map(|cell| &cell.value));
        let pair = destination_pair(value);
        let summary = if self.kind == ColumnKind::Phone || pair.label.is_empty() {
            &pair.url
        } else {
            &pair.label
        }
        .to_owned();
        let caption = long_text_caption(&summary);
        let flag = if self.kind == ColumnKind::Phone {
            phone_flag(&pair.label)
        } else {
            None
        };
        let target = if self.kind == ColumnKind::Phone {
            (!pair.url.is_empty()).then(|| phone_target(&pair.url))
        } else if self.kind == ColumnKind::Email {
            (!pair.url.is_empty()).then(|| email_target(&pair.url))
        } else {
            link_target(&pair.url)
        };
        let open_target = if self.kind != ColumnKind::Link {
            session::ExternalUrlTarget::CurrentContext
        } else {
            session::ExternalUrlTarget::NewWindow
        };
        let title = pair.url;
        let editable = self.editable && !self.blocked && self.loaded;
        let group = key(format!("{prefix}-group-{}-{}", self.column, self.item));
        let inset = if editable && self.presentation.is_touch() {
            1.5
        } else if editable && self.link_focused {
            1.3125
        } else {
            0.375
        };
        let mut trigger =
            gpui_kit::base::Button::new(key(format!("text-cell-{}-{}", self.column, self.item)))
                .accessibility_label(format!(
                    "Edit {} for {}: {}",
                    self.title,
                    self.name,
                    if summary.is_empty() {
                        "Empty"
                    } else {
                        &summary
                    }
                ))
                .track_focus(&self.focus)
                .tab_index(1)
                .disabled(!editable)
                .w_full()
                .h_full()
                .on_click(cx.listener(|cell, _, w, cx| {
                    if cell.editing {
                        cell.commit_destination(true, w, cx);
                    } else {
                        cell.open(w, cx);
                    }
                }));
        if target.is_none() {
            trigger = trigger.child(
                div()
                    .min_w_0()
                    .mx(rems(inset))
                    .truncate()
                    .when(editable && !self.presentation.is_touch(), |text| {
                        text.group_hover(group.clone(), |style| style.mx(rems(1.3125)))
                    })
                    .child(caption.clone()),
            );
        }
        if editable {
            trigger = trigger.child(
                div()
                    .absolute()
                    .right(rems(0.25))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .opacity(if self.presentation.is_touch() || self.link_focused {
                        1.
                    } else {
                        0.
                    })
                    .group_hover(group.clone(), |style| style.opacity(1.))
                    .child(
                        gpui_kit::component::Icon::new(gpui_kit::assets::IconName::SquarePen)
                            .size(rems(0.9375)),
                    ),
            );
        }
        let bounds = self.link_trigger_bounds.clone();
        let mut popup = gpui_kit::base::Popup::new(
            key(format!("{prefix}-popup-{}-{}", self.column, self.item)),
            trigger,
        )
        .absolute()
        .inset_0()
        .offset(gpui_kit::px(4.))
        .on_position(move |_, trigger| bounds.set(trigger));
        if self.editing {
            popup = popup.content(self.destination_editor(w, cx));
        }
        let mut cell = div()
            .id(key(format!("{prefix}-cell-{}-{}", self.column, self.item)))
            .test_support()
            .group(group.clone())
            .track_focus(&self.link_scope)
            .tab_group()
            .tab_stop(false)
            .relative()
            .w_full()
            .h_full()
            .min_h(rems(2.))
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .child(popup);
        if let Some(target) = target {
            let owner = cx.weak_entity();
            cell=cell.child(gpui_kit::base::Link::new(key(format!("{prefix}-open-{}-{}",self.column,self.item)))
                .href(target).accessibility_label(summary).aria_description(title.clone())
                .tooltip(move |w,cx|gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(w,cx))
                .relative().min_w_0().max_w_full().mx(rems(inset)).text_color(cx.theme().link)
                .hover(|style|style.text_decoration_1()).focus_visible(|style|style.text_decoration_1())
                .when(editable && !self.presentation.is_touch(),|link|link.group_hover(group,|style|style.mx(rems(1.3125))))
                .child(div().id(key(format!("{prefix}-caption-{}-{}",self.column,self.item))).test_support().min_w_0().flex().items_center().when_some(flag, |text, flag| text.child(div().flex_none().mr(rems(0.3125)).child(flag))).child(div().min_w_0().truncate().child(caption)))
                .open_with(move |url,event,w,cx|{cx.stop_propagation();if matches!(event,gpui_kit::ClickEvent::Keyboard(event) if event.button==gpui_kit::KeyboardButton::Space){return;}let _=owner.update(cx, |cell,cx| {if cell.kind==ColumnKind::Phone {cell.open_phone_launch(url.to_owned(),w,cx);} else {cell.binding.open_external_url(url,open_target,cx);}});}));
        }
        if self.phone_launch.is_some() {
            cell = cell.child(self.phone_launch_dialog(w, cx));
        }
        cell.into_any_element()
    }
    fn color_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let raw = self.current_raw(cx);
        let value = CellValue::ColorPicker(Some(raw.clone()));
        let shown = value.color_hex().unwrap_or("#000000");
        let color = gpui_kit::Hsla::parse_hex(shown).unwrap();
        let field =
            gpui_kit::base::Button::new(key(format!("color-input-{}-{}", self.column, self.item)))
                .accessibility_label(format!("Color for {}", self.title))
                .aria_description(shown.to_owned())
                .track_focus(&self.color_focus)
                .disabled(!self.editable || self.blocked)
                .w_full()
                .h(rems(1.6875))
                .p(rems(0.125))
                .border_1()
                .border_color(cx.theme().border)
                .rounded(rems(0.25))
                .child(div().w_full().h_full().bg(color));
        let field = if self.presentation.is_touch() {
            field
                .on_click(cx.listener(|cell, _, w, cx| cell.open_color_picker(w, cx)))
                .into_any_element()
        } else {
            let owner = cx.weak_entity();
            let content = owner.clone();
            let mut popup = Popover::new(key(format!("color-inner-{}-{}", self.column, self.item)))
                .open(self.color_picker.is_some())
                .p_0()
                .appearance(false)
                .trigger_style(gpui_kit::StyleRefinement::default().w_full())
                .trigger(field)
                .on_open_change(move |open, w, cx| {
                    let _ = owner.update(cx, |cell, cx| {
                        if *open {
                            cell.open_color_picker(w, cx);
                        } else {
                            cell.close_color_picker(w, cx);
                        }
                    });
                })
                .content(move |_, w, cx| {
                    content
                        .update(cx, |cell, cx| {
                            if cell.color_picker.is_some() {
                                cell.desktop_color_picker(w, cx)
                            } else {
                                div().into_any_element()
                            }
                        })
                        .unwrap_or_else(|_| div().into_any_element())
                });
            if let Some(picker) = &self.color_picker {
                popup = popup.track_focus(&picker.focus[0]);
            }
            popup.into_any_element()
        };
        let mut panel = div()
            .id(key(format!("color-editor-{}-{}", self.column, self.item)))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w(rems(22.5)
                .to_pixels(w.rem_size())
                .min(w.viewport_size().width - gpui_kit::px(16.)))
            .max_h(w.viewport_size().height - gpui_kit::px(16.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.cancel(w, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(rems(0.375))
                    .child(div().text_sm().child("Color"))
                    .child(field),
            );
        if self.accepted_revision() > self.baseline {
            panel = panel.child(
                div()
                    .id(key(format!("color-changed-{}-{}", self.column, self.item)))
                    .role(Role::Status)
                    .test_support()
                    .text_sm()
                    .child(format!(
                        "Current accepted {} value is {}. Your draft is retained.",
                        self.title,
                        if self.accepted_text().is_empty() {
                            "Empty"
                        } else {
                            self.accepted_text()
                        }
                    )),
            );
        }
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!("color-error-{}-{}", self.column, self.item)))
                    .role(Role::Alert)
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        let panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .w_full()
                .child(
                    Button::new(key(format!("color-apply-{}-{}", self.column, self.item)))
                        .label("Apply")
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .disabled(!self.editable || self.blocked)
                        .on_click(cx.listener(|cell, _, w, cx| cell.apply_color(false, w, cx))),
                )
                .child(
                    Button::new(key(format!("color-clear-{}-{}", self.column, self.item)))
                        .label("Clear value")
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .disabled(!self.editable || self.blocked)
                        .on_click(cx.listener(|cell, _, w, cx| cell.apply_color(true, w, cx))),
                )
                .child(
                    Button::new(key(format!("color-cancel-{}-{}", self.column, self.item)))
                        .label("Cancel")
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .on_click(cx.listener(|cell, _, w, cx| cell.discard_scalar(w, cx))),
                ),
        );
        if self.presentation.is_touch() && self.color_picker.is_some() {
            panel
                .child(self.mobile_color_picker(w, cx))
                .into_any_element()
        } else {
            panel.into_any_element()
        }
    }
    fn hour_dial_pointer(
        &mut self,
        id: u64,
        bounds: gpui_kit::Bounds<gpui_kit::Pixels>,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        advance: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(picker) = self.hour_picker.as_ref().filter(|p| p.id == id) else {
            return false;
        };
        if !self.editing || !self.editable || self.blocked {
            return false;
        }
        let dx = f32::from(position.x - bounds.center().x);
        let dy = f32::from(position.y - bounds.center().y);
        let unit = f32::from(bounds.size.width) / 224.;
        let distance = dx.hypot(dy) / unit;
        let inner = if !picker.minute_view && picker.cycle == UserTimeFormat::TwentyFourHour {
            34.
        } else {
            70.
        };
        if distance < inner {
            return false;
        }
        let degrees = ((dy.atan2(dx) + std::f32::consts::FRAC_PI_2).to_degrees() + 0.5) as i32;
        let degrees = if degrees < 0 { degrees + 360 } else { degrees } as u16;
        let (part, value) = if picker.minute_view {
            (1, hour_dial_minute(degrees))
        } else {
            let hour = ((degrees as f32 / 30.).round() as u8) % 12;
            (
                0,
                if picker.cycle == UserTimeFormat::TwelveHour {
                    if hour == 0 { 12 } else { hour }
                } else if distance <= 72. {
                    if hour == 0 { 12 } else { hour }
                } else if hour == 0 {
                    0
                } else {
                    hour + 12
                },
            )
        };
        self.choose_hour_value(id, part, value, advance, w, cx);
        true
    }
    fn hour_dial(&self, cx: &mut Context<Self>) -> AnyElement {
        let picker = self.hour_picker.as_ref().unwrap();
        let id = picker.id;
        let minute_view = picker.minute_view;
        let cycle = picker.cycle;
        let time = picker.candidate.read(cx).time();
        let hour = time.hour() as u8;
        let minute = time.minute() as u8;
        let selected = if minute_view {
            minute
        } else if cycle == UserTimeFormat::TwelveHour {
            (hour + 11) % 12 + 1
        } else {
            hour
        };
        let inner =
            !minute_view && cycle == UserTimeFormat::TwentyFourHour && hour > 0 && hour <= 12;
        let radius = if inner { 54. } else { 90. };
        let angle = (if minute_view {
            f32::from(minute) * 6.
        } else {
            f32::from(hour % 12) * 30.
        })
        .to_radians();
        let center = (112. + radius * angle.sin(), 112. - radius * angle.cos());
        let owner = cx.weak_entity();
        let events = owner.clone();
        let accent = mobile_date_accent();
        let mut dial = div()
            .id(key(format!("hour-dial-{}-{}", self.column, self.item)))
            .test_support()
            .role(Role::Slider)
            .aria_label(if minute_view { "Minutes" } else { "Hours" })
            .track_focus(&picker.focus)
            .tab_stop(true)
            .relative()
            .size(rems(14.))
            .rounded_full()
            .bg(gpui_kit::rgb(0xf5f5f5))
            .on_key_down(
                cx.listener(move |cell, event: &gpui_kit::KeyDownEvent, w, cx| {
                    let Some(p) = cell.hour_picker.as_ref().filter(|p| p.id == id) else {
                        return;
                    };
                    let delta = match event.keystroke.key.as_str() {
                        "left" | "down" => -1,
                        "right" | "up" => 1,
                        _ => return,
                    };
                    let time = p.candidate.read(cx).time();
                    let (part, min, max, current) = if p.minute_view {
                        (1, 0, 59, i32::from(time.minute()))
                    } else if p.cycle == UserTimeFormat::TwelveHour {
                        (0, 1, 12, (i32::from(time.hour()) + 11) % 12 + 1)
                    } else {
                        (0, 0, 23, i32::from(time.hour()))
                    };
                    let next = (current + delta - min).rem_euclid(max - min + 1) + min;
                    cell.choose_hour_value(id, part, next as u8, false, w, cx);
                    w.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .child(
                gpui_kit::canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let unit = bounds.size.width / 224.;
                        let mut line = gpui_kit::PathBuilder::stroke(unit * 2.);
                        line.move_to(bounds.center());
                        line.line_to(
                            bounds.origin + gpui_kit::point(unit * center.0, unit * center.1),
                        );
                        if let Ok(path) = line.build() {
                            w.paint_path(path, accent);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .absolute()
                    .left(rems((center.0 - 20.) / 16.))
                    .top(rems((center.1 - 20.) / 16.))
                    .size(rems(2.5))
                    .rounded_full()
                    .bg(accent),
            )
            .child(
                div()
                    .absolute()
                    .left(rems(109. / 16.))
                    .top(rems(109. / 16.))
                    .size(rems(6. / 16.))
                    .rounded_full()
                    .bg(accent),
            );
        let rings = if !minute_view && cycle == UserTimeFormat::TwentyFourHour {
            2
        } else {
            1
        };
        for ring in 0..rings {
            for step in 0..12_u8 {
                let value = if minute_view {
                    step * 5
                } else if cycle == UserTimeFormat::TwelveHour || ring == 1 {
                    if step == 0 { 12 } else { step }
                } else if step == 0 {
                    0
                } else {
                    step + 12
                };
                let radius = if ring == 1 { 54. } else { 90. };
                let angle = (f32::from(step) * 30.).to_radians();
                let (x, y) = (112. + radius * angle.sin(), 112. - radius * angle.cos());
                dial = dial.child(
                    gpui_kit::base::Button::new(key(format!(
                        "hour-dial-value-{}-{}-{value}",
                        self.column, self.item
                    )))
                    .accessibility_label(if minute_view {
                        format!("{value:02} minutes")
                    } else {
                        format!("{value} hours")
                    })
                    .aria_selected(value == selected)
                    .absolute()
                    .left(rems((x - 20.) / 16.))
                    .top(rems((y - 20.) / 16.))
                    .size(rems(2.5))
                    .rounded_full()
                    .tab_stop(false)
                    .text_color(if value == selected {
                        gpui_kit::rgb(0xffffff)
                    } else {
                        gpui_kit::rgb(0x212121)
                    })
                    .child(
                        div()
                            .text_size(rems(if ring == 1 { 0.75 } else { 1. }))
                            .line_height(rems(2.5))
                            .child(if minute_view {
                                format!("{value:02}")
                            } else {
                                value.to_string()
                            }),
                    )
                    .on_click(cx.listener(move |cell, _, w, cx| {
                        cell.choose_hour_value(id, usize::from(minute_view), value, true, w, cx)
                    })),
                );
            }
        }
        if minute_view && minute % 5 != 0 {
            dial = dial.child(
                div()
                    .absolute()
                    .left(rems((center.0 - 2.) / 16.))
                    .top(rems((center.1 - 2.) / 16.))
                    .size(rems(0.25))
                    .rounded_full()
                    .bg(gpui_kit::rgb(0xffffff)),
            );
        }
        dial.child(
            gpui_kit::canvas(
                move |bounds, w, _| {
                    (
                        bounds,
                        w.insert_hitbox(bounds, gpui_kit::HitboxBehavior::Normal),
                    )
                },
                move |_, (bounds, _), w, _| {
                    let down = events.clone();
                    w.on_mouse_event(move |event: &gpui_kit::MouseDownEvent, phase, w, cx| {
                        if !phase.capture()
                            || event.button != gpui_kit::MouseButton::Left
                            || !bounds.contains(&event.position)
                        {
                            return;
                        }
                        let mut claimed = false;
                        let _ = down.update(cx, |cell, cx| {
                            if cell.hour_dial_pointer(id, bounds, event.position, false, w, cx) {
                                if let Some(p) = cell.hour_picker.as_mut().filter(|p| p.id == id) {
                                    p.drag_start = Some(event.position);
                                    p.focus.focus(w, cx);
                                }
                                claimed = true;
                            }
                        });
                        if claimed {
                            w.prevent_default();
                            cx.stop_propagation();
                        }
                    });
                    let moved = events.clone();
                    w.on_mouse_event(move |event: &gpui_kit::MouseMoveEvent, phase, w, cx| {
                        if !phase.capture() || !event.dragging() {
                            return;
                        }
                        let _ = moved.update(cx, |cell, cx| {
                            if cell
                                .hour_picker
                                .as_ref()
                                .is_some_and(|p| p.id == id && p.drag_start.is_some())
                            {
                                cell.hour_dial_pointer(id, bounds, event.position, false, w, cx);
                                cx.stop_propagation();
                            }
                        });
                    });
                    let up = events.clone();
                    w.on_mouse_event(move |event: &gpui_kit::MouseUpEvent, phase, w, cx| {
                        if !phase.capture() || event.button != gpui_kit::MouseButton::Left {
                            return;
                        }
                        let _ = up.update(cx, |cell, cx| {
                            if cell
                                .hour_picker
                                .as_ref()
                                .is_some_and(|p| p.id == id && p.drag_start.is_some())
                            {
                                cell.hour_dial_pointer(id, bounds, event.position, true, w, cx);
                                if let Some(p) = cell.hour_picker.as_mut().filter(|p| p.id == id) {
                                    p.drag_start = None;
                                }
                                cx.stop_propagation();
                            }
                        });
                    });
                    w.on_mouse_event(move |event: &gpui_kit::TouchDragEvent, phase, w, cx| {
                        if !phase.capture() {
                            return;
                        }
                        let mut claimed = false;
                        let _ = owner.update(cx, |cell, cx| {
                            if event.phase == gpui_kit::TouchPhase::Started {
                                if w.default_prevented() || !bounds.contains(&event.start_position)
                                {
                                    return;
                                }
                                if cell.hour_dial_pointer(id, bounds, event.position, false, w, cx)
                                {
                                    if let Some(p) =
                                        cell.hour_picker.as_mut().filter(|p| p.id == id)
                                    {
                                        p.drag_start = Some(event.start_position);
                                        p.focus.focus(w, cx);
                                    }
                                    claimed = true;
                                }
                            } else if cell.hour_picker.as_ref().is_some_and(|p| {
                                p.id == id && p.drag_start == Some(event.start_position)
                            }) {
                                claimed = true;
                                if event.phase != gpui_kit::TouchPhase::Cancelled {
                                    cell.hour_dial_pointer(
                                        id,
                                        bounds,
                                        event.position,
                                        event.phase == gpui_kit::TouchPhase::Ended,
                                        w,
                                        cx,
                                    );
                                }
                                if matches!(
                                    event.phase,
                                    gpui_kit::TouchPhase::Ended | gpui_kit::TouchPhase::Cancelled
                                ) {
                                    if let Some(p) =
                                        cell.hour_picker.as_mut().filter(|p| p.id == id)
                                    {
                                        p.drag_start = None;
                                    }
                                }
                            }
                        });
                        if claimed {
                            w.prevent_default();
                            cx.stop_propagation();
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
    }
    fn hour_picker_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let picker = self.hour_picker.as_ref().unwrap();
        let id = picker.id;
        let keyboard = picker.keyboard;
        let minute_view = picker.minute_view;
        let cycle = picker.cycle;
        let time = picker.candidate.read(cx).time();
        let hour = time.hour() as u8;
        let minute = time.minute() as u8;
        let focus = picker.focus.clone();
        let accent = mobile_date_accent();
        let white: gpui_kit::Hsla = gpui_kit::rgb(0xffffff).into();
        let mut header = div()
            .flex_none()
            .w_full()
            .h(rems(if keyboard { 5. } else { 6.25 }))
            .bg(accent)
            .text_color(white);
        if keyboard {
            header = header.flex().items_center().px(rems(1.5)).child(
                div()
                    .text_size(rems(2.125))
                    .line_height(rems(2.5))
                    .font_medium()
                    .child("Set time"),
            );
        } else {
            let shown_hour = if cycle == UserTimeFormat::TwelveHour {
                ((hour + 11) % 12 + 1).to_string()
            } else {
                format!("{hour:02}")
            };
            header = header
                .flex()
                .items_center()
                .justify_center()
                .child(
                    gpui_kit::base::Button::new(key(format!(
                        "hour-picker-hour-{}-{}",
                        self.column, self.item
                    )))
                    .accessibility_label("Select hours")
                    .text_color(if minute_view { white.alpha(0.6) } else { white })
                    .h_full()
                    .child(
                        div()
                            .text_size(rems(3.75))
                            .line_height(rems(4.5))
                            .child(shown_hour),
                    )
                    .on_click(cx.listener(move |cell, _, w, cx| {
                        if let Some(p) = cell.hour_picker.as_mut().filter(|p| p.id == id) {
                            p.minute_view = false;
                            p.focus.focus(w, cx);
                            cx.notify();
                        }
                    })),
                )
                .child(
                    div()
                        .px(rems(0.125))
                        .text_size(rems(3.75))
                        .line_height(rems(4.5))
                        .child(":"),
                )
                .child(
                    gpui_kit::base::Button::new(key(format!(
                        "hour-picker-minute-{}-{}",
                        self.column, self.item
                    )))
                    .accessibility_label("Select minutes")
                    .text_color(if minute_view { white } else { white.alpha(0.6) })
                    .h_full()
                    .child(
                        div()
                            .text_size(rems(3.75))
                            .line_height(rems(4.5))
                            .child(format!("{minute:02}")),
                    )
                    .on_click(cx.listener(move |cell, _, w, cx| {
                        if let Some(p) = cell.hour_picker.as_mut().filter(|p| p.id == id) {
                            p.minute_view = true;
                            p.focus.focus(w, cx);
                            cx.notify();
                        }
                    })),
                );
            if cycle == UserTimeFormat::TwelveHour {
                let mut periods = div().flex().flex_col().ml(rems(0.5));
                for (period, label) in ["AM", "PM"].into_iter().enumerate() {
                    periods = periods.child(
                        gpui_kit::base::Button::new(key(format!(
                            "hour-picker-period-{}-{}-{period}",
                            self.column, self.item
                        )))
                        .accessibility_label(label)
                        .h(rems(2.))
                        .text_color(if hour / 12 == period as u8 {
                            white
                        } else {
                            white.alpha(0.6)
                        })
                        .child(
                            div()
                                .text_size(rems(1.))
                                .line_height(rems(1.25))
                                .font_medium()
                                .child(label),
                        )
                        .on_click(cx.listener(move |cell, _, w, cx| {
                            cell.choose_hour_value(id, 2, period as u8, false, w, cx)
                        })),
                    );
                }
                header = header.child(periods);
            }
        }
        let mut body =
            div()
                .relative()
                .flex_none()
                .w_full()
                .h(rems(if keyboard { 8. } else { 15. }));
        if keyboard {
            let picker = self.hour_picker.as_ref().unwrap();
            let error = picker.error;
            let inputs = picker.inputs.clone();
            let period_open = picker.period_open;
            let mut row = div().flex().items_start().w_full();
            for (part, input) in inputs.iter().enumerate() {
                if part == 1 {
                    row = row.child(
                        div()
                            .text_size(rems(1.5))
                            .line_height(rems(2.625))
                            .child(":"),
                    );
                }
                row = row.child(
                    div()
                        .w(rems(3.125))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            Input::new(input)
                                .id(key(format!(
                                    "hour-picker-input-{part}-{}-{}",
                                    self.column, self.item
                                )))
                                .aria_label(if part == 0 { "hour" } else { "minute" })
                                .small()
                                .w_full()
                                .map(|input| gpui_kit::Styled::h(input, rems(2.625)))
                                .px(rems(0.1875))
                                .py_0()
                                .bg(gpui_kit::rgb(0xffffff))
                                .text_color(gpui_kit::rgb(0x212121))
                                .text_size(rems(1.5))
                                .line_height(rems(1.875))
                                .focus_bordered(false)
                                .border_0()
                                .border_b_1()
                                .border_color(if error {
                                    cx.theme().danger
                                } else {
                                    gpui_kit::rgb(0x777777).into()
                                })
                                .rounded_none(),
                        )
                        .when(!error, |column| {
                            column.child(
                                div()
                                    .text_size(rems(0.875))
                                    .line_height(rems(1.0625))
                                    .child(if part == 0 { "hour" } else { "minute" }),
                            )
                        }),
                );
            }
            row = row.child(div().flex_1());
            if cycle == UserTimeFormat::TwelveHour {
                let changed = cx.weak_entity();
                let menu = changed.clone();
                row = row.child(
                    Popover::new(key(format!(
                        "hour-period-popup-{}-{}",
                        self.column, self.item
                    )))
                    .open(period_open)
                    .p_0()
                    .on_open_change(move |open, _, cx| {
                        let _ = changed.update(cx, |cell, cx| {
                            if let Some(p) = cell.hour_picker.as_mut().filter(|p| p.id == id) {
                                p.period_open = *open;
                                cx.notify();
                            }
                        });
                    })
                    .trigger(
                        Button::new(key(format!(
                            "hour-picker-period-select-{}-{}",
                            self.column, self.item
                        )))
                        .ghost()
                        .w(rems(5.))
                        .h(rems(2.625))
                        .px(rems(0.625))
                        .justify_between()
                        .label(if hour < 12 { "AM" } else { "PM" })
                        .child(
                            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::ChevronDown)
                                .size(rems(1.)),
                        ),
                    )
                    .content(move |_, _, cx| {
                        menu.update(cx, |cell, cx| {
                            let mut choices = div()
                                .w(rems(5.))
                                .bg(gpui_kit::rgb(0xffffff))
                                .text_color(gpui_kit::rgb(0x212121))
                                .flex()
                                .flex_col();
                            for (period, label) in ["AM", "PM"].into_iter().enumerate() {
                                choices = choices.child(
                                    Button::new(key(format!(
                                        "hour-period-choice-{}-{}-{period}",
                                        cell.column, cell.item
                                    )))
                                    .ghost()
                                    .w_full()
                                    .h(rems(2.5))
                                    .label(label)
                                    .on_click(cx.listener(move |cell, _, w, cx| {
                                        cell.choose_hour_value(id, 2, period as u8, false, w, cx);
                                        if let Some(p) =
                                            cell.hour_picker.as_mut().filter(|p| p.id == id)
                                        {
                                            p.period_open = false;
                                        }
                                        cx.notify();
                                    })),
                                );
                            }
                            choices.into_any_element()
                        })
                        .unwrap_or_else(|_| div().into_any_element())
                    }),
                );
            }
            body = body
                .px(rems(1.5))
                .pt(rems(1.625))
                .child(
                    div()
                        .text_size(rems(0.875))
                        .line_height(rems(1.0625))
                        .font_medium()
                        .mb(rems(0.5))
                        .child("Type in time"),
                )
                .child(row);
            if error {
                body = body.child(
                    div()
                        .id(key(format!(
                            "hour-picker-error-{}-{}",
                            self.column, self.item
                        )))
                        .test_support()
                        .role(Role::Alert)
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child("Enter a valid time"),
                );
            }
        } else {
            body = body
                .flex()
                .justify_center()
                .pt(rems(1.))
                .child(self.hour_dial(cx));
        }
        let mut footer = div()
            .relative()
            .flex_none()
            .h(rems(9.625))
            .w_full()
            .pr(rems(1.5))
            .py(rems(0.3125))
            .flex()
            .flex_col()
            .items_end();
        for (action, label) in ["Set", "Cancel", "Clear"].into_iter().enumerate() {
            footer = footer.child(
                Button::new(key(format!(
                    "hour-picker-{}-{}-{}",
                    label.to_lowercase(),
                    self.column,
                    self.item
                )))
                .ghost()
                .w(rems(4.))
                .h(rems(3.))
                .p_0()
                .text_sm()
                .text_color(accent)
                .label(label)
                .on_click(cx.listener(move |cell, _, w, cx| {
                    if cell.hour_picker.as_ref().is_some_and(|p| p.id == id) {
                        match action {
                            0 => cell.set_hour_picker(false, w, cx),
                            1 => cell.close_hour_picker(w, cx),
                            _ => cell.set_hour_picker(true, w, cx),
                        }
                    }
                })),
            );
        }
        footer = footer.child(
            Button::new(key(format!(
                "hour-picker-mode-{}-{}",
                self.column, self.item
            )))
            .ghost()
            .absolute()
            .left(rems(0.75))
            .top(rems(3.3125))
            .w(rems(3.))
            .h(rems(3.))
            .p_0()
            .accessibility_label(if keyboard {
                "Switch to clock mode for the time input."
            } else {
                "Switch to text input mode for the time input."
            })
            .child(
                gpui_kit::component::Icon::new(if keyboard {
                    gpui_kit::assets::IconName::Clock
                } else {
                    gpui_kit::assets::IconName::Keyboard
                })
                .size(rems(1.5)),
            )
            .on_click(cx.listener(move |cell, _, w, cx| cell.toggle_hour_keyboard(id, w, cx))),
        );
        let panel = div()
            .id(key(format!("hour-picker-{}-{}", self.column, self.item)))
            .test_support()
            .occlude()
            .flex()
            .flex_col()
            .w(rems(18.125)
                .to_pixels(w.rem_size())
                .min(w.viewport_size().width - gpui_kit::px(16.)))
            .max_h(w.viewport_size().height - gpui_kit::px(16.))
            .overflow_y_scroll()
            .bg(gpui_kit::rgb(0xffffff))
            .text_color(gpui_kit::rgb(0x212121))
            .child(header)
            .child(body)
            .child(footer);
        let closed = cx.weak_entity();
        let accepted = closed.clone();
        gpui_kit::base::Dialog::new(cx)
            .layer(gpui_kit::base::POPUP_PRIORITY, true)
            .focus_handle(focus)
            .accessibility_label("Set time")
            .open(true)
            .on_open_change(move |shown, _, w, cx| {
                if !shown {
                    let _ = closed.update(cx, |cell, cx| {
                        if cell.hour_picker.as_ref().is_some_and(|p| p.id == id) {
                            cell.close_hour_picker(w, cx);
                        }
                    });
                }
            })
            .on_ok(move |_, w, cx| {
                let mut close = true;
                let _ = accepted.update(cx, |cell, cx| {
                    if cell.hour_picker.as_ref().is_some_and(|p| p.id == id) {
                        cell.set_hour_picker(false, w, cx);
                        close = cell.hour_picker.is_none();
                    }
                });
                close
            })
            .backdrop(div().size_full().bg(gpui_kit::rgba(0x00000099)))
            .popup(panel)
            .into_any_element()
    }
    fn desktop_hour_picker(&self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.hour_picker.as_ref().unwrap();
        let id = p.id;
        let cycle = p.cycle;
        let time = p.candidate.read(cx).time();
        let hour = time.hour() as u8;
        let minute = time.minute() as u8;
        let parts = if cycle == UserTimeFormat::TwelveHour {
            3
        } else {
            2
        };
        let mut panel = div()
            .id(key(format!(
                "hour-desktop-picker-{}-{}",
                self.column, self.item
            )))
            .test_support()
            .role(Role::Dialog)
            .aria_label("Choose time")
            .track_focus(&p.focus)
            .tab_stop(true)
            .flex()
            .w(rems(if parts == 3 { 10.75 } else { 7.25 }))
            .h(rems(16.25))
            .max_h(w.viewport_size().height - gpui_kit::px(16.))
            .border_2()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::base::actions::Cancel, w, cx| {
                    cell.escape_desktop_hour_picker(w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::base::actions::Confirm, w, cx| {
                    cell.set_hour_picker(false, w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_key_down(
                cx.listener(move |cell, event: &gpui_kit::KeyDownEvent, w, cx| {
                    let Some(p) = cell.hour_picker.as_mut().filter(|p| p.id == id) else {
                        return;
                    };
                    let part = p.active_column;
                    let cycle = p.cycle;
                    let time = p.candidate.read(cx).time();
                    let (min, max, current) = match part {
                        0 if cycle == UserTimeFormat::TwelveHour => {
                            (1, 12, (i32::from(time.hour()) + 11) % 12 + 1)
                        }
                        0 => (0, 23, i32::from(time.hour())),
                        1 => (0, 59, i32::from(time.minute())),
                        _ => (0, 1, i32::from(time.hour()) / 12),
                    };
                    match event.keystroke.key.as_str() {
                        "left" => {
                            p.active_column = part.saturating_sub(1);
                            cx.notify();
                        }
                        "right" => {
                            p.active_column = (part + 1).min(p.columns.len() - 1);
                            cx.notify();
                        }
                        "up" | "down" | "home" | "end" => {
                            let next = match event.keystroke.key.as_str() {
                                "home" => min,
                                "end" => max,
                                "up" => (current - 1 - min).rem_euclid(max - min + 1) + min,
                                _ => (current + 1 - min).rem_euclid(max - min + 1) + min,
                            };
                            cell.choose_hour_value(id, part, next as u8, false, w, cx);
                            if let Some(p) = &cell.hour_picker {
                                p.columns[part].scroll_to_item(
                                    (next - min) as usize,
                                    gpui_kit::ScrollStrategy::Nearest,
                                );
                            }
                        }
                        "escape" => cell.escape_desktop_hour_picker(w, cx),
                        "enter" => cell.set_hour_picker(false, w, cx),
                        _ => return,
                    }
                    w.prevent_default();
                    cx.stop_propagation();
                }),
            );
        for part in 0..parts {
            let count = match part {
                0 if cycle == UserTimeFormat::TwelveHour => 12,
                0 => 24,
                1 => 60,
                _ => 2,
            };
            let selected = match part {
                0 if cycle == UserTimeFormat::TwelveHour => (hour + 11) % 12 + 1,
                0 => hour,
                1 => minute,
                _ => hour / 12,
            };
            let sizes = Rc::new(vec![
                gpui_kit::size(
                    rems(3.5).to_pixels(w.rem_size()),
                    rems(2.25).to_pixels(w.rem_size())
                );
                count
            ]);
            let scroll = p.columns[part].clone();
            panel = panel.child(
                div()
                    .id(key(format!(
                        "hour-column-{part}-{}-{}",
                        self.column, self.item
                    )))
                    .test_support()
                    .role(Role::List)
                    .aria_label(match part {
                        0 => "Hours",
                        1 => "Minutes",
                        _ => "AM/PM",
                    })
                    .w(rems(3.5))
                    .h_full()
                    .min_h_0()
                    .child(
                        gpui_kit::component::v_virtual_list(
                            cx.entity(),
                            key(format!(
                                "hour-column-scroll-{part}-{}-{}",
                                self.column, self.item
                            )),
                            sizes,
                            move |cell, range, _, cx| {
                                range
                                    .map(|row| {
                                        let value =
                                            if part == 0 && cycle == UserTimeFormat::TwelveHour {
                                                row as u8 + 1
                                            } else {
                                                row as u8
                                            };
                                        let label = if part == 2 {
                                            if value == 0 { "AM".into() } else { "PM".into() }
                                        } else {
                                            format!("{value:02}")
                                        };
                                        gpui_kit::base::Button::new(key(format!(
                                            "hour-column-value-{part}-{value}-{}-{}",
                                            cell.column, cell.item
                                        )))
                                        .accessibility_label(label.clone())
                                        .aria_selected(value == selected)
                                        .tab_stop(false)
                                        .w_full()
                                        .h(rems(2.25))
                                        .text_size(rems(0.875))
                                        .line_height(rems(2.25))
                                        .when(value == selected, |button| {
                                            button
                                                .bg(gpui_kit::rgb(0x0078d7))
                                                .text_color(gpui_kit::rgb(0xffffff))
                                        })
                                        .child(label)
                                        .on_click(cx.listener(move |cell, _, w, cx| {
                                            if let Some(p) =
                                                cell.hour_picker.as_mut().filter(|p| p.id == id)
                                            {
                                                p.active_column = part;
                                                p.focus.focus(w, cx);
                                            }
                                            cell.choose_hour_value(id, part, value, false, w, cx);
                                        }))
                                        .into_any_element()
                                    })
                                    .collect()
                            },
                        )
                        .track_scroll(&scroll),
                    ),
            );
        }
        panel.into_any_element()
    }
    fn hour_segments_field(&self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let segments = self.hour_segments.as_ref().unwrap();
        let visit = segments.visit;
        let inputs = segments.inputs.clone();
        let focused = inputs
            .iter()
            .any(|input| input.read(cx).focus_handle(cx).is_focused(w));
        let mut field = div()
            .id(key(format!("hour-input-{}-{}", self.column, self.item)))
            .test_support()
            .w_full()
            .min_w_0()
            .h(rems(1.375))
            .flex()
            .items_center()
            .px(rems(0.125))
            .border_1()
            .rounded(rems(0.125))
            .bg(cx.theme().popover)
            .border_color(if focused {
                cx.theme().ring
            } else {
                cx.theme().input
            });
        for (part, input) in inputs.into_iter().enumerate() {
            if part == 1 {
                field = field.child(
                    div()
                        .flex_none()
                        .text_size(rems(0.875))
                        .line_height(rems(1.0625))
                        .child(":"),
                );
            }
            if part == 2 {
                field = field.child(div().w(rems(0.3125)).flex_none());
            }
            field = field.child(
                Input::new(&input)
                    .id(key(format!(
                        "hour-segment-{part}-{}-{}",
                        self.column, self.item
                    )))
                    .aria_label(match part {
                        0 => "Hours",
                        1 => "Minutes",
                        _ => "AM/PM",
                    })
                    .small()
                    .w(rems(1.3125))
                    .min_w_0()
                    .flex_none()
                    .map(|input| gpui_kit::Styled::h(input, rems(1.25)))
                    .px_0()
                    .py_0()
                    .border_0()
                    .focus_bordered(false)
                    .rounded_none()
                    .bg(cx.theme().popover)
                    .text_size(rems(0.875))
                    .line_height(rems(1.0625))
                    .disabled(!self.editable || self.blocked)
                    .map(|input| div().flex_none().child(input))
                    .capture_key_down(cx.listener(
                        move |cell, event: &gpui_kit::KeyDownEvent, w, cx| {
                            if !cell
                                .hour_segments
                                .as_ref()
                                .is_some_and(|s| s.visit == visit)
                            {
                                return;
                            }
                            if event.keystroke.key == "a"
                                && (event.keystroke.modifiers.control
                                    || event.keystroke.modifiers.platform)
                            {
                                if part < 2 {
                                    cell.hour_segments.as_mut().unwrap().prefix[part].clear();
                                }
                                return;
                            }
                            match event.keystroke.key.as_str() {
                                "up" | "down" => cell.step_hour_segment(
                                    visit,
                                    part,
                                    if event.keystroke.key == "up" { 1 } else { -1 },
                                    w,
                                    cx,
                                ),
                                "left" | "right" | "tab" => {
                                    let s = cell.hour_segments.as_ref().unwrap();
                                    let forward = event.keystroke.key == "right"
                                        || event.keystroke.key == "tab"
                                            && !event.keystroke.modifiers.shift;
                                    let next = if forward {
                                        part.checked_add(1).filter(|next| *next < s.inputs.len())
                                    } else {
                                        part.checked_sub(1)
                                    };
                                    let Some(next) = next else {
                                        return;
                                    };
                                    s.inputs[next].update(cx, |input, cx| {
                                        input.focus(w, cx);
                                        input.select_all(w, cx);
                                    });
                                }
                                _ => return,
                            }
                            w.prevent_default();
                            cx.stop_propagation();
                        },
                    ))
                    .on_mouse_up(
                        gpui_kit::MouseButton::Left,
                        cx.listener(move |cell, _, w, cx| {
                            if let Some(s) =
                                cell.hour_segments.as_mut().filter(|s| s.visit == visit)
                            {
                                if part < 2 {
                                    s.prefix[part].clear();
                                }
                                let input = s.inputs[part].clone();
                                input.update(cx, |input, cx| {
                                    if input.focus_handle(cx).is_focused(w) {
                                        input.select_all(w, cx);
                                    }
                                });
                            }
                        }),
                    ),
            );
        }
        let opening = cx.weak_entity();
        let content = opening.clone();
        let picker_focus = self
            .hour_picker
            .as_ref()
            .map_or_else(|| self.color_focus.clone(), |p| p.focus.clone());
        field = field.child(div().flex_1()).child(
            Popover::new(key(format!(
                "hour-clock-popup-{}-{}",
                self.column, self.item
            )))
            .open(self.hour_picker.is_some())
            .p_0()
            .track_focus(&picker_focus)
            .on_open_change(move |shown, w, cx| {
                let _ = opening.update(cx, |cell, cx| {
                    if *shown {
                        cell.open_hour_picker(w, cx);
                    } else {
                        cell.close_hour_picker(w, cx);
                    }
                });
            })
            .trigger(
                Button::new(key(format!("hour-clock-{}-{}", self.column, self.item)))
                    .ghost()
                    .w(rems(1.375))
                    .h(rems(1.25))
                    .p_0()
                    .track_focus(&self.color_focus)
                    .accessibility_label("Choose time")
                    .disabled(!self.editable || self.blocked)
                    .child(
                        gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Clock)
                            .size(rems(0.875)),
                    ),
            )
            .content(move |_, w, cx| {
                content
                    .update(cx, |cell, cx| {
                        if cell.hour_picker.is_some() {
                            cell.desktop_hour_picker(w, cx)
                        } else {
                            div().into_any_element()
                        }
                    })
                    .unwrap_or_else(|_| div().into_any_element())
            }),
        );
        self.input_feedback(field, "hour", 0, w, cx)
    }
    fn hour_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let raw = self.current_raw(cx);
        let mut panel = div()
            .id(key(format!("hour-editor-{}-{}", self.column, self.item)))
            .test_support()
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w(rems(22.5)
                .to_pixels(w.rem_size())
                .min(w.viewport_size().width - gpui_kit::px(16.)))
            .max_h(w.viewport_size().height - gpui_kit::px(16.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    if cell.hour_picker.is_some() {
                        if cell.presentation.is_touch() {
                            cell.close_hour_picker(w, cx);
                        } else {
                            cell.escape_desktop_hour_picker(w, cx);
                        }
                    } else {
                        cell.close_scalar(true, w, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Enter, w, cx| {
                    if cell.hour_picker.is_some() {
                        cell.set_hour_picker(false, w, cx);
                    } else {
                        cell.apply_hour(false, w, cx);
                    }
                    cx.stop_propagation();
                }),
            );
        if self.accepted.as_ref().map(|c| &c.value) != self.hour_open_value.as_ref() {
            let accepted = self.accepted_text();
            let message = format!(
                "Changed while you were editing. Latest saved: {}. Your draft is unchanged.",
                if accepted.is_empty() {
                    "Empty"
                } else {
                    accepted
                }
            );
            for index in 0..2 {
                panel = panel.child(
                    div()
                        .id(key(format!(
                            "hour-changed-{}-{}-{index}",
                            self.column, self.item
                        )))
                        .test_support()
                        .role(Role::Status)
                        .text_size(rems(0.75))
                        .line_height(rems(1.0625))
                        .py(rems(0.4375))
                        .px(rems(0.5625))
                        .border_1()
                        .rounded(rems(0.25))
                        .bg(gpui_kit::rgb(0xfff6d5))
                        .border_color(gpui_kit::rgb(0xd9bc62))
                        .text_color(gpui_kit::rgb(0x725200))
                        .child(message.clone().test_text(message.clone())),
                );
            }
        }
        let field = if self.presentation.is_touch()
            && !self.time_text_fallback
            && (self.binding.has_local_clock() || hour_parts(&raw).is_some())
        {
            let shown = if raw.is_empty() {
                String::new()
            } else {
                hour_trigger_caption(&raw, self.time_trigger_cycle)
            };
            gpui_kit::base::Button::new(key(format!("hour-input-{}-{}", self.column, self.item)))
                .accessibility_label(format!(
                    "Hour for {}: {}",
                    self.title,
                    if shown.is_empty() { "Empty" } else { &shown }
                ))
                .track_focus(&self.color_focus)
                .disabled(!self.editable || self.blocked)
                .w_full()
                .h(rems(1.375))
                .px(rems(0.125))
                .border_1()
                .border_color(cx.theme().input)
                .rounded(rems(0.125))
                .flex()
                .items_center()
                .justify_between()
                .child(div().min_w_0().truncate().child(shown))
                .child(
                    gpui_kit::component::Icon::new(gpui_kit::assets::IconName::ChevronDown)
                        .size(rems(0.875)),
                )
                .on_click(cx.listener(|cell, _, w, cx| cell.open_hour_picker(w, cx)))
                .into_any_element()
        } else {
            self.hour_segments_field(w, cx)
        };
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .py(rems(0.375))
                .child(div().text_sm().line_height(rems(1.)).child("Hour"))
                .child(field),
        );
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!("hour-error-{}-{}", self.column, self.item)))
                    .role(Role::Alert)
                    .test_support()
                    .text_sm()
                    .child(error.clone()),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .items_stretch()
                .gap_0()
                .child(
                    Button::new(key(format!("hour-apply-{}-{}", self.column, self.item)))
                        .ghost()
                        .track_focus(&self.scalar_apply)
                        .h(rems(1.625))
                        .text_sm()
                        .label("Apply")
                        .disabled(!self.editable || self.blocked)
                        .on_click(cx.listener(|cell, _, w, cx| cell.apply_hour(false, w, cx))),
                )
                .child(
                    Button::new(key(format!("hour-clear-{}-{}", self.column, self.item)))
                        .ghost()
                        .h(rems(1.625))
                        .text_sm()
                        .label("Clear value")
                        .disabled(!self.editable || self.blocked)
                        .on_click(cx.listener(|cell, _, w, cx| cell.apply_hour(true, w, cx))),
                )
                .child(
                    Button::new(key(format!("hour-cancel-{}-{}", self.column, self.item)))
                        .ghost()
                        .h(rems(1.625))
                        .text_sm()
                        .label("Cancel")
                        .on_click(cx.listener(|cell, _, w, cx| cell.discard_scalar(w, cx))),
                ),
        );
        if self.hour_picker.is_some() && self.presentation.is_touch() {
            panel = panel.child(self.hour_picker_dialog(w, cx));
        }
        panel.into_any_element()
    }
    fn country_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_country_inputs(w, cx);
        let fields = [
            (
                0,
                self.input.clone(),
                "Country code (two uppercase letters)",
            ),
            (
                1,
                self.country_name.as_ref().unwrap().clone(),
                "Country name",
            ),
        ];
        let touch = self.presentation.is_touch();
        let mut panel = div()
            .id(key(format!("country-editor-{}-{}", self.column, self.item)))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .when(touch, |panel| panel.track_focus(&self.focus))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w((w.viewport_size().width - gpui_kit::px(16.)).min(gpui_kit::px(360.)))
            .max_h(gpui_kit::px(380.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.close_scalar(true, w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Enter, w, cx| {
                    cell.apply_country(false, w, cx);
                    cx.stop_propagation();
                }),
            );
        for (part, input, label) in fields {
            let focused =
                self.editable && !self.blocked && input.read(cx).focus_handle(cx).is_focused(w);
            let focus_color = cx.theme().ring;
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(rems(0.375))
                    .min_w_0()
                    .child(div().text_sm().line_height(rems(1.)).child(label))
                    .child(
                        Input::new(&input)
                            .small()
                            .id(key(format!(
                                "country-input-{part}-{}-{}",
                                self.column, self.item
                            )))
                            .aria_label(format!("{label} for {}", self.title))
                            .disabled(!self.editable || self.blocked)
                            .w_full()
                            .rounded(rems(0.25))
                            .focus_bordered(false)
                            .when(focused, |input| input.border_color(focus_color))
                            .when(touch, |input| input.large())
                            .map(|input| Styled::h(input, rems(if touch { 2.75 } else { 1.375 }))),
                    ),
            );
        }
        if self.accepted_revision() > self.baseline {
            let latest = self
                .accepted
                .as_ref()
                .map(|cell| match &cell.value {
                    CellValue::Country(value) => country_summary(value.as_ref()),
                    _ => String::new(),
                })
                .unwrap_or_default();
            let message = format!(
                "Changed while you were editing. Latest saved: {}. Your draft is unchanged.",
                if latest.is_empty() { "Empty" } else { &latest }
            );
            panel = panel.child(
                div()
                    .id(key(format!(
                        "country-changed-{}-{}",
                        self.column, self.item
                    )))
                    .role(Role::Status)
                    .test_support()
                    .text_sm()
                    .child(message.clone().test_text(message)),
            );
        }
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!("country-error-{}-{}", self.column, self.item)))
                    .role(Role::Alert)
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new(key(format!("country-apply-{}-{}", self.column, self.item)))
                            .label("Apply")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(
                                cx.listener(|cell, _, w, cx| cell.apply_country(false, w, cx)),
                            ),
                    )
                    .child(
                        Button::new(key(format!("country-clear-{}-{}", self.column, self.item)))
                            .label("Clear value")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(
                                cx.listener(|cell, _, w, cx| cell.apply_country(true, w, cx)),
                            ),
                    )
                    .child(
                        Button::new(key(format!("country-cancel-{}-{}", self.column, self.item)))
                            .label("Cancel")
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(cx.listener(|cell, _, w, cx| cell.discard_scalar(w, cx))),
                    ),
            )
            .into_any_element()
    }
    fn location_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_location_inputs(w, cx);
        let fields = [
            (0, self.input.clone(), "Address"),
            (
                1,
                self.location_latitude.as_ref().unwrap().clone(),
                "Latitude",
            ),
            (
                2,
                self.location_longitude.as_ref().unwrap().clone(),
                "Longitude",
            ),
        ];
        let touch = self.presentation.is_touch();
        let mut panel = div()
            .id(key(format!(
                "location-editor-{}-{}",
                self.column, self.item
            )))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .when(touch, |panel| panel.track_focus(&self.focus))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w((w.viewport_size().width - gpui_kit::px(16.)).min(gpui_kit::px(360.)))
            .max_h(gpui_kit::px(380.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.close_scalar(true, w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Enter, w, cx| {
                    cell.apply_location(false, w, cx);
                    cx.stop_propagation();
                }),
            );
        for (part, input, label) in fields {
            let focused =
                self.editable && !self.blocked && input.read(cx).focus_handle(cx).is_focused(w);
            let focus_color = cx.theme().ring;
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(rems(0.375))
                    .min_w_0()
                    .child(div().text_sm().line_height(rems(1.)).child(label))
                    .child(
                        Input::new(&input)
                            .small()
                            .id(key(format!(
                                "location-input-{part}-{}-{}",
                                self.column, self.item
                            )))
                            .aria_label(format!("{label} for {}", self.title))
                            .disabled(!self.editable || self.blocked)
                            .w_full()
                            .rounded(rems(0.25))
                            .focus_bordered(false)
                            .when(focused, |input| input.border_color(focus_color))
                            .when(touch, |input| input.large())
                            .map(|input| Styled::h(input, rems(if touch { 2.75 } else { 1.375 }))),
                    ),
            );
        }
        if self.accepted_revision() > self.baseline {
            let latest = self
                .accepted
                .as_ref()
                .map(|cell| match &cell.value {
                    CellValue::Location(value) => location_summary(value.as_ref()),
                    _ => String::new(),
                })
                .unwrap_or_default();
            let message = format!(
                "Changed while you were editing. Latest saved: {}. Your draft is unchanged.",
                if latest.is_empty() { "Empty" } else { &latest }
            );
            panel = panel.child(
                div()
                    .id(key(format!(
                        "location-changed-{}-{}",
                        self.column, self.item
                    )))
                    .role(Role::Status)
                    .test_support()
                    .text_sm()
                    .child(message.clone().test_text(message)),
            );
        }
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!("location-error-{}-{}", self.column, self.item)))
                    .role(Role::Alert)
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new(key(format!("location-apply-{}-{}", self.column, self.item)))
                            .label("Apply")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(
                                cx.listener(|cell, _, w, cx| cell.apply_location(false, w, cx)),
                            ),
                    )
                    .child(
                        Button::new(key(format!("location-clear-{}-{}", self.column, self.item)))
                            .label("Clear value")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(
                                cx.listener(|cell, _, w, cx| cell.apply_location(true, w, cx)),
                            ),
                    )
                    .child(
                        Button::new(key(format!(
                            "location-cancel-{}-{}",
                            self.column, self.item
                        )))
                        .label("Cancel")
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .when(touch, |button| button.min_h(rems(2.75)))
                        .on_click(cx.listener(|cell, _, w, cx| cell.discard_scalar(w, cx))),
                    ),
            )
            .into_any_element()
    }
    fn doc_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_long_text(w, cx);
        let touch = self.presentation.is_touch();
        let focus_color = cx.theme().ring;
        let title_focused =
            self.editable && !self.blocked && self.input.read(cx).focus_handle(cx).is_focused(w);
        let mut panel = div()
            .id(key(format!("doc-editor-{}-{}", self.column, self.item)))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .when(touch, |panel| panel.track_focus(&self.focus))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w((w.viewport_size().width - gpui_kit::px(16.)).min(gpui_kit::px(360.)))
            .max_h(gpui_kit::px(380.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.close_scalar(true, w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Enter, w, cx| {
                    cell.apply_doc(false, w, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(rems(0.375))
                    .min_w_0()
                    .child(div().text_sm().line_height(rems(1.)).child("Title"))
                    .child(
                        Input::new(&self.input)
                            .small()
                            .id(key(format!("doc-title-{}-{}", self.column, self.item)))
                            .aria_label(format!("Title for {}", self.title))
                            .disabled(!self.editable || self.blocked)
                            .w_full()
                            .rounded(rems(0.25))
                            .focus_bordered(false)
                            .when(title_focused, |input| input.border_color(focus_color))
                            .when(touch, |input| input.large())
                            .map(|input| Styled::h(input, rems(if touch { 2.75 } else { 1.375 }))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(rems(0.375))
                    .min_w_0()
                    .child(div().text_sm().line_height(rems(1.)).child("Content"))
                    .child(
                        div()
                            .id(key(format!("doc-content-{}-{}", self.column, self.item)))
                            .test_support()
                            .relative()
                            .w_full()
                            .min_w_0()
                            .h(rems(self.long_text_height))
                            .child(
                                Textarea::new(self.long_text.as_ref().unwrap())
                                    .small()
                                    .aria_label(format!("Content for {}", self.title))
                                    .disabled(!self.editable || self.blocked)
                                    .w_full()
                                    .min_w_0()
                                    .h(rems(self.long_text_height))
                                    .min_h_0()
                                    .text_sm()
                                    .line_height(rems(1.)),
                            ),
                    ),
            );
        if self.accepted_revision() > self.baseline {
            let latest = self
                .accepted
                .as_ref()
                .map(|cell| match &cell.value {
                    CellValue::Doc(value) => doc_summary(value.as_ref()),
                    _ => String::new(),
                })
                .unwrap_or_default();
            let message = format!(
                "Changed while you were editing. Latest saved: {}. Your draft is unchanged.",
                if latest.is_empty() { "Empty" } else { &latest }
            );
            panel = panel.child(
                div()
                    .id(key(format!("doc-changed-{}-{}", self.column, self.item)))
                    .role(Role::Status)
                    .test_support()
                    .text_sm()
                    .child(message.clone().test_text(message)),
            );
        }
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!("doc-error-{}-{}", self.column, self.item)))
                    .role(Role::Alert)
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new(key(format!("doc-apply-{}-{}", self.column, self.item)))
                            .label("Apply")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(cx.listener(|cell, _, w, cx| cell.apply_doc(false, w, cx))),
                    )
                    .child(
                        Button::new(key(format!("doc-clear-{}-{}", self.column, self.item)))
                            .label("Clear value")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(cx.listener(|cell, _, w, cx| cell.apply_doc(true, w, cx))),
                    )
                    .child(
                        Button::new(key(format!("doc-cancel-{}-{}", self.column, self.item)))
                            .label("Cancel")
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(cx.listener(|cell, _, w, cx| cell.discard_scalar(w, cx))),
                    ),
            )
            .into_any_element()
    }
    fn world_clock_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let touch = self.presentation.is_touch();
        let focused =
            self.editable && !self.blocked && self.input.read(cx).focus_handle(cx).is_focused(w);
        let focus_color = cx.theme().ring;
        let mut panel = div()
            .id(key(format!(
                "world-clock-editor-{}-{}",
                self.column, self.item
            )))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .when(touch, |panel| panel.track_focus(&self.focus))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w((w.viewport_size().width - gpui_kit::px(16.)).min(gpui_kit::px(360.)))
            .max_h(gpui_kit::px(380.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.close_scalar(true, w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Enter, w, cx| {
                    cell.apply_world_clock(false, w, cx);
                    cx.stop_propagation();
                }),
            );
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .py(rems(0.375))
                .min_w_0()
                .child(div().text_sm().line_height(rems(1.)).child("Time zone"))
                .child(
                    Input::new(&self.input)
                        .small()
                        .id(key(format!(
                            "world-clock-input-{}-{}",
                            self.column, self.item
                        )))
                        .aria_label(format!("Time zone for {}", self.title))
                        .disabled(!self.editable || self.blocked)
                        .w_full()
                        .rounded(rems(0.25))
                        .focus_bordered(false)
                        .when(focused, |input| input.border_color(focus_color))
                        .when(touch, |input| input.large())
                        .map(|input| Styled::h(input, rems(if touch { 2.75 } else { 1.375 }))),
                ),
        );
        if self.accepted_revision() > self.baseline {
            let latest = self
                .accepted
                .as_ref()
                .map(|cell| match &cell.value {
                    CellValue::WorldClock(value) => value.clone().unwrap_or_default(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            let message = format!(
                "Changed while you were editing. Latest saved: {}. Your draft is unchanged.",
                if latest.is_empty() { "Empty" } else { &latest }
            );
            panel = panel.child(
                div()
                    .id(key(format!(
                        "world-clock-changed-{}-{}",
                        self.column, self.item
                    )))
                    .role(Role::Status)
                    .test_support()
                    .text_sm()
                    .child(message.clone().test_text(message)),
            );
        }
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!(
                        "world-clock-error-{}-{}",
                        self.column, self.item
                    )))
                    .role(Role::Alert)
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new(key(format!(
                            "world-clock-apply-{}-{}",
                            self.column, self.item
                        )))
                        .label("Apply")
                        .disabled(!self.editable || self.blocked)
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .when(touch, |button| button.min_h(rems(2.75)))
                        .on_click(
                            cx.listener(|cell, _, w, cx| cell.apply_world_clock(false, w, cx)),
                        ),
                    )
                    .child(
                        Button::new(key(format!(
                            "world-clock-clear-{}-{}",
                            self.column, self.item
                        )))
                        .label("Clear value")
                        .disabled(!self.editable || self.blocked)
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .when(touch, |button| button.min_h(rems(2.75)))
                        .on_click(
                            cx.listener(|cell, _, w, cx| cell.apply_world_clock(true, w, cx)),
                        ),
                    )
                    .child(
                        Button::new(key(format!(
                            "world-clock-cancel-{}-{}",
                            self.column, self.item
                        )))
                        .label("Cancel")
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .when(touch, |button| button.min_h(rems(2.75)))
                        .on_click(cx.listener(|cell, _, w, cx| cell.discard_scalar(w, cx))),
                    ),
            )
            .into_any_element()
    }
    fn timeline_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_timeline_inputs(w, cx);
        let fields = [
            (0, self.input.clone(), "Start date"),
            (1, self.timeline_end.as_ref().unwrap().clone(), "End date"),
        ];
        let touch = self.presentation.is_touch();
        let mut panel = div()
            .id(key(format!(
                "timeline-editor-{}-{}",
                self.column, self.item
            )))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .when(touch, |panel| panel.track_focus(&self.focus))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w((w.viewport_size().width - gpui_kit::px(16.)).min(gpui_kit::px(360.)))
            .max_h(gpui_kit::px(380.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.close_scalar(true, w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Enter, w, cx| {
                    cell.apply_timeline(false, w, cx);
                    cx.stop_propagation();
                }),
            );
        for (part, input, label) in fields {
            let focused =
                self.editable && !self.blocked && input.read(cx).focus_handle(cx).is_focused(w);
            let focus_color = cx.theme().ring;
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(rems(0.375))
                    .min_w_0()
                    .child(div().text_sm().line_height(rems(1.)).child(label))
                    .child(
                        Input::new(&input)
                            .small()
                            .id(key(format!(
                                "timeline-input-{part}-{}-{}",
                                self.column, self.item
                            )))
                            .aria_label(format!("{label} for {}", self.title))
                            .disabled(!self.editable || self.blocked)
                            .w_full()
                            .rounded(rems(0.25))
                            .focus_bordered(false)
                            .when(focused, |input| input.border_color(focus_color))
                            .when(touch, |input| input.large())
                            .map(|input| Styled::h(input, rems(if touch { 2.75 } else { 1.375 }))),
                    ),
            );
        }
        if self.accepted_revision() > self.baseline {
            let latest = self
                .accepted
                .as_ref()
                .map(|cell| match &cell.value {
                    CellValue::Timeline(value) => {
                        timeline_summary(value.as_ref(), &self.binding.user_presentation())
                    }
                    _ => String::new(),
                })
                .unwrap_or_default();
            let message = format!(
                "Changed while you were editing. Latest saved: {}. Your draft is unchanged.",
                if latest.is_empty() { "Empty" } else { &latest }
            );
            panel = panel.child(
                div()
                    .id(key(format!(
                        "timeline-changed-{}-{}",
                        self.column, self.item
                    )))
                    .role(Role::Status)
                    .test_support()
                    .text_sm()
                    .child(message.clone().test_text(message)),
            );
        }
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!("timeline-error-{}-{}", self.column, self.item)))
                    .role(Role::Alert)
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new(key(format!("timeline-apply-{}-{}", self.column, self.item)))
                            .label("Apply timeline")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(
                                cx.listener(|cell, _, w, cx| cell.apply_timeline(false, w, cx)),
                            ),
                    )
                    .child(
                        Button::new(key(format!("timeline-clear-{}-{}", self.column, self.item)))
                            .label("Clear timeline")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(
                                cx.listener(|cell, _, w, cx| cell.apply_timeline(true, w, cx)),
                            ),
                    )
                    .child(
                        Button::new(key(format!(
                            "timeline-cancel-{}-{}",
                            self.column, self.item
                        )))
                        .label("Cancel")
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .when(touch, |button| button.min_h(rems(2.75)))
                        .on_click(cx.listener(|cell, _, w, cx| cell.discard_scalar(w, cx))),
                    ),
            )
            .into_any_element()
    }
    fn people_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_people(w, cx);
        let query = self
            .people_search
            .as_ref()
            .map_or_else(String::new, |search| {
                search.read(cx).value().trim().to_lowercase()
            });
        let users: Vec<DirectoryUser> = self
            .people_users
            .iter()
            .filter(|user| user.username.to_lowercase().contains(&query))
            .cloned()
            .collect();
        let mut panel = div()
            .id(key(format!("people-editor-{}-{}", self.column, self.item)))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w((w.viewport_size().width - gpui_kit::px(16.)).min(gpui_kit::px(360.)))
            .max_h(gpui_kit::px(380.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.close_scalar(true, w, cx);
                    cx.stop_propagation();
                }),
            );
        if let Some(search) = &self.people_search {
            panel = panel.child(
                Input::new(search)
                    .small()
                    .id(key(format!("people-search-{}-{}", self.column, self.item)))
                    .aria_label("Search people"),
            );
        }
        if self.people_loading {
            panel = panel.child(div().text_sm().child("Loading people…"));
        } else if users.is_empty() {
            panel = panel.child(div().text_sm().child("No people found."));
        } else {
            for user in users {
                let selected = self.people_selected.contains(&user.id);
                let id = user.id;
                let username = user.username.clone();
                panel = panel.child(
                    div()
                        .id(key(format!(
                            "people-row-{}-{}-{}",
                            self.column, self.item, id
                        )))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Checkbox::new(key(format!(
                                "people-check-{}-{}-{}",
                                self.column, self.item, id
                            )))
                            .checked(selected)
                            .on_change(cx.listener(
                                move |cell, checked, _, cx| {
                                    if *checked {
                                        if !cell.people_selected.contains(&id) {
                                            cell.people_selected.push(id);
                                        }
                                    } else {
                                        cell.people_selected.retain(|selected| *selected != id);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .child(div().text_sm().child(username)),
                );
            }
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new(key(format!("people-apply-{}-{}", self.column, self.item)))
                            .label("Apply")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .on_click(
                                cx.listener(|cell, _, w, cx| cell.apply_people(false, w, cx)),
                            ),
                    )
                    .child(
                        Button::new(key(format!("people-clear-{}-{}", self.column, self.item)))
                            .label("Clear value")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .on_click(cx.listener(|cell, _, w, cx| cell.apply_people(true, w, cx))),
                    )
                    .child(
                        Button::new(key(format!("people-cancel-{}-{}", self.column, self.item)))
                            .label("Cancel")
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .on_click(cx.listener(|cell, _, w, cx| cell.discard_scalar(w, cx))),
                    ),
            )
            .into_any_element()
    }
    fn tags_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(tags) = &self.tags else {
            return div().into_any_element();
        };
        let touch = self.presentation.is_touch();
        let disabled = !self.editable || self.blocked;
        let term = tag_term(&tags.search.read(cx).value()).to_owned();
        let create = !term.is_empty() && tags.matching(&term).is_none();
        let mut panel = div()
            .id(key(format!("tags-editor-{}-{}", self.column, self.item)))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .popover_style(cx)
            .border_1()
            .border_color(cx.theme().border)
            .flex()
            .flex_col()
            .gap(rems(0.375))
            .p(if touch { rems(0.75) } else { rems(0.875) })
            .min_w_0()
            .w(rems(if touch { 22.5 } else { 16.25 })
                .to_pixels(w.rem_size())
                .min(w.viewport_size().width - rems(1.).to_pixels(w.rem_size())))
            .max_h(
                rems(23.75)
                    .to_pixels(w.rem_size())
                    .min(w.viewport_size().height - rems(1.).to_pixels(w.rem_size())),
            )
            .overflow_y_scroll()
            .occlude()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.close_scalar(true, w, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                Input::new(&tags.search)
                    .id(key(format!("tags-search-{}-{}", self.column, self.item)))
                    .aria_label("Find or create a tag")
                    .xsmall()
                    .disabled(disabled)
                    .when(!touch, |input| {
                        input
                            .text_sm()
                            .min_h(rems(1.3125))
                            .max_h(rems(1.3125))
                            .py_0()
                    })
                    .when(touch, |input| input.large()),
            );
        if !tags.selected.is_empty() {
            panel = panel.child(div().flex().flex_wrap().gap_1().children(
                tags.selected.iter().map(|tag| {
                    let tag = tag.clone();
                    Button::new(key(format!(
                        "tags-remove-{}-{}-{tag}",
                        self.column, self.item
                    )))
                    .accessibility_label(format!("Remove #{tag}"))
                    .child(
                        div()
                            .text_sm()
                            .line_height(rems(1.0625))
                            .child(format!("#{tag} ×")),
                    )
                    .xsmall()
                    .ghost()
                    .border_0()
                    .px(rems(0.375))
                    .py(rems(0.125))
                    .bg(cx.theme().selection)
                    .text_color(cx.theme().foreground)
                    .rounded(rems(0.25).to_pixels(w.rem_size()))
                    .disabled(disabled)
                    .when(!touch, |button| button.h(rems(1.3125)).min_h(rems(1.3125)))
                    .when(touch, |button| button.min_h(rems(2.75)).min_w(rems(2.75)))
                    .on_click(cx.listener(move |cell, _, w, cx| cell.remove_tag(&tag, w, cx)))
                }),
            ));
        }
        if let Some(error) = tags.error.as_ref().or(self.error.as_ref()) {
            panel = panel.child(
                div()
                    .id(key(format!("tags-error-{}-{}", self.column, self.item)))
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        for tag in tags.available() {
            panel = panel.child(
                Button::new(key(format!(
                    "tags-suggestion-{}-{}-{tag}",
                    self.column, self.item
                )))
                .accessibility_label(format!("#{tag}"))
                .child(
                    div()
                        .w_full()
                        .text_left()
                        .text_sm()
                        .line_height(rems(1.0625))
                        .child(format!("#{tag}")),
                )
                .xsmall()
                .ghost()
                .border_0()
                .px(rems(0.375))
                .py_0()
                .w_full()
                .disabled(disabled)
                .when(!touch, |button| button.h(rems(1.1875)).min_h(rems(1.1875)))
                .when(touch, |button| button.min_h(rems(2.75)))
                .on_click(cx.listener(move |cell, _, w, cx| cell.add_tag(tag.clone(), w, cx))),
            );
        }
        if create {
            panel = panel.child(
                Button::new(key(format!("tags-create-{}-{}", self.column, self.item)))
                    .accessibility_label(format!("Create #{term}"))
                    .child(
                        div()
                            .w_full()
                            .text_left()
                            .text_sm()
                            .line_height(rems(1.0625))
                            .child(format!("Create #{term}")),
                    )
                    .xsmall()
                    .ghost()
                    .border_0()
                    .px(rems(0.375))
                    .py_0()
                    .w_full()
                    .disabled(disabled)
                    .when(!touch, |button| button.h(rems(1.1875)).min_h(rems(1.1875)))
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_click(cx.listener(move |cell, _, w, cx| cell.add_tag(term.clone(), w, cx))),
            );
        }
        panel
            .child(
                Button::new(key(format!("tags-apply-{}-{}", self.column, self.item)))
                    .accessibility_label("Apply")
                    .child(
                        div()
                            .w_full()
                            .text_left()
                            .text_sm()
                            .line_height(rems(1.0625))
                            .child("Apply"),
                    )
                    .xsmall()
                    .ghost()
                    .border_0()
                    .px(rems(0.375))
                    .py_0()
                    .w_full()
                    .disabled(disabled)
                    .when(!touch, |button| button.h(rems(1.1875)).min_h(rems(1.1875)))
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_click(cx.listener(|cell, _, w, cx| cell.apply_tags(w, cx))),
            )
            .into_any_element()
    }
    fn dropdown_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let query = self
            .dropdown_search
            .as_ref()
            .map_or_else(String::new, |search| {
                search.read(cx).value().trim().to_lowercase()
            });
        let labels = self
            .dropdown_labels
            .iter()
            .filter(|label| !label.archived || self.dropdown_selected.contains(&label.id))
            .filter(|label| label.name.to_lowercase().contains(&query))
            .cloned()
            .collect::<Vec<_>>();
        let mut panel = div()
            .id(key(format!(
                "dropdown-editor-{}-{}",
                self.column, self.item
            )))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w((w.viewport_size().width - gpui_kit::px(16.)).min(gpui_kit::px(360.)))
            .max_h(gpui_kit::px(380.))
            .overflow_y_scroll()
            .track_focus(&self.dropdown_focus)
            .occlude()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.close_scalar(true, w, cx);
                    cx.stop_propagation();
                }),
            );
        if let Some(search) = &self.dropdown_search {
            panel = panel.child(
                Input::new(search)
                    .small()
                    .id(key(format!(
                        "dropdown-search-{}-{}",
                        self.column, self.item
                    )))
                    .aria_label("Search options"),
            );
        }
        if labels.is_empty() {
            panel = panel.child(div().text_sm().child(if self.dropdown_labels.is_empty() {
                "An Owner can add options in Column settings."
            } else {
                "No matching options."
            }));
        } else {
            for label in labels {
                let selected = self.dropdown_selected.contains(&label.id);
                let id = label.id.clone();
                let archived = label.archived;
                let name = if label.name.is_empty() {
                    "Empty".to_owned()
                } else {
                    label.name.clone()
                };
                let color = gpui_kit::Hsla::parse_hex(&label.color).ok();
                panel = panel.child(
                    div()
                        .id(key(format!(
                            "dropdown-row-{}-{}-{}",
                            self.column, self.item, id
                        )))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Checkbox::new(key(format!(
                                "dropdown-check-{}-{}-{}",
                                self.column, self.item, id
                            )))
                            .checked(selected)
                            .on_change(cx.listener(
                                move |cell, checked, _, cx| {
                                    if *checked {
                                        if !cell.dropdown_selected.contains(&id) {
                                            cell.dropdown_selected.push(id.clone());
                                        }
                                    } else {
                                        cell.dropdown_selected.retain(|selected| *selected != id);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .child(div().w(gpui_kit::px(4.)).h_full().bg(color.unwrap_or(
                            gpui_kit::Hsla {
                                h: 0.,
                                s: 0.,
                                l: 0.6,
                                a: 1.,
                            },
                        )))
                        .child(div().text_sm().child(format!(
                            "{name}{}",
                            if archived { " (archived)" } else { "" }
                        ))),
                );
            }
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new(key(format!("dropdown-apply-{}-{}", self.column, self.item)))
                            .label("Apply")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .on_click(
                                cx.listener(|cell, _, w, cx| cell.apply_dropdown(false, w, cx)),
                            ),
                    )
                    .child(
                        Button::new(key(format!("dropdown-clear-{}-{}", self.column, self.item)))
                            .label("Clear selection")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .on_click(
                                cx.listener(|cell, _, w, cx| cell.apply_dropdown(true, w, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }
    fn week_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let touch = self.presentation.is_touch();
        let focused =
            self.editable && !self.blocked && self.input.read(cx).focus_handle(cx).is_focused(w);
        let focus_color = cx.theme().ring;
        let mut panel = div()
            .id(key(format!("week-editor-{}-{}", self.column, self.item)))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .when(touch, |panel| panel.track_focus(&self.focus))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w((w.viewport_size().width - gpui_kit::px(16.)).min(gpui_kit::px(360.)))
            .max_h(gpui_kit::px(380.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.close_scalar(true, w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Enter, w, cx| {
                    cell.apply_week(false, w, cx);
                    cx.stop_propagation();
                }),
            );
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .py(rems(0.375))
                .min_w_0()
                .child(div().text_sm().line_height(rems(1.)).child("Week"))
                .child(
                    Input::new(&self.input)
                        .small()
                        .id(key(format!("week-input-{}-{}", self.column, self.item)))
                        .aria_label(format!("Week for {}", self.title))
                        .disabled(!self.editable || self.blocked)
                        .w_full()
                        .rounded(rems(0.25))
                        .focus_bordered(false)
                        .when(focused, |input| input.border_color(focus_color))
                        .when(touch, |input| input.large())
                        .map(|input| Styled::h(input, rems(if touch { 2.75 } else { 1.375 }))),
                ),
        );
        if self.accepted_revision() > self.baseline {
            let latest = self
                .accepted_week()
                .map(|monday| week_summary(monday, self.binding.user_presentation().date_format))
                .unwrap_or_default();
            let message = format!(
                "Changed while you were editing. Latest saved: {}. Your draft is unchanged.",
                if latest.is_empty() { "Empty" } else { &latest }
            );
            panel = panel.child(
                div()
                    .id(key(format!("week-changed-{}-{}", self.column, self.item)))
                    .role(Role::Status)
                    .test_support()
                    .text_sm()
                    .child(message.clone().test_text(message)),
            );
        }
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!("week-error-{}-{}", self.column, self.item)))
                    .role(Role::Alert)
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new(key(format!("week-apply-{}-{}", self.column, self.item)))
                            .label("Apply")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(cx.listener(|cell, _, w, cx| cell.apply_week(false, w, cx))),
                    )
                    .child(
                        Button::new(key(format!("week-clear-{}-{}", self.column, self.item)))
                            .label("Clear value")
                            .disabled(!self.editable || self.blocked)
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(cx.listener(|cell, _, w, cx| cell.apply_week(true, w, cx))),
                    )
                    .child(
                        Button::new(key(format!("week-cancel-{}-{}", self.column, self.item)))
                            .label("Cancel")
                            .ghost()
                            .w_full()
                            .h(rems(1.125))
                            .py_0()
                            .text_sm()
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(cx.listener(|cell, _, w, cx| cell.discard_scalar(w, cx))),
                    ),
            )
            .into_any_element()
    }
    fn week_step(
        &self,
        forward: bool,
        touch: bool,
        group: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let days = if forward { 7 } else { -7 };
        let reachable = self
            .accepted_week()
            .is_some_and(|monday| week_shift(monday, days).is_some());
        let mut button = Button::new(key(format!(
            "week-{}-{}-{}",
            if forward { "next" } else { "prev" },
            self.column,
            self.item
        )))
        .label(if forward { "›" } else { "‹" })
        .accessibility_label(format!(
            "{} week for {}",
            if forward { "Next" } else { "Previous" },
            self.name
        ))
        .ghost()
        .h_full()
        .px(rems(0.1875))
        .text_size(rems(1.))
        .when(touch, |button| button.min_w(rems(1.5)))
        .disabled(!self.editable || self.blocked || self.pending() || !self.loaded || !reachable)
        .on_click(cx.listener(move |cell, _, w, cx| cell.shift_week(days, w, cx)));
        if !touch {
            button = button
                .opacity(0.)
                .group_hover(group, |style| style.opacity(1.));
        }
        button.into_any_element()
    }
    fn long_text_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_long_text(w, cx);
        let mut panel = div()
            .id(key(format!(
                "long-text-editor-{}-{}",
                self.column, self.item
            )))
            .role(Role::Dialog)
            .aria_label(format!("Edit {} for {}", self.title, self.name))
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .w(rems(22.5)
                .to_pixels(w.rem_size())
                .min(w.viewport_size().width - gpui_kit::px(16.)))
            .max_h(w.viewport_size().height - gpui_kit::px(16.))
            .overflow_y_scroll()
            .capture_action(
                cx.listener(|cell, _: &gpui_kit::component::input::Escape, w, cx| {
                    cell.close_scalar(true, w, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(rems(0.375))
                    .child(div().text_sm().line_height(rems(1.)).child("Long text"))
                    .child(
                        div()
                            .id(key(format!(
                                "long-text-input-{}-{}",
                                self.column, self.item
                            )))
                            .test_support()
                            .relative()
                            .w_full()
                            .min_w_0()
                            .min_h_0()
                            .h(rems(self.long_text_height))
                            .flex_none()
                            .on_drag_move(cx.listener(
                                |cell, event: &gpui_kit::DragMoveEvent<LongTextResize>, w, cx| {
                                    let drag = event.drag(cx).clone();
                                    cell.resize_long_text(&drag, event.event.position.y, w, cx);
                                },
                            ))
                            .child(
                                Textarea::new(self.long_text.as_ref().unwrap())
                                    .small()
                                    .aria_label(format!("Long text for {}", self.title))
                                    .disabled(!self.editable || self.blocked)
                                    .w_full()
                                    .min_w_0()
                                    .h(rems(self.long_text_height))
                                    .min_h_0()
                                    .text_sm()
                                    .line_height(rems(1.)),
                            )
                            .when(self.editable && !self.blocked, |area| {
                                area.child(self.long_text_grip(cx))
                            }),
                    ),
            );
        if self.accepted_revision() > self.baseline {
            let accepted = self.accepted_text();
            let message = format!(
                "Changed while you were editing. Latest saved: {}. Your draft is unchanged.",
                if accepted.is_empty() {
                    "Empty"
                } else {
                    accepted
                }
            );
            panel = panel.child(
                div()
                    .id(key(format!(
                        "long-text-changed-{}-{}",
                        self.column, self.item
                    )))
                    .role(Role::Status)
                    .test_support()
                    .text_sm()
                    .child(message.clone().test_text(message)),
            );
        }
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(key(format!(
                        "long-text-error-{}-{}",
                        self.column, self.item
                    )))
                    .role(Role::Alert)
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new(key(format!(
                            "long-text-apply-{}-{}",
                            self.column, self.item
                        )))
                        .label("Apply")
                        .track_focus(&self.scalar_apply)
                        .disabled(!self.editable || self.blocked)
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .on_click(cx.listener(|cell, _, w, cx| cell.apply_long_text(false, w, cx))),
                    )
                    .child(
                        Button::new(key(format!(
                            "long-text-clear-{}-{}",
                            self.column, self.item
                        )))
                        .label("Clear value")
                        .disabled(!self.editable || self.blocked)
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .on_click(cx.listener(|cell, _, w, cx| cell.apply_long_text(true, w, cx))),
                    )
                    .child(
                        Button::new(key(format!(
                            "long-text-cancel-{}-{}",
                            self.column, self.item
                        )))
                        .label("Cancel")
                        .ghost()
                        .w_full()
                        .h(rems(1.125))
                        .py_0()
                        .text_sm()
                        .on_click(cx.listener(|cell, _, w, cx| cell.discard_scalar(w, cx))),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn notice(
        &self,
        entity: &Entity<Self>,
        width: gpui_kit::Pixels,
        horizontal_offset: gpui_kit::Pixels,
        cx: &App,
    ) -> Option<AnyElement> {
        if !self.failed && !self.storage_failed && !self.unreadable {
            return None;
        }
        let dismiss = entity.downgrade();
        let storage_notice = if matches!(self.kind, ColumnKind::Checkbox | ColumnKind::Rating) {
            "A failed change could not be retained. Retry it before leaving this board."
        } else {
            "This cell draft could not be retained. Keep the editor open until it is saved."
        };
        let message = if self.failed {
            self.failed_value
                .as_ref()
                .and_then(|failure| failure.reason.as_deref())
                .unwrap_or(RETAINED_FAILURE)
        } else if self.unreadable {
            "A saved cell draft could not be read. Its saved contents have been kept."
        } else if self.storage_failed {
            storage_notice
        } else {
            self.error
                .as_deref()
                .unwrap_or("This change could not be saved. Your draft is retained.")
        };
        let name = if self.name.is_empty() {
            "Unavailable item"
        } else {
            &self.name
        };
        let context = if self.accepted.is_none() {
            format!(
                "{name} · {}",
                if self.title.is_empty() {
                    "Unavailable column"
                } else {
                    &self.title
                }
            )
        } else {
            name.to_owned()
        };
        let message = if self.failed {
            format!("{context}: this change could not be saved. {message}")
        } else {
            format!("{context}: {message}")
        };
        Some(
            div()
                .id(key(format!("text-failure-{}-{}", self.column, self.item)))
                .role(Role::Alert)
                .aria_label(message.clone())
                .test_support()
                .flex()
                .flex_wrap()
                .items_center()
                .relative()
                .left(horizontal_offset)
                .w_full()
                .min_w_0()
                .max_w(width)
                .p_3()
                .mb_3()
                .border_1()
                .border_color(cx.theme().danger)
                .bg(cx.theme().danger.opacity(0.08))
                .text_size(rems(0.8125))
                .child(div().min_w_0().child(message))
                .when(self.failed && self.storage_failed, |notice| {
                    notice.child(storage_notice)
                })
                .when(self.failed, |notice| {
                    let retry = entity.downgrade();
                    notice
                        .child(
                            Button::new(key(format!("text-retry-{}-{}", self.column, self.item)))
                                .label("Retry change")
                                .link()
                                .h(rems(1.75))
                                .px_2()
                                .py_1()
                                .text_size(rems(0.8125))
                                .text_color(cx.theme().foreground)
                                .when(self.presentation.is_touch(), |button| {
                                    button.min_h(rems(2.75))
                                })
                                .disabled(self.pending() || !self.editable || self.blocked)
                                .on_click(move |_, w, cx| {
                                    let _ = retry.update(cx, |cell, cx| cell.retry(w, cx));
                                }),
                        )
                        .child(
                            Button::new(key(format!("text-dismiss-{}-{}", self.column, self.item)))
                                .label("Dismiss")
                                .link()
                                .h(rems(1.75))
                                .px_2()
                                .py_1()
                                .text_size(rems(0.8125))
                                .text_color(cx.theme().foreground)
                                .when(self.presentation.is_touch(), |button| {
                                    button.min_h(rems(2.75))
                                })
                                .disabled(self.pending())
                                .on_click(move |_, w, cx| {
                                    let _ = dismiss.update(cx, |cell, cx| {
                                        if cell.pending() {
                                            return;
                                        }
                                        cell.failed = false;
                                        cell.failed_value = None;
                                        cell.error = None;
                                        cell.retain(w, cx);
                                        cx.notify();
                                    });
                                }),
                        )
                })
                .into_any_element(),
        )
    }
}

impl Render for TextCell {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = !self.editable || self.blocked || self.pending() || !self.loaded;
        let mut lane = div()
            .w_full()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .relative();
        if self.accepted.is_none() {
            return lane.child("Unavailable");
        }
        if destination_kind(self.kind) {
            return lane.child(self.destination_cell(w, cx));
        }
        if self.kind == ColumnKind::Rating {
            let selected = self
                .intent_preview
                .as_ref()
                .or_else(|| self.accepted.as_ref().map(|cell| &cell.value))
                .and_then(CellValue::rating_stars);
            let disabled = !self.editable || self.blocked || !self.loaded;
            return lane.justify_center().child(
                div()
                    .id(key(format!("cell-rating-{}-{}", self.item, self.column)))
                    .role(Role::Group)
                    .aria_label(format!("{} for {}", self.title, self.name))
                    .test_support()
                    .flex()
                    .justify_center()
                    .children((1..=5_u8).map(|stars| {
                        let pressed = selected == Some(stars);
                        gpui_kit::base::Button::new(key(format!(
                            "cell-rating-{}-{}-{stars}",
                            self.item, self.column
                        )))
                        .accessibility_label(if pressed {
                            "Clear rating".into()
                        } else {
                            format!("{stars} {}", if stars == 1 { "star" } else { "stars" })
                        })
                        .aria_toggled(if pressed {
                            gpui_kit::accesskit::Toggled::True
                        } else {
                            gpui_kit::accesskit::Toggled::False
                        })
                        .disabled(disabled)
                        .px(rems(0.0625))
                        .py_0()
                        .h(rems(1.1875))
                        .rounded(rems(0.25))
                        .text_size(rems(1.1875))
                        .text_color(
                            if selected.is_some_and(|value| value >= stars)
                                || self.rating_hover >= stars
                            {
                                gpui_kit::rgb(0xe5a000).into()
                            } else {
                                cx.theme().border
                            },
                        )
                        .when(disabled, |button| button.opacity(0.45))
                        .focus_visible(|style| {
                            style.shadow(vec![
                                gpui_kit::BoxShadow::new(
                                    gpui_kit::px(0.),
                                    gpui_kit::px(0.),
                                    cx.theme().ring,
                                )
                                .spread_radius(rems(0.125).to_pixels(w.rem_size())),
                            ])
                        })
                        .on_hover(cx.listener(move |cell, hovered, _, cx| {
                            let next = if *hovered {
                                stars
                            } else if cell.rating_hover == stars {
                                0
                            } else {
                                cell.rating_hover
                            };
                            if cell.rating_hover != next {
                                cell.rating_hover = next;
                                cx.notify();
                            }
                        }))
                        .child(
                            // Source's 19px font star advances 15.5px, plus 1px
                            // on each side. The SVG box uses that advance while
                            // the Button keeps its 19px focus/hit frame.
                            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::StarFill)
                                .size(rems(0.96875)),
                        )
                        .on_click(cx.listener(move |cell, _, w, cx| {
                            cell.choose_rating((!pressed).then_some(stars), w, cx)
                        }))
                    })),
            );
        }
        if self.kind == ColumnKind::Checkbox {
            let checked = self.intent_preview.as_ref().map_or_else(
                || {
                    matches!(
                        self.accepted.as_ref().map(|cell| &cell.value),
                        Some(CellValue::Checkbox(Some(true)))
                    )
                },
                |value| matches!(value, CellValue::Checkbox(Some(true))),
            );
            return lane
                .justify_center()
                .capture_key_down(|event, _, cx| {
                    if matches!(
                        event.keystroke.key.as_str(),
                        "enter" | "delete" | "backspace"
                    ) {
                        cx.stop_propagation();
                    }
                })
                .child(
                    Checkbox::new(key(format!("cell-checkbox-{}-{}", self.item, self.column)))
                        .checked(checked)
                        .accessibility_label(format!("{} for {}", self.title, self.name))
                        .disabled(!self.editable || self.blocked || !self.loaded)
                        .when(self.presentation.is_touch(), |checkbox| {
                            checkbox
                                .min_w(rems(2.75))
                                .min_h(rems(2.75))
                                .items_center()
                                .justify_center()
                        })
                        .on_mouse_down(gpui_kit::MouseButton::Left, |_, w, cx| w.blur(cx))
                        .on_change(cx.listener(|cell, checked, w, cx| {
                            cell.choose_checkbox(*checked, w, cx)
                        })),
                );
        }
        if self.kind == ColumnKind::Button {
            let text = if self.running {
                "Running…".into()
            } else {
                match self.accepted.as_ref().map(|cell| &cell.value) {
                    Some(CellValue::Button(text)) if !text.is_empty() => text.clone(),
                    _ => "Click me".into(),
                }
            };
            let bg = Hsla::parse_hex(&self.button_color).unwrap_or(cx.theme().primary);
            let tooltip = self
                .button_outcome
                .map(button_outcome_message)
                .unwrap_or(self.title.as_str());
            let button = Button::new(key(format!("cell-button-{}-{}", self.item, self.column)))
                .track_focus(&self.button_focus)
                .tab_stop(true)
                .label(text)
                .tooltip(tooltip)
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(bg)
                        .foreground(gpui_kit::white())
                        .hover(bg.darken(0.08))
                        .active(bg.darken(0.15)),
                )
                .bg(bg)
                .text_color(gpui_kit::white())
                .disabled(!self.editable || self.blocked || !self.loaded || self.running)
                .when(self.presentation.is_touch(), |button| {
                    button.min_w(rems(2.75)).min_h(rems(2.75))
                })
                .on_click(cx.listener(|cell, _, w, cx| cell.run_button(w, cx)));
            let mut content = lane.justify_center().child(button);
            if let Some(outcome) = self.button_outcome {
                let message = button_outcome_message(outcome);
                content = content.child(
                    div()
                        .id(key(format!(
                            "cell-button-status-{}-{}",
                            self.item, self.column
                        )))
                        .role(Role::Status)
                        .aria_label(message)
                        .test_support()
                        .absolute()
                        .w_0()
                        .h_0()
                        .overflow_hidden()
                        .child(message),
                );
            }
            if self.button_error.is_some() {
                content = content.child(self.button_error_dialog(w, cx));
            }
            return content;
        }
        if self.kind == ColumnKind::Vote {
            let (voters, checked) = self.intent_preview.as_ref().map_or_else(
                || match self.accepted.as_ref().map(|cell| &cell.value) {
                    Some(CellValue::Vote(Some(value))) => {
                        (value.voters().to_vec(), value.checked())
                    }
                    _ => (Vec::new(), false),
                },
                |value| match value {
                    CellValue::Vote(Some(value)) => (value.voters().to_vec(), value.checked()),
                    _ => (Vec::new(), false),
                },
            );
            let count = voters.len();
            return lane.justify_center().child(
                Button::new(key(format!("cell-vote-{}-{}", self.item, self.column)))
                    .ghost()
                    .accessibility_label(format!(
                        "{} {}, {} {}",
                        if checked {
                            "Remove vote from"
                        } else {
                            "Vote for"
                        },
                        self.name,
                        count,
                        if count == 1 { "vote" } else { "votes" }
                    ))
                    .disabled(!self.editable || self.blocked || !self.loaded)
                    .when(self.presentation.is_touch(), |button| {
                        button.min_w(rems(2.75)).min_h(rems(2.75))
                    })
                    .on_click(cx.listener(|cell, _, w, cx| cell.choose_vote(w, cx)))
                    .child(format!("👍 {count}")),
            );
        }
        if matches!(
            self.kind,
            ColumnKind::Date
                | ColumnKind::LongText
                | ColumnKind::ColorPicker
                | ColumnKind::Link
                | ColumnKind::Email
                | ColumnKind::Phone
                | ColumnKind::Hour
                | ColumnKind::Country
                | ColumnKind::Location
                | ColumnKind::Timeline
                | ColumnKind::WorldClock
                | ColumnKind::Doc
                | ColumnKind::Week
                | ColumnKind::People
                | ColumnKind::Dropdown
                | ColumnKind::Tags
        ) {
            let value = if matches!(self.kind, ColumnKind::Country | ColumnKind::Week) {
                self.accepted.as_ref().map(|cell| &cell.value)
            } else {
                self.intent_preview
                    .as_ref()
                    .or(self.accepted.as_ref().map(|cell| &cell.value))
            };
            let stepping = self.kind == ColumnKind::Week && self.accepted_week().is_some();
            let summary = match value {
                Some(CellValue::Date(value)) => {
                    date_summary(value.as_ref(), &self.binding.user_presentation())
                }
                Some(CellValue::LongText(value)) => value.clone().unwrap_or_default(),
                Some(CellValue::ColorPicker(value)) => value.clone().unwrap_or_default(),
                Some(CellValue::Hour(value)) => hour_caption(
                    value.as_deref().unwrap_or_default(),
                    &self.binding.user_presentation(),
                ),
                Some(CellValue::Country(value)) => country_summary(value.as_ref()),
                Some(CellValue::Location(value)) => location_summary(value.as_ref()),
                Some(CellValue::Timeline(value)) => {
                    timeline_summary(value.as_ref(), &self.binding.user_presentation())
                }
                Some(CellValue::WorldClock(value)) => value.clone().unwrap_or_default(),
                Some(CellValue::Doc(value)) => doc_summary(value.as_ref()),
                Some(CellValue::People(value)) => {
                    people_summary(value.as_ref(), &self.people_users)
                }
                Some(CellValue::Dropdown(value)) => {
                    dropdown_summary(value.as_ref(), &self.dropdown_labels)
                }
                Some(CellValue::Tags(value)) => tags_summary(value.as_ref()),
                Some(CellValue::Week(value)) => {
                    value.as_deref().map_or_else(String::new, |monday| {
                        week_summary(monday, self.binding.user_presentation().date_format)
                    })
                }
                _ => String::new(),
            };
            let shown = if self.kind == ColumnKind::LongText {
                long_text_caption(&summary)
            } else {
                summary.clone()
            };
            let owner = cx.weak_entity();
            let content_owner = owner.clone();
            let focus = if self.kind == ColumnKind::Hour && !self.presentation.is_touch() {
                self.hour_segments
                    .as_ref()
                    .and_then(|s| s.inputs.first())
                    .map_or_else(
                        || self.input.read(cx).focus_handle(cx),
                        |input| input.read(cx).focus_handle(cx),
                    )
            } else if matches!(self.kind, ColumnKind::LongText | ColumnKind::Hour) {
                self.scalar_apply.clone()
            } else if self.kind == ColumnKind::ColorPicker {
                self.color_focus.clone()
            } else if self.kind == ColumnKind::Tags {
                self.tags.as_ref().map_or_else(
                    || self.focus.clone(),
                    |tags| tags.search.read(cx).focus_handle(cx),
                )
            } else if self.presentation.is_touch() {
                self.focus.clone()
            } else {
                self.input.read(cx).focus_handle(cx)
            };
            let popover = Popover::new(key(format!("date-popup-{}-{}", self.column, self.item)))
                .open(self.editing)
                // Tags owns its measured border and inset in its shared panel.
                .when(self.kind == ColumnKind::Tags, |popover| {
                    popover.appearance(false)
                })
                .overlay_closable(
                    self.color_picker.is_none()
                        && self.hour_picker.is_none()
                        && !(self.presentation.is_touch()
                            && (self.calendar_open || self.time_picker.is_some())),
                )
                .p_0()
                .track_focus(&focus)
                .on_open_change(move |shown, w, cx| {
                    let _ = owner.update(cx, |cell, cx| {
                        if *shown {
                            cell.open(w, cx);
                        } else {
                            cell.close_scalar(false, w, cx);
                        }
                    });
                })
                .trigger_style(if stepping {
                    gpui_kit::StyleRefinement::default().flex_1().h_full()
                } else {
                    gpui_kit::StyleRefinement::default().w_full().h_full()
                })
                .trigger(
                    Button::new(key(format!("text-cell-{}-{}", self.column, self.item)))
                        .ghost()
                        .rounded_none()
                        .w_full()
                        .h_full()
                        .when(!self.presentation.is_touch() || !self.editing, |button| {
                            button.track_focus(&self.focus)
                        })
                        .disabled(!self.editable || self.blocked || !self.loaded)
                        .accessibility_label(format!(
                            "{} for {}: {}",
                            self.title,
                            self.name,
                            if summary.is_empty() {
                                "Empty"
                            } else {
                                &summary
                            }
                        ))
                        .child(if self.kind == ColumnKind::ColorPicker {
                            div()
                                .w_full()
                                .flex()
                                .justify_center()
                                .children(
                                    CellValue::ColorPicker(Some(summary.clone()))
                                        .color_hex()
                                        .and_then(|hex| gpui_kit::Hsla::parse_hex(hex).ok())
                                        .map(|color| {
                                            div()
                                                .w(rems(2.5))
                                                .h(rems(1.125))
                                                .rounded(rems(0.1875))
                                                .bg(color)
                                        }),
                                )
                                .into_any_element()
                        } else if self.kind == ColumnKind::Tags {
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_1()
                                .overflow_hidden()
                                .children(tags_pair(value).tags.into_iter().map(|tag| {
                                    div()
                                        .flex_shrink_0()
                                        .px(rems(0.375))
                                        .py(rems(0.125))
                                        .rounded(rems(0.25))
                                        .bg(cx.theme().selection)
                                        .text_color(cx.theme().foreground)
                                        .text_sm()
                                        .line_height(rems(1.0625))
                                        .child(format!("#{tag}"))
                                }))
                                .into_any_element()
                        } else {
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .text_center()
                                .child(shown)
                                .into_any_element()
                        }),
                )
                .content(move |_, w, cx| {
                    content_owner
                        .update(cx, |cell, cx| {
                            if cell.kind == ColumnKind::LongText {
                                cell.long_text_editor(w, cx)
                            } else if cell.kind == ColumnKind::ColorPicker {
                                cell.color_editor(w, cx)
                            } else if cell.kind == ColumnKind::Hour {
                                cell.hour_editor(w, cx)
                            } else if cell.kind == ColumnKind::Country {
                                cell.country_editor(w, cx)
                            } else if cell.kind == ColumnKind::Location {
                                cell.location_editor(w, cx)
                            } else if cell.kind == ColumnKind::Timeline {
                                cell.timeline_editor(w, cx)
                            } else if cell.kind == ColumnKind::WorldClock {
                                cell.world_clock_editor(w, cx)
                            } else if cell.kind == ColumnKind::People {
                                cell.people_editor(w, cx)
                            } else if cell.kind == ColumnKind::Dropdown {
                                cell.dropdown_editor(w, cx)
                            } else if cell.kind == ColumnKind::Tags {
                                cell.tags_editor(w, cx)
                            } else if cell.kind == ColumnKind::Doc {
                                cell.doc_editor(w, cx)
                            } else if cell.kind == ColumnKind::Week {
                                cell.week_editor(w, cx)
                            } else {
                                cell.date_editor(w, cx)
                            }
                        })
                        .unwrap_or_else(|_| div().into_any_element())
                });
            if !stepping {
                return lane.child(popover);
            }
            let group = key(format!("week-group-{}-{}", self.column, self.item));
            let touch = self.presentation.is_touch();
            return lane
                .group(group.clone())
                .child(self.week_step(false, touch, group.clone(), cx))
                .child(popover)
                .child(self.week_step(true, touch, group, cx));
        }
        if self.editing {
            lane = lane
                .capture_action(cx.listener(
                    |cell, _: &gpui_kit::component::input::Escape, w, cx| {
                        cell.cancel(w, cx);
                        cx.stop_propagation();
                    },
                ))
                .capture_action(cx.listener(
                    |cell, _: &gpui_kit::component::input::Enter, w, cx| {
                        cell.submit(true, w, cx);
                        cx.stop_propagation();
                    },
                ))
                .child(
                    Input::new(&self.input)
                        .id(key(format!("text-input-{}-{}", self.column, self.item)))
                        .w_full()
                        .bordered(false)
                        .disabled(disabled)
                        .aria_label(format!("Edit {} for {}", self.title, self.name))
                        .when(self.presentation.is_touch(), |input| input.large()),
                );
            if let Some(error) = self
                .error
                .as_ref()
                .filter(|error| error.as_str() == NUMBER_ERROR)
            {
                lane = lane.child(
                    deferred(
                        div()
                            .id(key(format!("cell-error-{}-{}", self.column, self.item)))
                            .role(Role::Alert)
                            .test_support()
                            .absolute()
                            .top_full()
                            .left_0()
                            .w(rems(15.))
                            .p_2()
                            .bg(cx.theme().background)
                            .text_color(cx.theme().danger)
                            .text_sm()
                            .shadow_md()
                            .occlude()
                            .child(error.clone()),
                    )
                    .with_priority(15),
                );
            }
            if self.accepted_text() != self.input.read(cx).value().as_ref()
                && self.accepted_revision() > self.baseline
            {
                lane = lane.child(div().absolute().bottom_full().left_0().w_80().p_2().bg(cx.theme().popover).text_sm().child(format!("Changed while you were editing. Latest saved: {}. Your draft is unchanged.", if self.accepted_text().is_empty() {"Empty"} else {self.accepted_text()})));
            }
        } else {
            let value = if self.saving {
                self.input.read(cx).value().to_string()
            } else {
                self.accepted_text().to_owned()
            };
            let label = if self.saving {
                format!("{value} Saving…")
            } else if !self.loaded {
                "Loading…".into()
            } else {
                value.clone()
            };
            lane = lane.child(
                Button::new(key(format!("text-cell-{}-{}", self.column, self.item)))
                    .ghost()
                    .rounded_none()
                    .track_focus(&self.focus)
                    .w_full()
                    .h_full()
                    .min_h(rems(if self.presentation.is_touch() {
                        2.75
                    } else {
                        2.25
                    }))
                    .disabled(disabled)
                    .accessibility_label(format!(
                        "{} for {}: {}",
                        self.title,
                        self.name,
                        if value.is_empty() { "Empty" } else { &value }
                    ))
                    .child(div().w_full().min_w_0().truncate().child(label))
                    .on_click(cx.listener(|cell, _, w, cx| cell.open(w, cx))),
            );
        }
        lane
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{
        TestAppContext,
        test::{TestEventExt, TestQueryExt, TestWindowExt},
    };
    fn ids() -> (Uuid, Uuid) {
        (Uuid::from_u128(501), Uuid::from_u128(59))
    }
    fn trigger(item: Uuid) -> String {
        format!("text-cell-{}-{item}", ids().0)
    }
    fn input(item: Uuid) -> String {
        format!("text-input-{}-{item}", ids().0)
    }
    fn tags_snapshot(tags: &[&str]) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(240);
        read.columns[1].kind = ColumnKind::Tags;
        read.columns[1].title = "Tags".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Tags(None);
        }
        read.cells[0].value = CellValue::Tags(
            (!tags.is_empty())
                .then(|| TagsValue::new(tags.iter().map(|tag| (*tag).to_owned()).collect())),
        );
        read
    }
    fn tags_id(part: &str) -> String {
        format!("tags-{part}-{}-{}", ids().0, ids().1)
    }
    fn tag_id(part: &str, tag: &str) -> String {
        format!("{}-{tag}", tags_id(part))
    }
    fn button_snapshot(width: i64) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(width);
        read.columns[1].kind = ColumnKind::Button;
        read.columns[1].title = "Button".into();
        read.columns[1].button = Some(ButtonColumnSettings::new(
            "Run review".into(),
            "#00c875".into(),
        ));
        for cell in &mut read.cells {
            cell.value = CellValue::Button("Run review".into());
        }
        read
    }
    fn button_id(item: Uuid) -> String {
        format!("cell-button-{item}-{}", ids().0)
    }
    #[test]
    fn tags_term_summary_and_retained_value_preserve_source_semantics() {
        assert_eq!(tag_term(" \u{feff}### Alpha \u{feff}"), "Alpha");
        assert_eq!(tag_term(" # #Alpha "), "#Alpha");
        assert!(tag_eq("Alpha", "ALPHA"));
        let value = CellValue::Tags(Some(TagsValue::new(vec!["Alpha".into(), "Beta".into()])));
        assert_eq!(tags_raw(Some(&value)), r#"{"tags":["Alpha","Beta"]}"#);
        assert_eq!(tags_value(&tags_raw(Some(&value))), Ok(value));
        assert_eq!(tags_value(r#"{"tags":[]}"#), Ok(CellValue::Tags(None)));
        assert_eq!(
            tags_summary(Some(&TagsValue::new(vec!["Alpha".into(), "Beta".into()]))),
            "Alpha, Beta"
        );
        let journal = serde_json::to_string(&Draft {
            kind: Some(ColumnKind::Tags),
            value: r#"{"tags":["Alpha"],"search":"new"}"#.into(),
            revision: 3,
            failed: true,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(TextCell::stored_failure(&journal), Ok(true));
    }
    #[gpui_kit::test]
    fn button_press_retains_click_id_for_retry_and_reports_outcome(cx: &mut TestAppContext) {
        let calls = Rc::new(session::ButtonTestState::new([
            Err(EditError::ButtonAutomationRequired),
            Ok(ButtonOutcome::Succeeded),
            Ok(ButtonOutcome::ConditionNotMet),
        ]));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let read = button_snapshot(240);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_column_snapshot_and_buttons_for_tests(
                    table.read.clone(),
                    read.clone(),
                    calls.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let item = ids().1;
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let button = button_id(item);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(button.clone(), cx);
            w.click(button.clone(), cx);
            assert!(cell.read(cx).running);
            w.render_frame(cx);
            assert_eq!(w.find(button.clone()).label(), Some("Running…"));
            assert_eq!(w.find(button).disabled(), Some(true));
        })
        .unwrap();
        cx.run_until_parked();
        let first_click = calls.click_ids.borrow()[0];
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(!cell.read(cx).running);
            assert_eq!(
                w.find(format!("button-error-title-{}-{}", ids().0, item))
                    .label(),
                Some("Button")
            );
            assert_eq!(
                w.find(format!("button-error-message-{}-{}", ids().0, item))
                    .label(),
                Some("Set up and enable this button’s automation in Column settings.")
            );
            assert!(
                w.find(format!("button-error-close-{}-{}", ids().0, item))
                    .visible()
            );
            w.click(format!("button-error-retry-{}-{}", ids().0, item), cx);
            assert!(cell.read(cx).running);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                calls.click_ids.borrow().as_slice(),
                &[first_click, first_click]
            );
            assert_eq!(
                w.find(format!("cell-button-status-{}-{}", item, ids().0))
                    .label(),
                Some("Automation ran")
            );
            assert_eq!(cell.read(cx).button_outcome, Some(ButtonOutcome::Succeeded));
            w.click(button_id(item), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(calls.click_ids.borrow().len(), 3);
            assert_ne!(calls.click_ids.borrow()[2], first_click);
            assert_eq!(
                w.find(format!("cell-button-status-{}-{}", item, ids().0))
                    .label(),
                Some("Conditions were not met")
            );
            assert_eq!(
                cell.read(cx).button_outcome,
                Some(ButtonOutcome::ConditionNotMet)
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn button_error_close_and_escape_preserve_click_id(cx: &mut TestAppContext) {
        let calls = Rc::new(session::ButtonTestState::new([
            Err(EditError::Transport),
            Err(EditError::Transport),
            Ok(ButtonOutcome::Succeeded),
        ]));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let read = button_snapshot(240);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_column_snapshot_and_buttons_for_tests(
                    table.read.clone(),
                    read.clone(),
                    calls.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let item = ids().1;
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let button = button_id(item);
        cx.update_window(window, |_, w, cx| {
            w.click(button.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        let first_click = calls.click_ids.borrow()[0];
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).button_error.is_some());
            w.press("escape", cx);
            assert!(cell.read(cx).button_error.is_none());
            assert_eq!(cell.read(cx).button_click_id, Some(first_click));
            assert!(
                w.try_find(format!("button-error-close-{}-{}", ids().0, item))
                    .is_none()
            );
            w.click(button.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            calls.click_ids.borrow().as_slice(),
            &[first_click, first_click]
        );
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(format!("button-error-close-{}-{}", ids().0, item), cx);
            assert!(cell.read(cx).button_error.is_none());
            assert_eq!(cell.read(cx).button_click_id, Some(first_click));
            w.click(button, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            calls.click_ids.borrow().as_slice(),
            &[first_click, first_click, first_click]
        );
        assert!(cx.update(|cx| cell.read(cx).button_click_id.is_none()));
    }
    #[gpui_kit::test]
    fn button_error_dismissal_restores_kit_button_focus_for_enter(cx: &mut TestAppContext) {
        let calls = Rc::new(session::ButtonTestState::new([
            Err(EditError::ButtonAutomationRequired),
            Err(EditError::Transport),
            Ok(ButtonOutcome::Succeeded),
            Ok(ButtonOutcome::ConditionNotMet),
        ]));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let read = button_snapshot(240);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_column_snapshot_and_buttons_for_tests(
                    table.read.clone(),
                    read.clone(),
                    calls.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();

        let item = ids().1;
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let button = button_id(item);
        let close = format!("button-error-close-{}-{}", ids().0, item);
        cx.update_window(window, |_, w, cx| {
            w.click(button.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        let first_click = calls.click_ids.borrow()[0];

        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).button_error.is_some());
            w.press("escape", cx);
            assert_eq!(w.find(button.clone()).focused(), Some(true));
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            calls.click_ids.borrow().as_slice(),
            &[first_click, first_click]
        );

        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).button_error.is_some());
            w.click(close.clone(), cx);
            w.render_frame(cx);
            assert_eq!(w.find(button.clone()).focused(), Some(true));
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            calls.click_ids.borrow().as_slice(),
            &[first_click, first_click, first_click]
        );
        assert!(cx.update(|cx| cell.read(cx).button_click_id.is_none()));

        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(button).focused(), Some(true));
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let click_ids = calls.click_ids.borrow();
        assert_eq!(click_ids.len(), 4);
        assert_ne!(click_ids[3], first_click);
    }
    #[gpui_kit::test]
    fn tags_editor_enter_stages_remove_and_apply_include_pending_at_opening_revision(
        cx: &mut TestAppContext,
    ) {
        let writes = Rc::new(std::cell::Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = tags_snapshot(&["Initial"]);
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(tags_id("search")).focused(), Some(true));
            let panel = w.find(tags_id("editor")).bounds();
            let search = w.find(tags_id("search")).bounds();
            let chip = w.find(tag_id("remove", "Initial")).bounds();
            let apply = w.find(tags_id("apply")).bounds();
            assert_eq!(panel.size.width, gpui_kit::px(260.));
            assert_eq!(search.size.width, gpui_kit::px(230.));
            assert_eq!(search.size.height, gpui_kit::px(21.));
            assert_eq!(chip.size.height, gpui_kit::px(21.));
            assert_eq!(apply.size.height, gpui_kit::px(19.));
            assert_eq!(search.left() - panel.left(), gpui_kit::px(15.));
            assert_eq!(chip.top() - search.bottom(), gpui_kit::px(6.));
            assert_eq!(apply.top() - chip.bottom(), gpui_kit::px(6.));
            w.input(" ##alpha ", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            cell.update(cx, |cell, cx| {
                assert_eq!(cell.tags.as_ref().unwrap().query.as_deref(), Some("alpha"));
                let generation = cell.tags.as_ref().unwrap().generation;
                cell.finish_tags(
                    generation,
                    "alpha",
                    Ok(vec!["Alpha".into(), "alpha".into(), "Beta".into()]),
                    cx,
                );
            });
            w.render_frame(cx);
            assert!(w.try_find(tags_id("create")).is_none());
            assert!(w.find(tag_id("suggestion", "Alpha")).visible());
            assert!(w.try_find(tag_id("suggestion", "alpha")).is_none());
            // A real Change event with the same normalized term must keep
            // the loaded suggestions, including their canonical casing.
            w.input(" ", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(
                cell.read(cx).tags.as_ref().unwrap().suggestions,
                vec!["Alpha", "alpha", "Beta"]
            );
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 0);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).editing);
            assert_eq!(w.find(tags_id("search")).value(), Some(""));
            assert_eq!(
                cell.read(cx).tags.as_ref().unwrap().selected,
                vec!["Initial", "Alpha"]
            );
            w.click(tag_id("remove", "Initial"), cx);
            w.click(tags_id("search"), cx);
            w.input("alpha", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 0);
        cx.update_window(window, |_, w, cx| {
            assert_eq!(cell.read(cx).tags.as_ref().unwrap().selected, vec!["Alpha"]);
            w.click(tags_id("search"), cx);
            w.input("beta", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            cell.update(cx, |cell, cx| {
                assert_eq!(cell.tags.as_ref().unwrap().query.as_deref(), Some("beta"));
                let generation = cell.tags.as_ref().unwrap().generation;
                cell.finish_tags(generation, "beta", Ok(vec!["Beta".into()]), cx);
                let mut accepted = cell.accepted.clone().unwrap();
                accepted.revision = 9;
                cell.sync(&accepted, "Tags", "Ink", &[], cx);
            });
            w.render_frame(cx);
            w.click(tags_id("apply"), cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Tags(Some(TagsValue::new(vec![
                    "Alpha".into(),
                    "Beta".into()
                ]))))
            );
            assert_eq!(cell.read(cx).unsubmitted.as_ref().unwrap().revision, 1);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
    }
    #[gpui_kit::test]
    fn tags_editor_create_escape_reopen_and_source_failure_keep_the_journal(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.columns.text.clear();
                table.accept_columns(tags_snapshot(&["Alpha"]), w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.input("##New", cx);
            w.click(tags_id("create"), cx);
            w.click(tags_id("search"), cx);
            w.input("pending", cx);
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(
                w.find(trigger(ids().1)).label(),
                Some("Tags for Ink: Alpha")
            );
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            let retained: TagsDraft = serde_json::from_str(&journal.value).unwrap();
            assert_eq!(retained.tags, vec!["Alpha", "New"]);
            assert_eq!(retained.search, "pending");
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(tags_id("search")).value(), Some("pending"));
            w.click(tags_id("apply"), cx);
            let generation = cell.read(cx).intent_generation;
            let failure = cell.read(cx).unsubmitted.clone().unwrap();
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    failure.value,
                    failure.revision,
                    Err(EditError::TagsFormat),
                    None,
                    w,
                    cx,
                )
            });
            assert_eq!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .unwrap()
                    .reason
                    .as_deref(),
                Some(TAGS_FORMAT_ERROR)
            );
            assert_eq!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Tags(Some(TagsValue::new(vec!["Alpha".into()])))
            );
            assert!(cell.read(cx).wanted.is_some());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn tags_suggestions_ignore_stale_results_and_expose_recoverable_error(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.columns.text.clear();
                table.accept_columns(tags_snapshot(&[]), w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let mut opening_generation = 0;
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            opening_generation = cell.read(cx).tags.as_ref().unwrap().generation;
            w.input("new", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            cell.update(cx, |cell, cx| {
                assert_eq!(cell.tags.as_ref().unwrap().query.as_deref(), Some("new"));
                cell.finish_tags(opening_generation, "", Ok(vec!["Old".into()]), cx);
                assert!(cell.tags.as_ref().unwrap().suggestions.is_empty());
                let current = cell.tags.as_ref().unwrap().generation;
                cell.finish_tags(current, "new", Err(EditError::Transport), cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find(tags_id("error")).role(), Some(Role::Alert));
            assert_eq!(w.find(tags_id("create")).label(), Some("Create #new"));
            assert!(!cell.read(cx).tags.as_ref().unwrap().loading);
            w.input("er", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert!(cell.read(cx).tags.as_ref().unwrap().error.is_none());
            assert_eq!(
                cell.read(cx).tags.as_ref().unwrap().query.as_deref(),
                Some("newer")
            );
            w.render_frame(cx);
            assert!(w.try_find(tags_id("error")).is_none());
            let current = cell.read(cx).tags.as_ref().unwrap().generation;
            w.press("escape", cx);
            cell.update(cx, |cell, cx| {
                cell.finish_tags(current, "newer", Ok(vec!["Newer".into()]), cx)
            });
            assert!(cell.read(cx).tags.as_ref().unwrap().suggestions.is_empty());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn tags_mobile_uses_same_editor_touch_targets_and_remove_all_clears_value(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(640.)),
        );
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.columns.text.clear();
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(tags_snapshot(&["Alpha"]), w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(-320.),
                    gpui_kit::px(0.),
                )),
                cx,
            );
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(
                w.find(tags_id("editor")).bounds().size.width,
                gpui_kit::px(344.)
            );
            assert_eq!(w.find(tags_id("search")).focused(), Some(true));
            assert!(w.find(tags_id("apply")).bounds().size.height >= gpui_kit::px(44.));
            assert!(w.find(tag_id("remove", "Alpha")).bounds().size.height >= gpui_kit::px(44.));
            w.click(tags_id("search"), cx);
            w.input(&"x".repeat(101), cx);
            assert_eq!(
                w.find(tags_id("search"))
                    .value()
                    .unwrap()
                    .encode_utf16()
                    .count(),
                100
            );
            w.press("secondary-a", cx);
            w.press("backspace", cx);
            w.click(tag_id("remove", "Alpha"), cx);
            w.click(tags_id("apply"), cx);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Tags(None)));
        })
        .unwrap();
    }
    fn checkbox_snapshot() -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Checkbox;
        read.columns[1].title = "Checkbox".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Checkbox(None);
        }
        read
    }
    fn rating_snapshot(value: Option<&str>) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Rating;
        read.columns[1].title = "Rating".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Rating(None);
        }
        read.cells[0].value = CellValue::Rating(value.map(str::to_owned));
        read
    }
    fn rating_id(stars: u8) -> String {
        format!("cell-rating-{}-{}-{stars}", ids().1, ids().0)
    }
    fn color_snapshot(value: Option<&str>) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::ColorPicker;
        read.columns[1].title = "Color picker".into();
        for cell in &mut read.cells {
            cell.value = CellValue::ColorPicker(None);
        }
        read.cells[0].value = CellValue::ColorPicker(value.map(str::to_owned));
        read
    }
    fn email_snapshot(
        address: Option<&str>,
        label: Option<&str>,
    ) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Email;
        read.columns[1].title = "Email".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Email(None);
        }
        read.cells[0].value = CellValue::Email(
            address.map(|address| EmailValue::new(address.to_owned(), label.map(str::to_owned))),
        );
        read
    }
    fn email_id(part: &str) -> String {
        format!("email-{part}-{}-{}", ids().0, ids().1)
    }
    fn hour_snapshot(value: Option<&str>) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Hour;
        read.columns[1].title = "Hour".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Hour(None);
        }
        read.cells[0].value = CellValue::Hour(value.map(str::to_owned));
        read
    }
    fn hour_id(part: &str) -> String {
        format!("hour-{part}-{}-{}", ids().0, ids().1)
    }
    fn hour_dial_id(value: u8) -> String {
        format!("hour-dial-value-{}-{}-{value}", ids().0, ids().1)
    }
    fn country_snapshot(
        code: Option<&str>,
        name: Option<&str>,
    ) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Country;
        read.columns[1].title = "Country".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Country(None);
        }
        read.cells[0].value =
            CellValue::Country(code.map(|code| {
                CountryValue::new(code.to_owned(), name.unwrap_or_default().to_owned())
            }));
        read
    }
    fn country_id(part: &str) -> String {
        format!("country-{part}-{}-{}", ids().0, ids().1)
    }
    fn location_snapshot(
        address: Option<&str>,
        latitude: Option<&str>,
        longitude: Option<&str>,
    ) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Location;
        read.columns[1].title = "Location".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Location(None);
        }
        read.cells[0].value = CellValue::Location(address.map(|address| {
            LocationValue::new(
                address.to_owned(),
                latitude.unwrap_or_default().to_owned(),
                longitude.unwrap_or_default().to_owned(),
            )
        }));
        read
    }
    fn location_id(part: &str) -> String {
        format!("location-{part}-{}-{}", ids().0, ids().1)
    }
    fn timeline_snapshot(
        start: Option<&str>,
        end: Option<&str>,
    ) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Timeline;
        read.columns[1].title = "Timeline".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Timeline(None);
        }
        read.cells[0].value =
            CellValue::Timeline(start.map(|start| {
                TimelineValue::new(start.to_owned(), end.unwrap_or_default().to_owned())
            }));
        read
    }
    fn timeline_id(part: &str) -> String {
        format!("timeline-{part}-{}-{}", ids().0, ids().1)
    }
    fn world_clock_snapshot(zone: Option<&str>) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::WorldClock;
        read.columns[1].title = "World clock".into();
        for cell in &mut read.cells {
            cell.value = CellValue::WorldClock(None);
        }
        read.cells[0].value = CellValue::WorldClock(zone.map(str::to_owned));
        read
    }
    fn world_clock_id(part: &str) -> String {
        format!("world-clock-{part}-{}-{}", ids().0, ids().1)
    }
    fn doc_snapshot(
        title: Option<&str>,
        content: Option<&str>,
    ) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Doc;
        read.columns[1].title = "monday Doc".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Doc(None);
        }
        read.cells[0].value =
            CellValue::Doc(title.map(|title| {
                DocValue::new(title.to_owned(), content.unwrap_or_default().to_owned())
            }));
        read
    }
    fn doc_id(part: &str) -> String {
        format!("doc-{part}-{}-{}", ids().0, ids().1)
    }
    fn week_snapshot(monday: Option<&str>) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Week;
        read.columns[1].title = "Week".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Week(None);
        }
        read.cells[0].value = CellValue::Week(monday.map(str::to_owned));
        read
    }
    fn week_id(part: &str) -> String {
        format!("week-{part}-{}-{}", ids().0, ids().1)
    }
    #[test]
    fn week_iso_weeks_round_trip_and_guard_the_civil_bounds() {
        assert_eq!(week_monday("2026-W01").as_deref(), Some("2025-12-29"));
        assert_eq!(week_monday("2026-W49").as_deref(), Some("2026-11-30"));
        assert_eq!(iso_week("2026-11-30").as_deref(), Some("2026-W49"));
        assert_eq!(iso_week("2025-12-29").as_deref(), Some("2026-W01"));
        assert_eq!(iso_week("0001-01-01").as_deref(), Some("0001-W01"));
        assert_eq!(week_shift("2026-11-30", -7).as_deref(), Some("2026-11-23"));
        assert_eq!(week_shift("2026-11-30", 7).as_deref(), Some("2026-12-07"));
        assert_eq!(
            week_summary("2026-11-30", UserDateFormat::DayFirst),
            "30 Nov, 2026 - 6 Dec, 2026"
        );
        assert_eq!(
            week_summary("2026-11-30", UserDateFormat::MonthFirst),
            "Nov 30, 2026 - Dec 6, 2026"
        );
        // Only a Monday date key is a week key.
        assert_eq!(week_days("2026-12-01"), None);
        assert_eq!(iso_week("2026-12-01"), None);
        assert_eq!(week_summary("2026-12-01", UserDateFormat::DayFirst), "");
        // Partial, malformed and out-of-range weeks never become a key.
        for week in [
            "",
            "2026-W5",
            "2026-W50-",
            "2026W50",
            "2026-W54",
            "2026-W00",
            "2025-W53",
        ] {
            assert_eq!(week_monday(week), None, "{week}");
        }
        assert_eq!(week_monday("2020-W53").as_deref(), Some("2020-12-28"));
        assert_eq!(week_monday("2026-W53").as_deref(), Some("2026-12-28"));
        assert_eq!(week_monday(" 2026-W49 ").as_deref(), Some("2026-11-30"));
        // Steps keep both years inside 0001-9999.
        assert_eq!(week_shift("0001-01-01", -7), None);
        assert_eq!(week_shift("9999-12-27", 7), None);
        assert_eq!(week_shift("0001-01-01", 7).as_deref(), Some("0001-01-08"));
        assert_eq!(
            week_summary("9999-12-27", UserDateFormat::DayFirst),
            "27 Dec, 9999"
        );
        let value = CellValue::Week(Some("2026-11-30".into()));
        assert_eq!(week_raw(Some(&value)), r#"{"week":"2026-W49"}"#);
        assert_eq!(week_raw(None), r#"{"week":""}"#);
        assert_eq!(week_value(r#"{"week":""}"#), Ok(CellValue::Week(None)));
        assert_eq!(week_value(r#"{"week":"2026-W49"}"#), Ok(value));
        assert_eq!(
            week_value(r#"{"week":"2026-W50"}"#),
            Ok(CellValue::Week(Some("2026-12-07".into())))
        );
        assert_eq!(week_value(r#"{"week":"2026-12-01"}"#), Err(()));
    }
    #[test]
    fn country_pair_and_summary_keep_accepted_code_and_name() {
        let value = CellValue::Country(Some(CountryValue::new("AU".into(), "Australia".into())));
        assert_eq!(
            country_raw(Some(&value)),
            r#"{"code":"AU","name":"Australia"}"#
        );
        assert_eq!(country_raw(None), r#"{"code":"","name":""}"#);
        assert_eq!(
            country_summary(Some(&CountryValue::new("AU".into(), "Australia".into()))),
            "Australia (AU)"
        );
        assert_eq!(country_summary(None), "");
    }
    #[gpui_kit::test]
    fn country_editor_two_fields_lowercase_rejection_retry_and_dismiss_keep_the_draft(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = country_snapshot(Some("AU"), Some("Australia"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(trigger(ids().1)).label(),
                Some("Country for Ink: Australia (AU)")
            );
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(
                w.find(country_id("editor")).bounds().size.width,
                gpui_kit::px(360.)
            );
            assert_eq!(w.find(country_id("input-0")).value(), Some("AU"));
            assert_eq!(
                w.find(country_id("input-0")).label(),
                Some("Country code (two uppercase letters) for Country")
            );
            assert_eq!(
                w.find(country_id("input-0")).bounds().size.height,
                gpui_kit::px(22.)
            );
            assert_eq!(w.find(country_id("input-1")).value(), Some("Australia"));
            assert_eq!(
                w.find(country_id("input-1")).label(),
                Some("Country name for Country")
            );
            assert_eq!(w.find(country_id("apply")).label(), Some("Apply"));
            assert_eq!(w.find(country_id("clear")).label(), Some("Clear value"));
            assert_eq!(w.find(country_id("cancel")).label(), Some("Cancel"));
            w.click(country_id("input-0"), cx);
            w.press("secondary-a", cx);
            w.input("AUS", cx);
            assert_eq!(w.find(country_id("input-0")).value(), Some("AU"));
            w.press("secondary-a", cx);
            w.input("au", cx);
            assert_eq!(w.find(country_id("input-0")).value(), Some("au"));
            w.click(country_id("input-1"), cx);
            w.press("secondary-a", cx);
            w.input("Oz", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 0);
        cx.update_window(window, |_, w, cx| {
            w.click(country_id("apply"), cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Country(Some(CountryValue::new(
                    "au".into(),
                    "Oz".into()
                ))))
            );
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        cx.update_window(window, |_, w, cx| {
            let generation = cell.read(cx).intent_generation;
            let raw = cell.read(cx).current_raw(cx);
            let revision = cell.read(cx).baseline;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    raw,
                    revision,
                    Err(EditError::CountryFormat),
                    None,
                    w,
                    cx,
                )
            });
            assert_eq!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Country(Some(CountryValue::new("AU".into(), "Australia".into())))
            );
            assert_eq!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .unwrap()
                    .reason
                    .as_deref(),
                Some(COUNTRY_FORMAT_ERROR)
            );
            assert!(cell.read(cx).unsubmitted.is_some());
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("text-failure-{}-{}", ids().0, ids().1))
                    .role(),
                Some(Role::Alert)
            );
            assert_eq!(
                w.find(format!("text-retry-{}-{}", ids().0, ids().1))
                    .label(),
                Some("Retry change")
            );
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(country_id("input-0")).value(), Some("au"));
            assert_eq!(w.find(country_id("input-1")).value(), Some("Oz"));
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            w.click(format!("text-retry-{}-{}", ids().0, ids().1), cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 2);
        cx.update_window(window, |_, w, cx| {
            assert!(cell.read(cx).failed_value.is_some());
            assert!(cell.read(cx).unsubmitted.is_some());
            w.render_frame(cx);
            w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
            assert!(cell.read(cx).failed_value.is_none());
            assert_eq!(
                w.find(trigger(ids().1)).label(),
                Some("Country for Ink: Australia (AU)")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn country_editor_no_op_cancel_and_clear_use_one_staged_pair(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = country_snapshot(Some("AU"), Some("Australia"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(country_id("apply"), cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).wanted.is_none());
            w.click(trigger(ids().1), cx);
            w.click(country_id("input-1"), cx);
            w.press("secondary-a", cx);
            w.input("New Zealand", cx);
            w.click(country_id("cancel"), cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Country(Some(CountryValue::new("AU".into(), "Australia".into())))
            );
            w.click(trigger(ids().1), cx);
            w.click(country_id("clear"), cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Country(None)));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
    }
    #[gpui_kit::test]
    #[gpui_kit::test]
    fn location_editor_three_fields_seed_and_apply_keep_the_triple(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = location_snapshot(
                    Some("1 George Street"),
                    Some("-27.469771"),
                    Some("153.025124"),
                );
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(trigger(ids().1)).label(),
                Some("Location for Ink: 1 George Street")
            );
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(
                w.find(location_id("editor")).bounds().size.width,
                gpui_kit::px(360.)
            );
            assert_eq!(
                w.find(location_id("input-0")).value(),
                Some("1 George Street")
            );
            assert_eq!(
                w.find(location_id("input-0")).label(),
                Some("Address for Location")
            );
            assert_eq!(w.find(location_id("input-1")).value(), Some("-27.469771"));
            assert_eq!(
                w.find(location_id("input-1")).label(),
                Some("Latitude for Location")
            );
            assert_eq!(w.find(location_id("input-2")).value(), Some("153.025124"));
            assert_eq!(
                w.find(location_id("input-2")).label(),
                Some("Longitude for Location")
            );
            assert_eq!(w.find(location_id("apply")).label(), Some("Apply"));
            assert_eq!(w.find(location_id("clear")).label(), Some("Clear value"));
            assert_eq!(w.find(location_id("cancel")).label(), Some("Cancel"));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 0);
    }
    #[gpui_kit::test]
    fn timeline_editor_two_fields_seed_and_apply_keep_the_pair(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = timeline_snapshot(Some("2026-11-30"), Some("2026-12-06"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(
                w.find(timeline_id("editor")).bounds().size.width,
                gpui_kit::px(360.)
            );
            assert_eq!(w.find(timeline_id("input-0")).value(), Some("2026-11-30"));
            assert_eq!(
                w.find(timeline_id("input-0")).label(),
                Some("Start date for Timeline")
            );
            assert_eq!(w.find(timeline_id("input-1")).value(), Some("2026-12-06"));
            assert_eq!(
                w.find(timeline_id("input-1")).label(),
                Some("End date for Timeline")
            );
            assert_eq!(w.find(timeline_id("apply")).label(), Some("Apply timeline"));
            assert_eq!(w.find(timeline_id("clear")).label(), Some("Clear timeline"));
            assert_eq!(w.find(timeline_id("cancel")).label(), Some("Cancel"));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 0);
    }
    #[gpui_kit::test]
    fn world_clock_editor_single_zone_field_and_actions(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = world_clock_snapshot(Some("Australia/Brisbane"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(
                w.find(world_clock_id("editor")).bounds().size.width,
                gpui_kit::px(360.)
            );
            assert_eq!(
                w.find(world_clock_id("input")).value(),
                Some("Australia/Brisbane")
            );
            assert_eq!(
                w.find(world_clock_id("input")).label(),
                Some("Time zone for World clock")
            );
            assert_eq!(w.find(world_clock_id("apply")).label(), Some("Apply"));
            assert_eq!(w.find(world_clock_id("clear")).label(), Some("Clear value"));
            assert_eq!(w.find(world_clock_id("cancel")).label(), Some("Cancel"));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 0);
    }
    #[gpui_kit::test]
    fn doc_editor_title_and_content_fields_and_actions(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = doc_snapshot(Some("Spec"), Some("<p>Hello world</p>"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(w.find(doc_id("title")).value(), Some("Spec"));
            assert_eq!(
                w.find(doc_id("title")).label(),
                Some("Title for monday Doc")
            );
            assert!(w.try_find(doc_id("content")).is_some());
            assert_eq!(w.find(doc_id("apply")).label(), Some("Apply"));
            assert_eq!(w.find(doc_id("clear")).label(), Some("Clear value"));
            assert_eq!(w.find(doc_id("cancel")).label(), Some("Cancel"));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 0);
    }
    #[gpui_kit::test]
    fn country_mobile_touch_uses_the_same_two_field_editor_with_touch_sizes(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::px;
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = country_snapshot(Some("AU"), Some("Australia"));
                table.columns.text.clear();
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-320.), px(0.))),
                cx,
            );
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(w.find(country_id("editor")).bounds().size.width, px(344.));
            assert_eq!(w.find(country_id("input-0")).focused(), Some(true));
            assert_eq!(w.find(country_id("input-0")).bounds().size.height, px(44.));
            assert_eq!(w.find(country_id("input-1")).bounds().size.height, px(44.));
            assert_eq!(
                w.find(country_id("input-1")).label(),
                Some("Country name for Country")
            );
            assert_eq!(w.find(country_id("apply")).bounds().size.height, px(44.));
            assert_eq!(w.find(country_id("clear")).bounds().size.height, px(44.));
            assert_eq!(w.find(country_id("cancel")).bounds().size.height, px(44.));
            w.click(country_id("input-1"), cx);
            w.press("secondary-a", cx);
            w.input("New Zealand", cx);
            w.press("enter", cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Country(Some(CountryValue::new(
                    "AU".into(),
                    "New Zealand".into()
                ))))
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn week_editor_shows_iso_week_applies_monday_clear_and_cancel(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = week_snapshot(Some("2026-11-30"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(trigger(ids().1)).label(),
                Some("Week for Ink: 30 Nov, 2026 - 6 Dec, 2026")
            );
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(
                w.find(week_id("editor")).bounds().size.width,
                gpui_kit::px(360.)
            );
            assert_eq!(w.find(week_id("input")).value(), Some("2026-W49"));
            assert_eq!(w.find(week_id("input")).label(), Some("Week for Week"));
            assert_eq!(w.find(week_id("apply")).label(), Some("Apply"));
            assert_eq!(w.find(week_id("clear")).label(), Some("Clear value"));
            assert_eq!(w.find(week_id("cancel")).label(), Some("Cancel"));
            w.click(week_id("input"), cx);
            w.press("secondary-a", cx);
            w.input("2026-W50", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 0);
        cx.update_window(window, |_, w, cx| {
            w.click(week_id("apply"), cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Week(Some("2026-12-07".into())))
            );
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        cx.update_window(window, |_, w, cx| {
            let generation = cell.read(cx).intent_generation;
            let raw = cell.read(cx).current_raw(cx);
            let revision = cell.read(cx).baseline;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    raw,
                    revision,
                    Err(EditError::WeekStart),
                    None,
                    w,
                    cx,
                )
            });
            assert_eq!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .unwrap()
                    .reason
                    .as_deref(),
                Some(WEEK_START_ERROR)
            );
            assert_eq!(WEEK_START_ERROR, "Choose a week starting on Monday.");
            assert!(cell.read(cx).unsubmitted.is_some());
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(week_id("input")).value(), Some("2026-W50"));
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("text-failure-{}-{}", ids().0, ids().1))
                    .role(),
                Some(Role::Alert)
            );
            assert_eq!(
                w.find(format!("text-retry-{}-{}", ids().0, ids().1))
                    .label(),
                Some("Retry change")
            );
        })
        .unwrap();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(week_id("input"), cx);
            w.press("secondary-a", cx);
            w.input("2026-12-01", cx);
            w.click(week_id("apply"), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(cell.read(cx).error.as_deref(), Some(WEEK_START_ERROR));
            assert!(cell.read(cx).unsubmitted.is_some());
            w.render_frame(cx);
            assert_eq!(w.find(week_id("error")).role(), Some(Role::Alert));
            assert_eq!(w.find(week_id("input")).value(), Some("2026-12-01"));
            w.click(week_id("cancel"), cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert_eq!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Week(Some("2026-11-30".into()))
            );
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(week_id("clear"), cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Week(None)));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 2);
    }
    #[gpui_kit::test]
    fn week_step_buttons_save_monday_offsets_and_guard_the_year_bounds(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = week_snapshot(Some("2026-11-30"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(week_id("prev")).label(),
                Some("Previous week for Ink")
            );
            assert_eq!(w.find(week_id("next")).label(), Some("Next week for Ink"));
            // The reference reveals the step arrows while the cell is hovered.
            w.hover(trigger(ids().1), cx);
            w.render_frame(cx);
            assert_ne!(w.find(week_id("prev")).disabled(), Some(true));
            assert_ne!(w.find(week_id("next")).disabled(), Some(true));
            w.click(week_id("prev"), cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Week(Some("2026-11-23".into())))
            );
            assert_eq!(cell.read(cx).unsubmitted.as_ref().unwrap().revision, 1);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        cx.update_window(window, |_, w, cx| {
            assert_eq!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .map(|failure| failure.value.as_str()),
                Some(r#"{"week":"2026-W48"}"#)
            );
            w.hover(trigger(ids().1), cx);
            w.render_frame(cx);
            w.click(week_id("next"), cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Week(Some("2026-12-07".into())))
            );
            assert_eq!(cell.read(cx).unsubmitted.as_ref().unwrap().revision, 1);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 2);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                read.cells[0].value = CellValue::Week(Some("9999-12-27".into()));
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find(week_id("next")).disabled(), Some(true));
            assert_ne!(w.find(week_id("prev")).disabled(), Some(true));
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                read.cells[0].value = CellValue::Week(Some("0001-01-01".into()));
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find(week_id("prev")).disabled(), Some(true));
            assert_ne!(w.find(week_id("next")).disabled(), Some(true));
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                read.cells[0].value = CellValue::Week(None);
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert!(w.try_find(week_id("prev")).is_none());
            assert!(w.try_find(week_id("next")).is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn week_retained_draft_survives_reopen_and_mobile_touch_keeps_the_editor(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::px;
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = week_snapshot(Some("2026-11-30"));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(week_id("input"), cx);
            w.press("secondary-a", cx);
            w.input("2026-W50", cx);
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert_eq!(journal.kind, Some(ColumnKind::Week));
            assert_eq!(journal.value, r#"{"week":"2026-W50"}"#);
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(w.find(week_id("input")).value(), Some("2026-W50"));
            w.click(week_id("cancel"), cx);
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = week_snapshot(Some("2026-11-30"));
                table.columns.text.clear();
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-320.), px(0.))),
                cx,
            );
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(w.find(week_id("editor")).bounds().size.width, px(344.));
            assert_eq!(w.find(week_id("input")).focused(), Some(true));
            assert_eq!(w.find(week_id("input")).bounds().size.height, px(44.));
            assert_eq!(w.find(week_id("apply")).bounds().size.height, px(44.));
            assert_eq!(w.find(week_id("clear")).bounds().size.height, px(44.));
            assert_eq!(w.find(week_id("cancel")).bounds().size.height, px(44.));
            w.click(week_id("input"), cx);
            w.press("secondary-a", cx);
            w.input("2026-W49", cx);
            w.press("enter", cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).unsubmitted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn hour_desktop_segments_typeahead_partial_warning_reopen_and_cancel_keep_one_raw(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = hour_snapshot(Some("13:35"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                )
                .with_local_clock(|| Some((6, 33, UserTimeFormat::TwelveHour)));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("01"));
            assert_eq!(w.find(hour_id("segment-1")).value(), Some("35"));
            assert_eq!(w.find(hour_id("segment-2")).value(), Some("PM"));
            assert_eq!(w.find(hour_id("segment-0")).focused(), Some(true));
            w.press("up", cx);
            assert_eq!(cell.read(cx).current_raw(cx), "14:35");
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(writes.get(), 0);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("02"));
            w.press("backspace", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let height = w.find(hour_id("editor")).bounds().size.height;
            assert!(cell.read(cx).current_raw(cx).is_empty());
            assert_eq!(w.find(hour_id("segment-1")).value(), Some("35"));
            w.click(hour_id("apply"), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(cell.read(cx).intent_generation, 0);
            assert_eq!(
                w.find(hour_id("validation")).label(),
                Some("Please enter a valid value. The field is incomplete or has an invalid date.")
            );
            assert_eq!(w.find(hour_id("editor")).bounds().size.height, height);
            assert_eq!(writes.get(), 0);
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            w.click(trigger(ids().1), cx);
            for part in 0..3 {
                assert_eq!(
                    w.find(hour_id(&format!("segment-{part}"))).value(),
                    Some("")
                );
            }
            w.click(hour_id("cancel"), cx);
            assert!(cell.read(cx).wanted.is_none());
            w.click(trigger(ids().1), cx);
            w.input("2", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("02"));
            assert_eq!(w.find(hour_id("segment-1")).focused(), Some(true));
            w.input("5", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-1")).value(), Some("05"));
            assert_eq!(w.find(hour_id("segment-1")).focused(), Some(true));
            w.input("9", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-1")).value(), Some("59"));
            assert_eq!(w.find(hour_id("segment-2")).focused(), Some(true));
            assert_eq!(cell.read(cx).current_raw(cx), "14:59");
            assert_eq!(writes.get(), 0);
            w.click(hour_id("cancel"), cx);
            assert_eq!(cell.read(cx).accepted_text(), "13:35");
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn hour_desktop_zero_blur_modulo_and_last_minute_prefix_follow_native_fields(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let cycle = Rc::new(Cell::new(UserTimeFormat::TwelveHour));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = hour_snapshot(Some("13:35"));
                let cycle = cycle.clone();
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_local_clock(move || Some((6, 33, cycle.get())));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.click(trigger(ids().1), cx);
            w.input("0", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("00"));
            assert!(cell.read(cx).current_raw(cx).is_empty());
            w.press("enter", cx);
            assert!(cell.read(cx).editing);
            assert!(w.try_find(hour_id("validation")).is_some());
            assert_eq!(cell.read(cx).intent_generation, 0);
            w.click(hour_id("segment-1"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("12"));
            assert_eq!(cell.read(cx).current_raw(cx), "12:35");
            w.click(hour_id("segment-0"), cx);
            w.input("1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.input("3", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("01"));
            assert_eq!(w.find(hour_id("segment-2")).value(), Some("PM"));
            assert_eq!(cell.read(cx).current_raw(cx), "13:35");
            w.click(hour_id("cancel"), cx);
            cycle.set(UserTimeFormat::TwentyFourHour);
            w.click(trigger(ids().1), cx);
            assert!(w.try_find(hour_id("segment-2")).is_none());
            w.input("2", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.input("9", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("23"));
            assert_eq!(cell.read(cx).current_raw(cx), "23:35");
            w.input("9", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-1")).value(), Some("09"));
            w.input("9", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-1")).value(), Some("99"));
            assert_eq!(cell.read(cx).current_raw(cx), "23:59");
            w.input("1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-1")).value(), Some("91"));
            assert_eq!(cell.read(cx).current_raw(cx), "23:59");
            w.click(hour_id("segment-0"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(hour_id("segment-1")).value(), Some("59"));
            w.click(hour_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn hour_desktop_clock_lists_write_draft_restore_escape_and_enter_without_saving(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = hour_snapshot(Some("13:35"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                )
                .with_local_clock(|| Some((9, 7, UserTimeFormat::TwelveHour)));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.click(trigger(ids().1), cx);
            w.click(hour_id("clock"), cx);
            assert_eq!(
                w.find(hour_id("desktop-picker")).bounds().size,
                gpui_kit::size(gpui_kit::px(172.), gpui_kit::px(260.))
            );
            w.click(hour_id("column-value-0-2"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "14:35");
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("02"));
            assert_eq!(writes.get(), 0);
            w.press("escape", cx);
            assert!(cell.read(cx).hour_picker.is_some());
            assert_eq!(cell.read(cx).current_raw(cx), "13:35");
            let row = w.find(hour_id("column-value-0-1")).bounds();
            let column = w.find(hour_id("column-0")).bounds();
            assert!(row.top() >= column.top());
            assert!(row.bottom() <= column.bottom());
            w.press("escape", cx);
            assert!(cell.read(cx).hour_picker.is_none());
            assert!(cell.read(cx).editing);
            w.click(hour_id("clock"), cx);
            w.press("end", cx);
            w.press("right", cx);
            w.press("home", cx);
            w.press("right", cx);
            w.press("home", cx);
            assert_eq!(cell.read(cx).current_raw(cx), "00:00");
            w.press("enter", cx);
            assert!(cell.read(cx).hour_picker.is_none());
            assert!(cell.read(cx).editing);
            assert_eq!(writes.get(), 0);
            w.click(hour_id("apply"), cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Hour(Some("00:00".into())))
            );
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
    }
    #[gpui_kit::test]
    fn hour_mobile_clock_keyboard_set_clear_cancel_and_outside_are_staged(cx: &mut TestAppContext) {
        use gpui_kit::{point, px};
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = hour_snapshot(Some("13:35"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                )
                .with_local_clock(|| Some((6, 33, UserTimeFormat::TwelveHour)));
                table.columns.text.clear();
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(-320.), px(0.))),
                cx,
            );
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(hour_id("apply")).focused(), Some(true));
            w.click(hour_id("input"), cx);
            assert_eq!(
                w.find(hour_id("picker")).bounds().size,
                gpui_kit::size(px(290.), px(494.))
            );
            assert!(
                cell.read(cx)
                    .hour_picker
                    .as_ref()
                    .unwrap()
                    .focus
                    .contains_focused(w, cx)
            );
            w.click(hour_dial_id(2), cx);
            assert!(cell.read(cx).hour_picker.as_ref().unwrap().minute_view);
            w.click(hour_dial_id(35), cx);
            w.click(hour_id("picker-set"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "14:35");
            assert_eq!(cell.read(cx).accepted_text(), "13:35");
            assert_eq!(writes.get(), 0);
            let outside = point(px(4.), px(4.));
            w.pointer_down(outside, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(outside, gpui_kit::MouseButton::Left, cx);
            assert!(!cell.read(cx).editing);
            w.click(trigger(ids().1), cx);
            assert!(
                w.find(hour_id("input"))
                    .label()
                    .unwrap()
                    .contains("2:35 PM")
            );
            w.click(hour_id("input"), cx);
            w.click(hour_dial_id(3), cx);
            w.click(hour_id("picker-cancel"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "14:35");
            w.click(hour_id("input"), cx);
            w.click(hour_id("picker-clear"), cx);
            assert!(cell.read(cx).current_raw(cx).is_empty());
            assert_eq!(writes.get(), 0);
            w.click(hour_id("cancel"), cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "13:35");
            w.click(hour_id("input"), cx);
            w.click(hour_id("picker-mode"), cx);
            assert_eq!(
                w.find(hour_id("picker")).bounds().size,
                gpui_kit::size(px(290.), px(362.))
            );
            assert!(
                cell.read(cx)
                    .hour_picker
                    .as_ref()
                    .unwrap()
                    .focus
                    .contains_focused(w, cx)
            );
            assert_eq!(w.find(hour_id("picker-input-0")).value(), Some(""));
            w.click(hour_id("picker-input-0"), cx);
            w.input("02", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click(hour_id("picker-input-1"), cx);
            w.input("42", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click(hour_id("picker-period-select"), cx);
            w.click(format!("hour-period-choice-{}-{}-0", ids().0, ids().1), cx);
            w.click(hour_id("picker-set"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "02:42");
            assert_eq!(writes.get(), 0);
            assert_eq!(cell.read(cx).intent_generation, 0);
            w.click(hour_id("apply"), cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Hour(Some("02:42".into())))
            );
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
    }
    #[gpui_kit::test]
    fn hour_mobile_fresh_clock_noops_invalid_keyboard_readonly_and_late_lifetime(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{point, px};
        use std::{cell::Cell, rc::Rc};
        let reads = Rc::new(Cell::new(0));
        let current = Rc::new(Cell::new(Some((6, 33, UserTimeFormat::TwelveHour))));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = hour_snapshot(None);
                let current = current.clone();
                let reads = reads.clone();
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_local_clock(move || {
                    reads.set(reads.get() + 1);
                    current.get()
                });
                table.columns.text.clear();
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(-320.), px(0.))),
                cx,
            );
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(reads.get(), 1);
            current.set(Some((9, 7, UserTimeFormat::TwelveHour)));
            w.render_frame(cx);
            assert_eq!(reads.get(), 1);
            assert!(cell.read(cx).wanted.is_none());
            w.click(hour_id("input"), cx);
            assert_eq!(reads.get(), 2);
            let old = cell.read(cx).hour_picker.as_ref().unwrap().id;
            let time = cell
                .read(cx)
                .hour_picker
                .as_ref()
                .unwrap()
                .candidate
                .read(cx)
                .time();
            assert_eq!((time.hour(), time.minute(), time.second()), (9, 7, 0));
            assert!(cell.read(cx).current_raw(cx).is_empty());
            w.click(hour_id("picker-clear"), cx);
            assert!(cell.read(cx).wanted.is_none());
            w.click(hour_id("input"), cx);
            let new = cell.read(cx).hour_picker.as_ref().unwrap().id;
            assert_ne!(new, old);
            cell.update(cx, |cell, cx| {
                cell.choose_hour_value(old, 0, 1, true, w, cx)
            });
            assert_eq!(
                cell.read(cx)
                    .hour_picker
                    .as_ref()
                    .unwrap()
                    .candidate
                    .read(cx)
                    .time()
                    .hour(),
                9
            );
            w.click(hour_id("picker-mode"), cx);
            w.click(hour_id("picker-input-0"), cx);
            w.input("99", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click(hour_id("picker-set"), cx);
            assert!(cell.read(cx).hour_picker.is_some());
            assert_eq!(w.find(hour_id("picker-error")).role(), Some(Role::Alert));
            assert!(cell.read(cx).hour_picker.as_ref().unwrap().error);
            assert!(cell.read(cx).current_raw(cx).is_empty());
            w.press("escape", cx);
            assert!(cell.read(cx).hour_picker.is_none());
            assert!(cell.read(cx).editing);
            w.click(hour_id("cancel"), cx);
            table.update(cx, |table, cx| {
                table.accept_columns(hour_snapshot(Some("13:35")), w, cx)
            });
            w.click(trigger(ids().1), cx);
            w.click(hour_id("input"), cx);
            w.click(hour_id("picker-set"), cx);
            assert!(cell.read(cx).wanted.is_none());
            w.click(hour_id("input"), cx);
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Mobile, false, false, cx)
            });
            assert!(cell.read(cx).hour_picker.is_none());
            assert_eq!(cell.read(cx).current_raw(cx), "13:35");
            assert_eq!(cell.read(cx).intent_generation, 0);
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Mobile, true, false, cx)
            });
            w.click(hour_id("cancel"), cx);
            table.update(cx, |table, cx| {
                table.accept_columns(hour_snapshot(None), w, cx)
            });
            current.set(None);
            w.click(trigger(ids().1), cx);
            w.click(hour_id("input"), cx);
            assert!(cell.read(cx).hour_picker.is_none());
            assert!(cell.read(cx).time_text_fallback);
            assert_eq!(w.find(hour_id("segment-0")).focused(), Some(true));
            assert!(cell.read(cx).current_raw(cx).is_empty());
            assert!(cell.read(cx).wanted.is_none());
            w.click(hour_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn hour_empty_apply_and_clear_send_null_while_cancel_does_not(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = hour_snapshot(None);
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                )
                .with_local_clock(|| Some((6, 33, UserTimeFormat::TwelveHour)));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.click(trigger(ids().1), cx);
            w.click(hour_id("cancel"), cx);
            assert_eq!(writes.get(), 0);
            w.click(trigger(ids().1), cx);
            w.click(hour_id("apply"), cx);
            assert_eq!(cell.read(cx).intent_generation, 1);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Hour(None)));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        cx.update_window(window, |_, w, cx| {
            w.click(trigger(ids().1), cx);
            w.click(hour_id("clear"), cx);
            assert_eq!(cell.read(cx).intent_generation, 2);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Hour(None)));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 2);
    }
    #[gpui_kit::test]
    fn hour_mobile_touch_dial_and_clamped_resize_zoom_keep_raw_until_set(cx: &mut TestAppContext) {
        use gpui_kit::{PlatformInput, TouchEvent, TouchId, TouchPhase, point, px};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = hour_snapshot(Some("13:35"));
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_local_clock(|| Some((6, 33, UserTimeFormat::TwentyFourHour)));
                table.columns.text.clear();
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(-320.), px(0.))),
                cx,
            );
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(hour_id("input"), cx);
            let bounds = w.find(hour_id("dial")).bounds();
            let positions = [
                bounds.center() + point(px(0.), px(-90.)),
                bounds.center() + point(px(90.), px(0.)),
                bounds.center() + point(px(90.), px(0.)),
            ];
            for (phase, position) in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended]
                .into_iter()
                .zip(positions)
            {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(101),
                        phase,
                        position,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
            }
            assert!(cell.read(cx).hour_picker.as_ref().unwrap().minute_view);
            assert_eq!(
                cell.read(cx)
                    .hour_picker
                    .as_ref()
                    .unwrap()
                    .candidate
                    .read(cx)
                    .time()
                    .hour(),
                15
            );
            let bounds = w.find(hour_id("dial")).bounds();
            let angle = 198_f32.to_radians();
            let position = bounds.center() + point(px(90. * angle.sin()), px(-90. * angle.cos()));
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(102),
                        phase,
                        position,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
            }
            assert_eq!(
                cell.read(cx)
                    .hour_picker
                    .as_ref()
                    .unwrap()
                    .candidate
                    .read(cx)
                    .time()
                    .minute(),
                33
            );
            assert_eq!(cell.read(cx).current_raw(cx), "13:35");
            w.click(hour_id("picker-set"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "15:33");
            assert_eq!(cell.read(cx).intent_generation, 0);
            w.click(hour_id("input"), cx);
        })
        .unwrap();
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(380.)));
        cx.update(|cx| gpui_kit::component::Theme::update(cx, |theme| theme.font_size = px(20.)));
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let panel = w.find(hour_id("picker")).bounds();
            assert!(panel.left() >= px(8.));
            assert!(panel.right() <= px(352.));
            assert!(panel.top() >= px(8.));
            assert!(panel.bottom() <= px(372.));
            w.scroll(
                hour_id("picker"),
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-500.))),
                cx,
            );
            w.render_frame(cx);
            let cancel = w.find(hour_id("picker-cancel")).bounds();
            assert!(cancel.top() >= panel.top());
            assert!(cancel.bottom() <= panel.bottom());
            w.click(hour_id("picker-cancel"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "15:33");
        })
        .unwrap();
        cx.update(|cx| gpui_kit::component::Theme::update(cx, |theme| theme.font_size = px(16.)));
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click(hour_id("cancel"), cx);
            assert_eq!(cell.read(cx).accepted_text(), "13:35");
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn hour_freshness_compares_values_and_keeps_two_raw_latest_notices_above_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut read = hour_snapshot(Some("13:35"));
                read.user_presentation =
                    UserPresentation::new(1, UserDateFormat::DayFirst, UserTimeFormat::TwelveHour);
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_local_clock(|| Some((6, 33, UserTimeFormat::TwelveHour)));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.click(trigger(ids().1), cx);
            w.press("up", cx);
            assert_eq!(cell.read(cx).current_raw(cx), "14:35");
            let mut read = hour_snapshot(Some("13:35"));
            read.cells[0].revision = 2;
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            assert!(
                w.try_find(format!("hour-changed-{}-{}-0", ids().0, ids().1))
                    .is_none()
            );
            let mut read = hour_snapshot(Some("16:20"));
            read.cells[0].revision = 3;
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let field = w.find(hour_id("input")).bounds();
            let message =
                "Changed while you were editing. Latest saved: 16:20. Your draft is unchanged.";
            for index in 0..2 {
                let node = w.find(format!("hour-changed-{}-{}-{index}", ids().0, ids().1));
                assert!(node.bounds().bottom() < field.top());
                assert!(
                    gpui_kit::base::test_support::texts(w)
                        .iter()
                        .any(|painted| painted.path().starts_with(node.path())
                            && painted.text() == message
                            && painted.visible())
                );
            }
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("02"));
            assert_eq!(cell.read(cx).current_raw(cx), "14:35");
            assert_eq!(cell.read(cx).baseline, 1);
            w.press("escape", cx);
            w.click(trigger(ids().1), cx);
            assert!(
                w.try_find(format!("hour-changed-{}-{}-0", ids().0, ids().1))
                    .is_none()
            );
            w.click(hour_id("cancel"), cx);
            assert_eq!(
                w.find(trigger(ids().1)).label(),
                Some("Hour for Ink: 04:20 PM")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn hour_failed_raw_cold_reason_and_independent_fresh_draft_survive_dismiss(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = hour_snapshot(Some("13:35"));
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_local_clock(|| Some((6, 33, UserTimeFormat::TwelveHour)));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.click(trigger(ids().1), cx);
            w.press("up", cx);
            w.click(hour_id("apply"), cx);
            let generation = cell.read(cx).intent_generation;
            let revision = cell.read(cx).baseline;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    "14:35".into(),
                    revision,
                    Err(EditError::HourFormat),
                    None,
                    w,
                    cx,
                )
            });
            assert_eq!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .unwrap()
                    .reason
                    .as_deref(),
                Some("Use a 24-hour time in HH:mm format.")
            );
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("01"));
            w.press("up", cx);
            w.press("up", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(cell.read(cx).current_raw(cx), "15:35");
            let saved = cell.read(cx).wanted.clone();
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(saved), w, cx));
            assert!(!cell.read(cx).editing);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("03"));
            assert_eq!(cell.read(cx).failed_value.as_ref().unwrap().value, "14:35");
            w.render_frame(cx);
            w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
            assert!(!cell.read(cx).failed);
            assert!(!cell.read(cx).editing);
            assert_eq!(cell.read(cx).current_raw(cx), "15:35");
            assert!(cell.read(cx).wanted.is_some());
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(hour_id("segment-0")).value(), Some("03"));
            w.click(hour_id("cancel"), cx);
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(cell.read(cx).accepted_text(), "13:35");
        })
        .unwrap();
    }
    fn phone_snapshot(
        number: Option<&str>,
        country: Option<&str>,
    ) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Phone;
        read.columns[1].title = "Phone".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Phone(None);
        }
        read.cells[0].value = CellValue::Phone(
            number.map(|number| PhoneValue::new(number.into(), country.map(str::to_owned))),
        );
        read
    }
    fn phone_id(part: &str) -> String {
        format!("phone-{part}-{}-{}", ids().0, ids().1)
    }
    #[test]
    fn phone_target_flag_and_legacy_pair_keep_raw_number_bytes() {
        assert_eq!(phone_target(" +61 (02) 5555 #42 * "), "tel:+61025555%2342*");
        assert_eq!(phone_target("x١2#"), "tel:2%23");
        assert_eq!(phone_flag("au").as_deref(), Some("🇦🇺"));
        assert_eq!(phone_flag("ß").as_deref(), Some("🇸🇸"));
        assert!(phone_flag("A").is_none());
        assert!(phone_flag("1A").is_none());
        let pair = destination_pair(Some(&CellValue::Phone(Some(PhoneValue::new(
            " +61 ".into(),
            Some("AU".into()),
        )))));
        assert_eq!(
            serde_json::to_string(&pair).unwrap(),
            r#"{"url":" +61 ","label":"AU"}"#
        );
        assert_eq!(ecma_trim("\u{feff}au\u{feff}").to_uppercase(), "AU");
        assert_eq!(ecma_trim("\u{85}au\u{85}").to_uppercase(), "\u{85}AU\u{85}");
    }
    #[gpui_kit::test]
    fn phone_editor_normalizes_country_and_preserves_blank_number_until_server_validation(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(phone_snapshot(None, None), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            click_link_edit(w, cx);
            assert_eq!(
                w.find(phone_id("editor")).bounds().size,
                gpui_kit::size(gpui_kit::px(300.), gpui_kit::px(171.))
            );
            assert_eq!(w.find(phone_id("input-0")).focused(), Some(true));
            assert_eq!(
                w.find(phone_id("input-0")).role(),
                Some(Role::PhoneNumberInput)
            );
            assert_eq!(
                w.find(phone_id("input-1")).label(),
                Some("Country code (optional) for Phone")
            );
            for part in ["apply", "clear", "cancel"] {
                assert!(w.try_find(phone_id(part)).is_none());
            }
            w.input(" +61 (02) 5555 #42 ", cx);
            w.click(phone_id("input-1"), cx);
            w.input("au", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click("board-search-input", cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Phone(Some(PhoneValue::new(
                    " +61 (02) 5555 #42 ".into(),
                    Some("AU".into())
                ))))
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(phone_snapshot(Some("123"), Some("AU")), w, cx)
            });
            assert_eq!(cell.read(cx).accepted_text(), "123");
            click_link_edit(w, cx);
            assert!(cell.read(cx).editing);
            assert_eq!(w.find(phone_id("input-0")).value(), Some("123"));
            w.press("secondary-a", cx);
            w.press("backspace", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let pair: DestinationDraft =
                serde_json::from_str(&cell.read(cx).current_raw(cx)).unwrap();
            assert!(pair.url.is_empty());
            w.press("enter", cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Phone(None)));
            assert!(w.try_find(phone_id("error")).is_none());
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(phone_snapshot(Some("123"), Some("AU")), w, cx)
            });
            click_link_edit(w, cx);
            w.press("secondary-a", cx);
            w.input("  ", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.press("enter", cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Phone(Some(PhoneValue::new("  ".into(), None))))
            );
            assert!(w.try_find(phone_id("error")).is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn phone_delegate_open_uses_current_context_and_readonly_flag_does_not_launch_on_space(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::RefCell, rc::Rc};
        let opened = Rc::new(RefCell::new(Vec::new()));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = phone_snapshot(Some(" +61 (02) 5555 #42 "), Some("AU"));
                let opened = opened.clone();
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_external_url_opener(move |url, target| {
                    opened.borrow_mut().push((url.to_owned(), target))
                });
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(phone_id("caption"), cx);
            assert_eq!(
                opened.borrow().as_slice(),
                [(
                    "tel:+61025555%2342".into(),
                    session::ExternalUrlTarget::CurrentContext
                )]
            );
            assert!(cell.read(cx).phone_launch.is_none());
            w.press("space", cx);
            assert_eq!(opened.borrow().len(), 1);
            w.press("tab", cx);
            assert_eq!(w.find(trigger(ids().1)).focused(), Some(true));
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Desktop, false, false, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find(trigger(ids().1)).disabled(), Some(true));
            w.click(phone_id("caption"), cx);
            assert_eq!(opened.borrow().len(), 2);
            assert_eq!(cell.read(cx).intent_generation, 0);
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn phone_native_confirm_cancel_failure_and_success_keep_save_journal_untouched(
        cx: &mut TestAppContext,
    ) {
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
        };
        let calls = Rc::new(Cell::new(0));
        let replies = Rc::new(RefCell::new(std::collections::VecDeque::from([
            Ok(false),
            Err(()),
            Ok(true),
        ])));
        let writes = Rc::new(Cell::new(0));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = phone_snapshot(Some("123"), Some("AU"));
                let calls = calls.clone();
                let replies = replies.clone();
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                )
                .with_external_url_launcher(move |url| {
                    assert_eq!(url, "tel:123");
                    calls.set(calls.get() + 1);
                    let reply = replies.borrow_mut().pop_front().unwrap();
                    Box::pin(async move { reply })
                });
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(phone_id("caption"), cx);
            assert!(cell.read(cx).phone_launch.is_some());
            assert_eq!(w.find(phone_id("launch-cancel")).label(), Some("Cancel"));
            assert_eq!(w.find(phone_id("launch-open")).label(), Some("Open"));
            assert!(cell.read(cx).phone_focus.contains_focused(w, cx));
            w.click(phone_id("launch-cancel"), cx);
            assert_eq!(calls.get(), 0);
            w.click(phone_id("caption"), cx);
            assert!(table.update(cx, |table, cx| table.dismiss_top(w, cx)));
            assert!(cell.read(cx).phone_launch.is_none());
            assert_eq!(calls.get(), 0);
        })
        .unwrap();
        for expected in [
            Some("No application is available for this link."),
            Some("The external application could not be opened."),
            None,
        ] {
            cx.update_window(window, |_, w, cx| {
                w.click(phone_id("caption"), cx);
                w.click(phone_id("launch-open"), cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window,|_,w,cx|{
                if let Some(expected)=expected {
                    assert!(matches!(cell.read(cx).phone_launch.as_ref().map(|launch|&launch.stage),Some(PhoneLaunchStage::Failure(message)) if *message==expected));
                    w.render_frame(cx);w.click(phone_id("launch-ok"),cx);
                }
                assert!(cell.read(cx).phone_launch.is_none());
                assert!(!cell.read(cx).failed);assert!(cell.read(cx).wanted.is_none());assert_eq!(cell.read(cx).intent_generation,0);
            }).unwrap();
        }
        assert_eq!(calls.get(), 3);
        assert_eq!(writes.get(), 0);
    }
    #[gpui_kit::test]
    fn phone_native_launch_lifetime_rejects_duplicate_and_late_modal_callbacks(
        cx: &mut TestAppContext,
    ) {
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
        };
        let calls = Rc::new(Cell::new(0));
        let replies = Rc::new(RefCell::new(Vec::new()));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = phone_snapshot(Some("123"), None);
                let calls = calls.clone();
                let replies = replies.clone();
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_external_url_launcher(move |_| {
                    calls.set(calls.get() + 1);
                    let (tx, rx) = futures::channel::oneshot::channel();
                    replies.borrow_mut().push(tx);
                    Box::pin(async move { rx.await.unwrap_or(Err(())) })
                });
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let old = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(phone_id("caption"), cx);
                let old = cell.read(cx).phone_launch.as_ref().unwrap().id;
                w.click(phone_id("launch-open"), cx);
                assert_eq!(calls.get(), 1);
                cell.update(cx, |cell, cx| {
                    cell.open_phone_launch("tel:123".into(), w, cx)
                });
                assert_eq!(calls.get(), 1);
                assert!(table.update(cx, |table, cx| table.dismiss_top(w, cx)));
                w.click(phone_id("caption"), cx);
                assert_ne!(cell.read(cx).phone_launch.as_ref().unwrap().id, old);
                cell.update(cx, |cell, cx| cell.confirm_phone_launch(old, w, cx));
                assert_eq!(calls.get(), 1);
                old
            })
            .unwrap();
        cx.run_until_parked();
        assert!(replies.borrow_mut().remove(0).send(Ok(false)).is_err());
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert!(matches!(
                cell.read(cx)
                    .phone_launch
                    .as_ref()
                    .map(|launch| &launch.stage),
                Some(PhoneLaunchStage::Confirm(_))
            ));
            assert_ne!(cell.read(cx).phone_launch.as_ref().unwrap().id, old);
            cell.update(cx, |cell, cx| cell.unavailable(w, cx));
            assert!(cell.read(cx).phone_launch.is_none());
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn phone_failed_pair_cold_reason_and_fresh_country_remain_independent(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(phone_snapshot(Some("123"), Some("AU")), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        for (error, reason) in [
            (EditError::PhoneFormat, "Enter a phone number."),
            (
                EditError::PhoneCountry,
                "Use an uppercase two-letter country code for the phone number.",
            ),
        ] {
            cx.update_window(window, |_, w, cx| {
                click_link_edit(w, cx);
                w.press("secondary-a", cx);
                w.input("call", cx);
                w.click(phone_id("input-1"), cx);
                w.press("secondary-a", cx);
                w.input("1", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.press("enter", cx);
                let generation = cell.read(cx).intent_generation;
                let raw = cell.read(cx).current_raw(cx);
                let revision = cell.read(cx).baseline;
                click_link_edit(w, cx);
                cell.update(cx, |cell, cx| {
                    cell.finish_intent(generation, raw, revision, Err(error), None, w, cx)
                });
                assert_eq!(w.find(phone_id("input-0")).value(), Some("call"));
                w.click(phone_id("input-1"), cx);
                w.press("secondary-a", cx);
                w.input("NZ", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                let saved = cell.read(cx).wanted.clone();
                cell.update(cx, |cell, cx| cell.finish_recovery(Ok(saved), w, cx));
                assert!(!cell.read(cx).editing);
                assert_eq!(
                    cell.read(cx)
                        .failed_value
                        .as_ref()
                        .unwrap()
                        .reason
                        .as_deref(),
                    Some(reason)
                );
                click_link_edit(w, cx);
                assert_eq!(w.find(phone_id("input-0")).value(), Some("call"));
                assert_eq!(w.find(phone_id("input-1")).value(), Some("NZ"));
                w.press("escape", cx);
                assert!(cell.read(cx).failed);
                w.render_frame(cx);
                w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
                assert!(cell.read(cx).wanted.is_none());
            })
            .unwrap();
            cx.run_until_parked();
        }
    }
    #[gpui_kit::test]
    fn phone_mobile_touch_uses_one_editor_and_viewport_clamped_nontext_confirmation(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{PlatformInput, TouchEvent, TouchId, TouchPhase, point, px};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(phone_snapshot(Some("123"), Some("AU")), w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(-320.), px(0.))),
                cx,
            );
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let target = w.find(phone_id("caption")).bounds();
            let position = point(
                (target.left().max(px(220.)) + target.right().min(px(359.))) / 2.,
                target.center().y,
            );
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(93),
                        phase,
                        position,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
            }
            let panel = w.find(phone_id("launch-dialog")).bounds();
            assert_eq!(panel.size.width, px(310.));
            assert!(panel.left() >= px(8.));
            assert!(panel.right() <= px(352.));
            assert!(panel.top() >= px(8.));
            assert!(panel.bottom() <= px(632.));
            assert!(cell.read(cx).phone_focus.contains_focused(w, cx));
            assert!(!cell.read(cx).editing);
            let position = w.find(phone_id("launch-cancel")).bounds().center();
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(94),
                        phase,
                        position,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
            }
            assert!(cell.read(cx).phone_launch.is_none());
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(cell.read(cx).intent_generation, 0);
            let target = w.find(trigger(ids().1)).bounds();
            let position = point(target.right().min(px(357.)) - px(2.), target.center().y);
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(95),
                        phase,
                        position,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
            }
            let editor = w.find(phone_id("editor")).bounds();
            assert_eq!(editor.size, gpui_kit::size(px(300.), px(171.)));
            assert!(editor.left() >= px(8.));
            assert!(editor.right() <= px(352.));
            assert_eq!(w.find(phone_id("input-0")).value(), Some("123"));
            assert_eq!(w.find(phone_id("input-1")).value(), Some("AU"));
            w.press("escape", cx);
        })
        .unwrap();
    }
    #[test]
    fn email_html_sanitization_validation_idn_projection_and_mailto_are_exact() {
        assert_eq!(
            email_from_input(" \tReview+Tag@Example.INVALID\r\n "),
            "Review+Tag@Example.INVALID"
        );
        assert_eq!(
            email_from_input("a@bücher.example"),
            "a@xn--bcher-kva.example"
        );
        assert_eq!(
            email_projection("a@xn--bcher-kva.example"),
            "a@bücher.example"
        );
        assert_eq!(
            email_projection("a@xn--invalid-.example"),
            "a@xn--invalid-.example"
        );
        assert_eq!(
            email_target("Review+Tag@Example.INVALID"),
            "mailto:Review%2BTag%40Example.INVALID"
        );
        assert_eq!(
            email_target("é!'()*~@example.invalid"),
            "mailto:%C3%A9!'()*~%40example.invalid"
        );
        for value in [
            "",
            "a@b",
            ".a..b.@example.invalid",
            "a+b@Example.INVALID",
            "a@xn--bcher-kva.example",
        ] {
            assert!(email_validation(value).is_none(), "{value}");
        }
        assert!(email_validation(&format!("{}@b", "a".repeat(8193))).is_none());
        for (value, message) in [
            (
                "ink",
                "Please include an '@' in the email address. 'ink' is missing an '@'.",
            ),
            (
                "@example.invalid",
                "Please enter a part followed by '@'. '@example.invalid' is incomplete.",
            ),
            (
                "ink@",
                "Please enter a part following '@'. 'ink@' is incomplete.",
            ),
            (
                "in k@example.invalid",
                "A part followed by '@' should not contain the symbol ' '.",
            ),
            (
                "ink@example,invalid",
                "A part following '@' should not contain the symbol ','.",
            ),
            (
                "ink@example..invalid",
                "'.' is used at a wrong position in 'example..invalid'.",
            ),
            ("ink@-example.invalid", "Please enter an email address."),
        ] {
            assert_eq!(email_validation(value).as_deref(), Some(message));
        }
        assert!(email_validation(&format!("a@{}", "b".repeat(64))).is_some());
    }
    #[gpui_kit::test]
    fn email_editor_native_style_validation_overlay_sanitization_and_paired_commit(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(email_snapshot(None, None), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            click_link_edit(w, cx);
            assert_eq!(w.find(email_id("input-0")).focused(), Some(true));
            assert_eq!(
                w.find(email_id("editor")).bounds().size,
                gpui_kit::size(gpui_kit::px(300.), gpui_kit::px(171.))
            );
            assert_eq!(
                w.find(email_id("input-0")).bounds().size.height,
                gpui_kit::px(21.)
            );
            for part in ["apply", "clear", "cancel"] {
                assert!(w.try_find(email_id(part)).is_none());
            }
            w.input("ink", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let ink_width = cx
            .update_window(window, |_, w, cx| {
                w.press("enter", cx);
                assert!(cell.read(cx).editing);
                assert!(!cell.read(cx).pending());
                assert_eq!(cell.read(cx).intent_generation, 0);
                assert_eq!(w.find(email_id("input-0")).focused(), Some(true));
                assert_eq!(
                    w.find(email_id("editor")).bounds().size.height,
                    gpui_kit::px(171.)
                );
                assert_eq!(
                    w.find(email_id("validation")).label(),
                    Some("Please include an '@' in the email address. 'ink' is missing an '@'.")
                );
                let warning = w.find(email_id("validation")).bounds();
                let body = w.find(email_id("validation-body")).bounds();
                let arrow = w.find(email_id("validation-arrow")).bounds();
                let icon = w.find(email_id("validation-icon")).bounds();
                let main = w.find(email_id("validation-main"));
                let sub = w.find(email_id("validation-sub"));
                assert!(warning.size.width <= w.viewport_size().width / 2.);
                assert_eq!(warning.top(), w.find(email_id("input-0")).bounds().bottom());
                assert_eq!(arrow.size.height, gpui_kit::px(8.));
                assert_eq!(body.top(), arrow.bottom());
                assert_eq!(
                    icon.size,
                    gpui_kit::size(gpui_kit::px(23.), gpui_kit::px(23.))
                );
                assert_eq!(icon.left() - body.left(), gpui_kit::px(9.));
                assert_eq!(icon.top() - body.top(), gpui_kit::px(9.));
                assert_eq!(main.bounds().left() - icon.right(), gpui_kit::px(8.));
                assert_eq!(main.bounds().top() - body.top(), gpui_kit::px(12.));
                assert_eq!(
                    sub.bounds().top() - main.bounds().bottom(),
                    gpui_kit::px(4.)
                );
                assert_eq!(
                    main.label(),
                    Some("Please include an '@' in the email address.")
                );
                assert_eq!(sub.label(), Some("'ink' is missing an '@'."));
                assert!(body.left() >= gpui_kit::px(8.));
                assert!(body.right() <= w.viewport_size().width - gpui_kit::px(8.));
                assert!(
                    w.find(email_id("validation")).bounds().top()
                        < w.find(email_id("input-1")).bounds().bottom()
                );
                assert!(w.try_find(email_id("error")).is_none());
                w.click("board-search-input", cx);
                assert!(cell.read(cx).editing);
                assert_eq!(w.find("board-search-input").focused(), Some(true));
                warning.size.width
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).editing);
            assert_eq!(w.find("board-search-input").focused(), Some(true));
            assert!(w.try_find(email_id("validation")).is_none());
            assert!(!cell.read(cx).pending());
            assert_eq!(cell.read(cx).intent_generation, 0);
            let pair: DestinationDraft =
                serde_json::from_str(&cell.read(cx).current_raw(cx)).unwrap();
            assert_eq!(pair.url, "ink");
            assert_eq!(cell.read(cx).accepted_text(), "");
            w.click(email_id("input-0"), cx);
            assert_eq!(w.find(email_id("input-0")).focused(), Some(true));
            assert!(w.try_find(email_id("validation")).is_none());
            w.press("secondary-a", cx);
            w.input("ink@-example.invalid", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.press("enter", cx);
            let warning = w.find(email_id("validation")).bounds();
            assert!(warning.size.width < ink_width);
            assert!(warning.size.width <= w.viewport_size().width / 2.);
            assert_eq!(
                w.find(email_id("validation-main")).label(),
                Some("Please enter an email address.")
            );
            assert!(w.try_find(email_id("validation-sub")).is_none());
            assert!(!cell.read(cx).pending());
            w.press("secondary-a", cx);
            w.input("  Review+Tag@Example.INVALID  ", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find(email_id("validation")).is_none());
            assert_eq!(
                w.find(email_id("input-0")).value(),
                Some("Review+Tag@Example.INVALID")
            );
            w.click(email_id("input-1"), cx);
            w.input("  Mail reference  ", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click("board-search-input", cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Email(Some(EmailValue::new(
                    "Review+Tag@Example.INVALID".into(),
                    Some("  Mail reference  ".into())
                ))))
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn email_label_only_outside_escape_and_paired_clear_follow_the_existing_action_editor(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(email_snapshot(None, None), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            click_link_edit(w, cx);
            w.click(email_id("input-1"), cx);
            w.input("Orphan", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click("board-search-input", cx);
            assert!(cell.read(cx).editing);
            assert_eq!(w.find("board-search-input").focused(), Some(true));
            assert_eq!(
                cell.read(cx).error.as_deref(),
                Some("Enter a destination for this display text.")
            );
            w.press("escape", cx);
            assert!(table.update(cx, |table, cx| table.dismiss_top(w, cx)));
            assert!(cell.read(cx).editing);
            w.click(email_id("input-1"), cx);
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).wanted.is_none());
            table.update(cx, |table, cx| {
                table.accept_columns(
                    email_snapshot(Some("ink@example.invalid"), Some("Label")),
                    w,
                    cx,
                )
            });
            click_link_edit(w, cx);
            w.press("secondary-a", cx);
            w.press("backspace", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.press("enter", cx);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Email(None)));
            let pair: DestinationDraft =
                serde_json::from_str(&cell.read(cx).current_raw(cx)).unwrap();
            assert_eq!(pair.url, "");
            assert_eq!(pair.label, "");
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn email_open_current_context_and_idn_label_projection_preserve_canonical_bytes(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::RefCell, rc::Rc};
        let opened = Rc::new(RefCell::new(Vec::new()));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = email_snapshot(Some("a@xn--bcher-kva.example"), Some("\tMail\t"));
                let opened = opened.clone();
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_external_url_opener(move |url, target| {
                    opened.borrow_mut().push((url.to_owned(), target))
                });
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(email_id("caption"), cx);
            assert_eq!(
                opened.borrow().as_slice(),
                [(
                    "mailto:a%40xn--bcher-kva.example".into(),
                    session::ExternalUrlTarget::CurrentContext
                )]
            );
            w.press("space", cx);
            assert_eq!(opened.borrow().len(), 1);
            w.press("tab", cx);
            assert_eq!(w.find(trigger(ids().1)).focused(), Some(true));
            w.press("enter", cx);
            assert_eq!(
                w.find(email_id("input-0")).value(),
                Some("a@bücher.example")
            );
            let pair: DestinationDraft =
                serde_json::from_str(&cell.read(cx).current_raw(cx)).unwrap();
            assert_eq!(pair.url, "a@xn--bcher-kva.example");
            assert_eq!(pair.label, "\tMail\t");
            w.press("enter", cx);
            assert!(!cell.read(cx).pending());
            assert!(cell.read(cx).wanted.is_none());
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Desktop, false, false, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find(trigger(ids().1)).disabled(), Some(true));
            w.click(email_id("caption"), cx);
            assert_eq!(opened.borrow().len(), 2);
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Desktop, true, false, cx)
            });
            click_link_edit(w, cx);
            w.click(email_id("input-1"), cx);
            w.press("secondary-a", cx);
            w.input("Fresh", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let pair: DestinationDraft =
                serde_json::from_str(&cell.read(cx).current_raw(cx)).unwrap();
            assert_eq!(pair.url, "a@xn--bcher-kva.example");
            assert_eq!(pair.label, "Fresh");
            assert_eq!(
                w.find(email_id("input-0")).value(),
                Some("a@bücher.example")
            );
            w.press("escape", cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn email_pending_failure_and_cold_journal_keep_pair_reason_and_fresh_edit_independent(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(
                    email_snapshot(Some("accepted@example.invalid"), None),
                    w,
                    cx,
                )
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        for (error, reason) in [
            (EditError::EmailFormat, "Enter an email address."),
            (
                EditError::TextLimit,
                "Text cells support up to 100,000 characters.",
            ),
            (
                EditError::LinkFormat,
                "A link needs a URL up to 8,192 characters and an optional label up to 1,000 characters. Unsupported URLs are stored without an Open action.",
            ),
        ] {
            cx.update_window(window, |_, w, cx| {
                click_link_edit(w, cx);
                w.press("secondary-a", cx);
                w.input("submitted@example.invalid", cx);
                w.click(email_id("input-1"), cx);
                w.press("secondary-a", cx);
                w.input("Submitted", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.press("enter", cx);
                let generation = cell.read(cx).intent_generation;
                let raw = cell.read(cx).current_raw(cx);
                let revision = cell.read(cx).baseline;
                if error == EditError::EmailFormat {
                    click_link_edit(w, cx);
                }
                cell.update(cx, |cell, cx| {
                    cell.finish_intent(generation, raw, revision, Err(error), None, w, cx)
                });
                assert_eq!(
                    cell.read(cx)
                        .failed_value
                        .as_ref()
                        .unwrap()
                        .reason
                        .as_deref(),
                    Some(reason)
                );
                if error == EditError::EmailFormat {
                    assert_eq!(
                        w.find(email_id("input-0")).value(),
                        Some("submitted@example.invalid")
                    );
                    w.click(email_id("input-1"), cx);
                    w.press("secondary-a", cx);
                    w.input("Independent fresh", cx);
                } else {
                    assert!(cell.read(cx).unsubmitted.is_none());
                }
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                let stored = cell.read(cx).wanted.clone();
                cell.update(cx, |cell, cx| cell.finish_recovery(Ok(stored), w, cx));
                assert!(!cell.read(cx).editing);
                assert!(cell.read(cx).failed);
                assert!(!cell.read(cx).pending());
                click_link_edit(w, cx);
                assert_eq!(
                    w.find(email_id("input-0")).value(),
                    Some(if error == EditError::EmailFormat {
                        "submitted@example.invalid"
                    } else {
                        "accepted@example.invalid"
                    })
                );
                w.press("escape", cx);
                assert!(cell.read(cx).failed);
                w.click(format!("text-retry-{}-{}", ids().0, ids().1), cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                assert_eq!(
                    cell.read(cx)
                        .failed_value
                        .as_ref()
                        .unwrap()
                        .reason
                        .as_deref(),
                    Some(reason)
                );
                w.render_frame(cx);
                w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
                assert!(cell.read(cx).wanted.is_none());
            })
            .unwrap();
        }
    }
    #[gpui_kit::test]
    fn email_mobile_touch_pan_bounds_idn_and_long_label_use_the_same_editor(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{PlatformInput, TouchEvent, TouchId, TouchPhase, point, px};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(email_snapshot(None, None), w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(-244.), px(0.))),
                cx,
            );
            w.render_frame(cx);
            let bounds = w.find(trigger(ids().1)).bounds();
            let p = point(
                (bounds.left().max(px(220.)) + bounds.right().min(px(359.))) / 2.,
                bounds.center().y,
            );
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(82),
                        phase,
                        position: p,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
                w.render_frame(cx);
            }
            let panel = w.find(email_id("editor")).bounds();
            assert_eq!(panel.size, gpui_kit::size(px(300.), px(171.)));
            assert!(panel.left() >= px(8.) && panel.right() <= px(352.));
            assert_eq!(w.find(email_id("input-0")).focused(), Some(true));
            w.input("a@bücher.example", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let pair: DestinationDraft =
                serde_json::from_str(&cell.read(cx).current_raw(cx)).unwrap();
            assert_eq!(pair.url, "a@xn--bcher-kva.example");
            assert_eq!(
                w.find(email_id("input-0")).value(),
                Some("a@bücher.example")
            );
            w.click(email_id("input-1"), cx);
            w.input(&"x".repeat(1001), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(email_id("input-1")).value().unwrap().len(), 1001);
            w.press("enter", cx);
            assert!(cell.read(cx).pending());
            assert_eq!(
                cell.read(cx).intent_preview.as_ref().unwrap().content(),
                Some("a@xn--bcher-kva.example")
            );
        })
        .unwrap();
    }
    fn link_snapshot(
        url: Option<&str>,
        label: Option<&str>,
    ) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Link;
        read.columns[1].title = "Link".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Link(None);
        }
        read.cells[0].value = CellValue::Link(
            url.map(|url| LinkValue::new(url.to_owned(), label.map(str::to_owned))),
        );
        read
    }
    fn click_link_edit(w: &mut Window, cx: &mut App) {
        w.render_frame(cx);
        let bounds = w.find(trigger(ids().1)).bounds();
        w.click_at(
            trigger(ids().1),
            gpui_kit::point(
                bounds.right().min(w.viewport_size().width) - bounds.left() - gpui_kit::px(8.),
                bounds.size.height / 2.,
            ),
            cx,
        );
    }
    fn link_id(part: &str) -> String {
        format!("link-{part}-{}-{}", ids().0, ids().1)
    }
    #[test]
    fn link_cell_target_uses_ecmascript_trim_and_whatwg_without_changing_raw() {
        let raw = "\u{feff}  www.Example.COM/Path  \u{feff}";
        assert_eq!(
            link_target(raw).as_deref(),
            Some("https://www.example.com/Path")
        );
        assert_eq!(raw, "\u{feff}  www.Example.COM/Path  \u{feff}");
        assert_eq!(
            ecma_trim("\u{0085}https://example.com\u{0085}"),
            "\u{0085}https://example.com\u{0085}"
        );
        assert!(link_target("\u{0085}https://example.com").is_none());
        assert_eq!(
            link_target("mailto:Team@example.com").as_deref(),
            Some("mailto:Team@example.com")
        );
        for raw in [
            "",
            "javascript:alert(1)",
            "ftp://example.invalid/reference",
            "relative/path",
            "data:text/plain,hello",
        ] {
            assert!(link_target(raw).is_none(), "{raw}");
        }
    }
    #[gpui_kit::test]
    fn link_cell_fields_commit_outside_enter_trigger_and_escape_stays_focus_scoped(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(link_snapshot(None, None), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            click_link_edit(w, cx);
            assert_eq!(w.find(link_id("input-0")).focused(), Some(true));
            assert_eq!(
                w.find(link_id("editor")).bounds().size.width,
                gpui_kit::px(300.)
            );
            assert_eq!(
                w.find(link_id("editor")).bounds().top()
                    - w.find(trigger(ids().1)).bounds().bottom(),
                gpui_kit::px(4.)
            );
            for command in ["apply", "clear", "cancel"] {
                assert!(w.try_find(link_id(command)).is_none());
            }
            assert!(cell.read(cx).wanted.is_none());
            w.press("tab", cx);
            assert_eq!(w.find(link_id("input-0")).focused(), Some(false));
            assert_eq!(w.find(link_id("input-1")).focused(), Some(true));
            w.press("shift-tab", cx);
            assert_eq!(w.find(link_id("input-0")).focused(), Some(true));
            assert_eq!(w.find(link_id("input-1")).focused(), Some(false));
            assert!(!cell.read(cx).pending());
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(cell.read(cx).intent_generation, 0);
            w.press("tab", cx);
            w.input("Orphan label", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click("board-search-input", cx);
            assert!(cell.read(cx).editing);
            assert!(!cell.read(cx).pending());
            assert_eq!(
                cell.read(cx).error.as_deref(),
                Some("Enter a destination for this display text.")
            );
            let alert = w.find(link_id("error")).bounds();
            let panel = w.find(link_id("editor")).bounds();
            // GPUI's NoopTextSystem gives every ASCII glyph a 0.6em advance,
            // so this paragraph wraps to two 17px lines in the headless frame.
            // The live proportional-font target is one line and 224px total.
            assert_eq!(alert.size.width, gpui_kit::px(270.));
            assert_eq!(alert.size.height, gpui_kit::px(34.));
            assert_eq!(
                alert.top() - w.find(link_id("input-1")).bounds().bottom(),
                // Label bottom padding6 + outer gap8 + paragraph margin14.
                gpui_kit::px(28.)
            );
            assert_eq!(panel.bottom() - alert.bottom(), gpui_kit::px(29.));
            assert_eq!(panel.size.height, gpui_kit::px(241.));
            assert_eq!(w.find("board-search-input").focused(), Some(true));
            w.press("escape", cx);
            assert!(table.update(cx, |table, cx| table.dismiss_top(w, cx)));
            assert!(cell.read(cx).editing);
            w.click(link_id("input-1"), cx);
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).wanted.is_none());
            click_link_edit(w, cx);
            w.input("  www.Example.COM/Path  ", cx);
            w.click(link_id("input-1"), cx);
            w.input("  Reference  ", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click("board-search-input", cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Link(Some(LinkValue::new(
                    "  www.Example.COM/Path  ".into(),
                    Some("  Reference  ".into())
                ))))
            );
            let generation = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    serde_json::to_string(&DestinationDraft {
                        url: "  www.Example.COM/Path  ".into(),
                        label: "  Reference  ".into(),
                    })
                    .unwrap(),
                    1,
                    Ok(TypedCell {
                        column_id: cell.column,
                        item_id: cell.item,
                        revision: 2,
                        value: CellValue::Link(Some(LinkValue::new(
                            "  www.Example.COM/Path  ".into(),
                            Some("  Reference  ".into()),
                        ))),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            click_link_edit(w, cx);
            assert_eq!(
                w.find(link_id("input-0")).value(),
                Some("  www.Example.COM/Path  ")
            );
            assert_eq!(w.find(link_id("input-1")).value(), Some("  Reference  "));
            click_link_edit(w, cx);
            assert!(!cell.read(cx).editing);
            assert!(!cell.read(cx).pending());
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn link_cell_canonical_pair_preserves_tabs_and_clears_a_pending_destination(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(
                    link_snapshot(Some("\twww.Example.COM/Path\t"), Some("\tLabel\t")),
                    w,
                    cx,
                )
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            click_link_edit(w, cx);
            assert_eq!(
                w.find(link_id("input-0")).value(),
                Some("www.Example.COM/Path")
            );
            let pair: DestinationDraft =
                serde_json::from_str(&cell.read(cx).current_raw(cx)).unwrap();
            assert_eq!(pair.url, "\twww.Example.COM/Path\t");
            assert_eq!(pair.label, "\tLabel\t");
            w.press("enter", cx);
            assert!(!cell.read(cx).pending());
            assert!(cell.read(cx).wanted.is_none());
            click_link_edit(w, cx);
            w.click(link_id("input-1"), cx);
            w.press("secondary-a", cx);
            w.input("New label", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let pair: DestinationDraft =
                serde_json::from_str(&cell.read(cx).current_raw(cx)).unwrap();
            assert_eq!(pair.url, "\twww.Example.COM/Path\t");
            assert_eq!(pair.label, "New label");
            w.press("enter", cx);
            assert!(cell.read(cx).pending());
            let generation = cell.read(cx).intent_generation;
            let raw = serde_json::to_string(&DestinationDraft {
                url: "\twww.Example.COM/Path\t".into(),
                label: "New label".into(),
            })
            .unwrap();
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    raw,
                    1,
                    Ok(TypedCell {
                        column_id: cell.column,
                        item_id: cell.item,
                        revision: 2,
                        value: CellValue::Link(Some(LinkValue::new(
                            "\twww.Example.COM/Path\t".into(),
                            Some("New label".into()),
                        ))),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            cell.update(cx, |cell, cx| {
                cell.sync(
                    &TypedCell {
                        column_id: cell.column,
                        item_id: cell.item,
                        revision: 3,
                        value: CellValue::Link(None),
                    },
                    "Link",
                    "Ink",
                    &[],
                    cx,
                )
            });
            click_link_edit(w, cx);
            w.input("https://pending.example", cx);
            w.click(link_id("input-1"), cx);
            w.input("Pending label", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.press("enter", cx);
            assert!(cell.read(cx).pending());
            click_link_edit(w, cx);
            w.click(link_id("input-0"), cx);
            w.press("secondary-a", cx);
            w.press("backspace", cx);
        })
        .unwrap();
        // Flush the real input Change effects without polling the pending HTTP
        // tasks: the second explicit intent must join the same FIFO lane.
        cx.update_window(window, |_, w, cx| {
            w.press("enter", cx);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Link(None)));
            assert_eq!(cell.read(cx).intent_requests.len(), 2);
            let generation = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation - 1,
                    String::new(),
                    3,
                    Err(EditError::Transport),
                    None,
                    w,
                    cx,
                );
                assert!(!cell.failed);
                cell.finish_intent(
                    generation,
                    serde_json::to_string(&DestinationDraft::default()).unwrap(),
                    3,
                    Ok(TypedCell {
                        column_id: cell.column,
                        item_id: cell.item,
                        revision: 5,
                        value: CellValue::Link(None),
                    }),
                    None,
                    w,
                    cx,
                );
            });
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn link_cell_open_is_separate_from_edit_and_readonly_space_does_not_navigate(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::RefCell, rc::Rc};
        let opened = Rc::new(RefCell::new(Vec::<String>::new()));
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = link_snapshot(Some("  www.Example.COM/Path  "), Some("  Reference  "));
                let opened = opened.clone();
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_external_url_opener(move |url, target| {
                    assert_eq!(target, session::ExternalUrlTarget::NewWindow);
                    opened.borrow_mut().push(url.to_owned())
                });
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(link_id("caption"), cx);
            assert_eq!(opened.borrow().as_slice(), ["https://www.example.com/Path"]);
            assert!(!cell.read(cx).editing);
            w.press("space", cx);
            assert_eq!(opened.borrow().len(), 1);
            w.press("enter", cx);
            assert_eq!(opened.borrow().len(), 2);
            w.press("tab", cx);
            assert_eq!(w.find(trigger(ids().1)).focused(), Some(true));
            w.press("enter", cx);
            assert!(cell.read(cx).editing);
            w.press("escape", cx);
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Desktop, false, false, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find(trigger(ids().1)).disabled(), Some(true));
            w.click(link_id("caption"), cx);
            assert_eq!(opened.borrow().len(), 3);
            assert!(!cell.read(cx).editing);
            table.update(cx, |table, cx| {
                table.accept_columns(
                    link_snapshot(Some("ftp://example.invalid/reference"), None),
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert!(w.try_find(link_id("caption")).is_none());
            assert!(link_target(cell.read(cx).accepted_text()).is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn link_cell_failed_pair_cold_recovery_and_fresh_pair_remain_independent(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(link_snapshot(None, None), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            click_link_edit(w, cx);
            w.input("https://failed.example", cx);
            w.click(link_id("input-1"), cx);
            w.input("Failed label", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.press("enter", cx);
            let generation = cell.read(cx).intent_generation;
            let raw = serde_json::to_string(&DestinationDraft {
                url: "https://failed.example".into(),
                label: "Failed label".into(),
            })
            .unwrap();
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    raw.clone(),
                    1,
                    Err(EditError::Transport),
                    None,
                    w,
                    cx,
                )
            });
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).failed);
            let stored = cell.read(cx).wanted.clone();
            let saved: Draft = serde_json::from_str(stored.as_deref().unwrap()).unwrap();
            assert_eq!(saved.kind, Some(ColumnKind::Link));
            assert_eq!(saved.value, raw);
            assert!(saved.failed);
            assert_eq!(
                saved.reason.as_deref(),
                Some("The server could not be reached. Retry when the connection is restored.")
            );
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(stored), w, cx));
            assert!(!cell.read(cx).editing);
            assert!(!cell.read(cx).pending());
            click_link_edit(w, cx);
            assert_eq!(w.find(link_id("input-0")).value(), Some(""));
            assert_eq!(w.find(link_id("input-1")).value(), Some(""));
            w.input("https://fresh.example", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let stored = cell.read(cx).wanted.clone();
            let saved: Draft = serde_json::from_str(stored.as_deref().unwrap()).unwrap();
            let fresh: DestinationDraft = serde_json::from_str(&saved.value).unwrap();
            assert_eq!(fresh.url, "https://fresh.example");
            assert!(!saved.failed);
            let failed: DestinationDraft =
                serde_json::from_str(&saved.previous_failure.as_ref().unwrap().value).unwrap();
            assert_eq!(failed.url, "https://failed.example");
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(stored), w, cx));
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).failed);
            w.render_frame(cx);
            click_link_edit(w, cx);
            assert_eq!(
                w.find(link_id("input-0")).value(),
                Some("https://fresh.example")
            );
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).failed);
            w.click(format!("text-retry-{}-{}", ids().0, ids().1), cx);
            assert!(cell.read(cx).reading);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).pending());
            let saved: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            assert_eq!(
                saved.reason.as_deref(),
                Some("The server could not be reached. Retry when the connection is restored.")
            );
            w.render_frame(cx);
            w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn link_cell_pending_reopen_preserves_visible_pair_on_failure_and_different_effective_ack(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(
                    link_snapshot(Some("https://accepted.example"), Some("Accepted")),
                    w,
                    cx,
                )
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            click_link_edit(w, cx);
            w.press("secondary-a", cx);
            w.input("https://submitted.example", cx);
            w.click(link_id("input-1"), cx);
            w.press("secondary-a", cx);
            w.input("Submitted", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.press("enter", cx);
            assert!(cell.read(cx).pending());
            click_link_edit(w, cx);
            assert!(cell.read(cx).editing);
            assert_eq!(
                w.find(link_id("input-0")).value(),
                Some("https://submitted.example")
            );
            let generation = cell.read(cx).intent_generation;
            let raw = cell.read(cx).current_raw(cx);
            let revision = cell.read(cx).baseline;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    raw,
                    revision,
                    Err(EditError::Transport),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(link_id("input-0")).value(),
                Some("https://submitted.example")
            );
            let pair: DestinationDraft =
                serde_json::from_str(&cell.read(cx).current_raw(cx)).unwrap();
            assert_eq!(
                pair.url, "https://submitted.example",
                "an open pair must agree with its visible URL after failure"
            );
            assert_eq!(pair.label, "Submitted");
            w.click(link_id("input-1"), cx);
            w.press("secondary-a", cx);
            w.input("Fresh label", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            let pair: DestinationDraft = serde_json::from_str(&journal.value).unwrap();
            assert_eq!(pair.url, "https://submitted.example");
            assert_eq!(pair.label, "Fresh label");
            let failure: DestinationDraft =
                serde_json::from_str(&journal.previous_failure.as_ref().unwrap().value).unwrap();
            assert_eq!(failure.url, "https://submitted.example");
            assert_eq!(failure.label, "Submitted");
            assert_eq!(
                w.find(link_id("input-0")).value(),
                Some("https://submitted.example")
            );
            assert!(cell.read(cx).failed);
            w.press("escape", cx);
            w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();

        // Cover both a different final ACK and a newer authoritative read
        // winning over a stale ACK that still contains the submitted pair.
        for newer_read in [false, true] {
            cx.update_window(window, |_, w, cx| {
                cell.update(cx, |cell, cx| {
                    cell.sync(
                        &TypedCell {
                            column_id: cell.column,
                            item_id: cell.item,
                            revision: if newer_read { 6 } else { 3 },
                            value: CellValue::Link(Some(LinkValue::new(
                                "https://accepted.example".into(),
                                Some("Accepted".into()),
                            ))),
                        },
                        "Link",
                        "Ink",
                        &[],
                        cx,
                    )
                });
                click_link_edit(w, cx);
                w.press("secondary-a", cx);
                w.input("https://submitted.example", cx);
                w.click(link_id("input-1"), cx);
                w.press("secondary-a", cx);
                w.input("Submitted", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.press("enter", cx);
                click_link_edit(w, cx);
                let generation = cell.read(cx).intent_generation;
                let raw = cell.read(cx).current_raw(cx);
                let revision = cell.read(cx).baseline;
                cell.update(cx, |cell, cx| {
                    if newer_read {
                        cell.sync(
                            &TypedCell {
                                column_id: cell.column,
                                item_id: cell.item,
                                revision: 8,
                                value: CellValue::Link(Some(LinkValue::new(
                                    "https://final.example".into(),
                                    Some("Final".into()),
                                ))),
                            },
                            "Link",
                            "Ink",
                            &[],
                            cx,
                        );
                    }
                    cell.finish_intent(
                        generation,
                        raw,
                        revision,
                        Ok(TypedCell {
                            column_id: cell.column,
                            item_id: cell.item,
                            revision: if newer_read { 7 } else { 4 },
                            value: CellValue::Link(Some(LinkValue::new(
                                if newer_read {
                                    "https://submitted.example"
                                } else {
                                    "https://final.example"
                                }
                                .into(),
                                Some(if newer_read { "Submitted" } else { "Final" }.into()),
                            ))),
                        }),
                        None,
                        w,
                        cx,
                    );
                });
                w.render_frame(cx);
                assert_eq!(cell.read(cx).accepted_text(), "https://final.example");
                assert_eq!(
                    w.find(link_id("input-0")).value(),
                    Some("https://submitted.example")
                );
                let pair: DestinationDraft =
                    serde_json::from_str(&cell.read(cx).current_raw(cx)).unwrap();
                assert_eq!(pair.url, "https://submitted.example");
                w.click(link_id("input-1"), cx);
                w.press("secondary-a", cx);
                w.input("Fresh label", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                let journal: Draft =
                    serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
                let pair: DestinationDraft = serde_json::from_str(&journal.value).unwrap();
                assert_eq!(pair.url, "https://submitted.example");
                assert_eq!(pair.label, "Fresh label");
                assert!(journal.previous_failure.is_none());
                assert!(!cell.read(cx).failed);
                assert_eq!(
                    w.find(link_id("input-0")).value(),
                    Some("https://submitted.example")
                );
                w.press("escape", cx);
                click_link_edit(w, cx);
                assert_eq!(
                    w.find(link_id("input-0")).value(),
                    Some("https://final.example")
                );
                w.press("enter", cx);
                assert!(cell.read(cx).wanted.is_none());
                assert!(!cell.read(cx).pending());
            })
            .unwrap();
        }
    }
    #[gpui_kit::test]
    fn link_cell_mobile_touch_pan_zoom_and_stale_outside_keep_one_pair_owner(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{PlatformInput, TouchEvent, TouchId, TouchPhase, point, px};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(link_snapshot(None, None), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(-244.), px(0.))),
                cx,
            );
            w.render_frame(cx);
            let b = w.find(trigger(ids().1)).bounds();
            let p = point(
                (b.left().max(px(220.)) + b.right().min(px(359.))) / 2.,
                b.center().y,
            );
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(75),
                        phase,
                        position: p,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
                w.render_frame(cx);
            }
            assert!(cell.read(cx).editing);
            assert_eq!(w.find(link_id("input-0")).focused(), Some(true));
            let panel = w.find(link_id("editor")).bounds();
            assert_eq!(panel.size.width, px(300.));
            assert_eq!(panel.size.height, px(171.));
            assert_eq!(
                panel.top() - w.find(trigger(ids().1)).bounds().bottom(),
                px(4.)
            );
            assert!(panel.left() >= px(8.) && panel.right() <= px(352.));
            assert_eq!(w.find(link_id("input-0")).bounds().size.height, px(21.));
            let old = cell.read(cx).link_visit;
            w.press("escape", cx);
            click_link_edit(w, cx);
            cell.update(cx, |cell, cx| {
                cell.destination_outside(old, point(px(0.), px(0.)), w, cx)
            });
            assert!(cell.read(cx).editing);
            w.input("https://mobile.example", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| gpui_kit::component::Theme::update(cx, |theme| theme.font_size = px(20.)));
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let panel = w.find(link_id("editor")).bounds();
            assert!(panel.left() >= px(8.) && panel.right() <= px(352.));
            assert_eq!(panel.size.width, px(344.));
            let p = point(px(4.), w.viewport_size().height - px(4.));
            assert!(!panel.contains(&p));
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(76),
                        phase,
                        position: p,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
                w.render_frame(cx);
            }
            assert!(!cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Link(Some(LinkValue::new(
                    "https://mobile.example".into(),
                    None
                ))))
            );
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Mobile, false, false, cx)
            });
            w.render_frame(cx);
            click_link_edit(w, cx);
            assert!(!cell.read(cx).editing);
        })
        .unwrap();
        cx.update(|cx| gpui_kit::component::Theme::update(cx, |theme| theme.font_size = px(16.)));
    }
    fn color_id(part: &str) -> String {
        format!("color-{part}-{}-{}", ids().0, ids().1)
    }
    fn color_choice(hex: &str) -> String {
        format!("color-choice-{}-{}-{hex}", ids().0, ids().1)
    }
    #[gpui_kit::test]
    fn color_picker_failed_apply_cold_reason_retry_and_independent_fresh_draft_share_one_journal(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(color_snapshot(None), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let stored = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(trigger(ids().1), cx);
                w.click(color_id("input"), cx);
                w.click(color_choice("ff0000"), cx);
                w.click(color_id("picker-set"), cx);
                w.click(color_id("apply"), cx);
                let generation = cell.read(cx).intent_generation;
                cell.update(cx, |cell, cx| {
                    cell.finish_intent(
                        generation,
                        "#ff0000".into(),
                        1,
                        Err(EditError::InvalidDraft),
                        None,
                        w,
                        cx,
                    )
                });
                assert!(cell.read(cx).unsubmitted.is_none());
                assert_eq!(
                    cell.read(cx)
                        .failed_value
                        .as_ref()
                        .unwrap()
                        .reason
                        .as_deref(),
                    Some("Choose a six-digit hex color.")
                );
                w.click(trigger(ids().1), cx);
                assert!(cell.read(cx).current_raw(cx).is_empty());
                w.click(color_id("cancel"), cx);
                cell.read(cx).wanted.clone().unwrap()
            })
            .unwrap();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.columns.text.remove(&ids());
                table.accept_columns(color_snapshot(None), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(stored.clone())), w, cx)
            });
            w.render_frame(cx);
            assert!(!cell.read(cx).editing);
            assert!(!cell.read(cx).pending());
            assert_eq!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .unwrap()
                    .reason
                    .as_deref(),
                Some("Choose a six-digit hex color.")
            );
            w.click(trigger(ids().1), cx);
            w.click(color_id("input"), cx);
            w.click(color_choice("00ffff"), cx);
            w.click(color_id("picker-set"), cx);
            w.press("escape", cx);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            assert_eq!(journal.kind, Some(ColumnKind::ColorPicker));
            assert_eq!(journal.value, "#00ffff");
            assert_eq!(journal.previous_failure.unwrap().value, "#ff0000");
            w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
            assert!(!cell.read(cx).failed);
            assert_eq!(cell.read(cx).unsubmitted.as_ref().unwrap().value, "#00ffff");
            w.click(trigger(ids().1), cx);
            w.click(color_id("cancel"), cx);
            assert!(cell.read(cx).wanted.is_none());
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(stored.clone())), w, cx)
            });
            w.render_frame(cx);
            w.click(format!("text-retry-{}-{}", ids().0, ids().1), cx);
            assert!(cell.read(cx).reading);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            assert!(cell.read(cx).failed);
            assert_eq!(
                cell.read(cx).failed_value.as_ref().unwrap().value,
                "#ff0000"
            );
            assert!(!cell.read(cx).pending());
            assert_eq!(cell.read(cx).accepted_text(), "");
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn color_picker_screen_request_starts_on_click_cancels_with_visit_and_ignores_none(
        cx: &mut TestAppContext,
    ) {
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
        };
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let calls = Rc::new(Cell::new(0));
        let replies = Rc::new(RefCell::new(Vec::new()));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = color_snapshot(Some("#AbCdEf"));
                let calls = calls.clone();
                let replies = replies.clone();
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_screen_color_picker(move || {
                    calls.set(calls.get() + 1);
                    let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
                    replies.borrow_mut().push(tx);
                    Box::pin(async move { rx.await.ok().flatten() })
                });
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(color_id("input"), cx);
            w.click(color_id("eye"), cx);
            assert_eq!(calls.get(), 1);
            assert_eq!(w.find(color_id("eye")).disabled(), Some(true));
            w.click(color_id("eye"), cx);
            assert_eq!(calls.get(), 1);
            assert!(
                cell.read(cx)
                    .color_picker
                    .as_ref()
                    .unwrap()
                    .screen_pick
                    .is_some()
            );
            w.press("enter", cx);
            assert!(cell.read(cx).color_picker.is_none());
            w.click(color_id("input"), cx);
            w.click(color_id("eye"), cx);
            assert_eq!(calls.get(), 2);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            replies
                .borrow_mut()
                .remove(0)
                .send(Some("#ff0000".into()))
                .is_err()
        );
        replies.borrow_mut().remove(0).send(None).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(cell.read(cx).current_raw(cx), "#AbCdEf");
            w.render_frame(cx);
            w.click(color_id("eye"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        replies
            .borrow_mut()
            .remove(0)
            .send(Some("#123456".into()))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(cell.read(cx).current_raw(cx), "#123456");
            assert!(!cell.read(cx).saving);
            w.render_frame(cx);
            w.click(color_id("eye"), cx);
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Desktop, false, false, cx)
            });
            assert!(cell.read(cx).color_picker.is_none());
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            replies
                .borrow_mut()
                .remove(0)
                .send(Some("#00ff00".into()))
                .is_err()
        );
    }
    #[gpui_kit::test]
    fn color_picker_mobile_touch_zoom_bounds_stale_callbacks_and_invalid_fallback_preserve_raw(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{PlatformInput, TouchEvent, TouchId, TouchPhase, point, px};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(color_snapshot(None), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(-244.), px(0.))),
                cx,
            );
            w.click(trigger(ids().1), cx);
            w.click(color_id("input"), cx);
            let red = w.find(color_choice("ff0000")).bounds();
            let white = w.find(color_choice("ffffff")).bounds();
            assert_eq!(red.size, gpui_kit::size(px(48.), px(48.)));
            assert_eq!(white.center().y - red.center().y, px(56.));
            assert_eq!(
                w.find(color_choice("00ffff")).bounds().center().x - red.center().x,
                px(67.5)
            );
            for value in ["ff0000", "ffffff"] {
                let ink = w
                    .find(format!("color-ink-{}-{}-{value}", ids().0, ids().1))
                    .bounds();
                assert_eq!(ink.size, gpui_kit::size(px(36.), px(36.)));
                assert_eq!(
                    ink.origin - w.find(color_choice(value)).bounds().origin,
                    point(px(6.), px(6.))
                );
            }
            let switch = w.find(color_id("picker-switch")).bounds();
            let chosen = w.find(color_id("chosen-row")).bounds();
            assert!(
                switch.right() + px(20.) <= chosen.left() + px(0.5),
                "switch={switch:?}, chosen={chosen:?}"
            );
            assert_eq!(
                w.find(color_id("chosen-label")).bounds().size.height,
                px(24.)
            );
            assert_eq!(
                w.find(color_id("preview")).bounds().size,
                gpui_kit::size(px(48.), px(48.))
            );
            assert_eq!(
                w.find(color_id("preview-ink")).bounds().size,
                gpui_kit::size(px(36.), px(36.))
            );
            let old = cell
                .read(cx)
                .color_picker
                .as_ref()
                .unwrap()
                .state
                .entity_id();
            w.click(color_id("picker-set"), cx);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).wanted.is_none());
            cell.update(cx, |cell, _| {
                cell.unsubmitted = Some(RetainedValue {
                    value: "invalid\nretained".into(),
                    revision: 1,
                    reason: None,
                })
            });
            w.render_frame(cx);
            w.click(color_id("input"), cx);
            w.click(color_id("picker-set"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "invalid\nretained");
            w.click(color_id("input"), cx);
            let new = cell
                .read(cx)
                .color_picker
                .as_ref()
                .unwrap()
                .state
                .entity_id();
            cell.update(cx, |cell, cx| {
                cell.choose_color(old, gpui_kit::rgb(0xff0000).into(), w, cx);
                cell.set_color_picker(old, w, cx);
            });
            assert_eq!(
                cell.read(cx)
                    .color_picker
                    .as_ref()
                    .unwrap()
                    .state
                    .entity_id(),
                new
            );
            let p = w.find(color_choice("00ffff")).bounds().center();
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(1),
                        phase,
                        position: p,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
                w.render_frame(cx);
            }
            assert_eq!(w.find(color_id("preview")).label(), Some("#00ffff"));
            w.click(color_id("picker-switch"), cx);
            let switch = w.find(color_id("picker-switch")).bounds();
            let chosen = w.find(color_id("chosen-row")).bounds();
            assert!(
                switch.right() + px(20.) <= chosen.left() + px(0.5),
                "switch={switch:?}, chosen={chosen:?}"
            );
            for part in 0..3 {
                assert_eq!(
                    w.find(format!("color-gradient-{part}-{}-{}", ids().0, ids().1))
                        .bounds()
                        .size
                        .height,
                    px(50.)
                );
                assert_eq!(
                    w.find(format!("color-gradient-ink-{part}-{}-{}", ids().0, ids().1))
                        .bounds()
                        .size
                        .height,
                    px(48.)
                );
            }
            let h = w.find_by_label("Hue").bounds();
            let p = point(h.left() + h.size.width * 0.25, h.center().y);
            for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(2),
                        phase,
                        position: p,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
                w.render_frame(cx);
            }
            assert_eq!(
                cell.read(cx).color_picker.as_ref().unwrap().values(cx)[0],
                90.
            );
            assert_eq!(cell.read(cx).current_raw(cx), "invalid\nretained");
            assert!(!cell.read(cx).saving);
        })
        .unwrap();
        cx.update(|cx| gpui_kit::component::Theme::update(cx, |theme| theme.font_size = px(20.)));
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let panel = w.find(color_id("picker")).bounds();
            assert!(panel.left() >= px(8.) && panel.right() <= px(352.));
            assert!(panel.top() >= px(8.) && panel.bottom() <= px(632.));
            assert!(w.find(color_id("picker-set")).visible());
            assert!(w.find(color_id("picker-cancel")).visible());
            for (part, expected) in [("preview", 60.), ("preview-ink", 45.)] {
                let size = w.find(color_id(part)).bounds().size;
                assert!((size.width - px(expected)).abs() <= px(0.5));
                assert!((size.height - px(expected)).abs() <= px(0.5));
            }
            assert!(
                (w.find(format!("color-gradient-ink-0-{}-{}", ids().0, ids().1))
                    .bounds()
                    .size
                    .height
                    - px(60.))
                .abs()
                    <= px(0.5)
            );
            w.click(color_id("picker-cancel"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "invalid\nretained");
            w.click(color_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn color_picker_desktop_well_manual_formats_and_escape_keep_live_raw_without_saving(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{PlatformInput, TouchEvent, TouchId, TouchPhase, point, px};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(window, gpui_kit::size(px(673.), px(888.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(color_snapshot(Some("#AaBbCc")), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(-244.), px(0.))),
                cx,
            );
            w.click(trigger(ids().1), cx);
            w.click(color_id("input"), cx);
            let panel = w.find(color_id("desktop")).bounds();
            assert!((panel.size.width - px(232.)).abs() <= px(1.));
            assert!((panel.size.height - px(250.)).abs() <= px(1.));
            assert!(panel.left() >= px(8.) && panel.right() <= px(665.));
            assert_eq!(w.find(color_id("well")).focused(), Some(true));
            let well = w.find(color_id("well")).bounds();
            let p = point(
                well.left() + well.size.width * 0.75,
                well.top() + well.size.height * 0.25,
            );
            w.pointer_down(p, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(p, gpui_kit::MouseButton::Left, cx);
            assert_ne!(cell.read(cx).current_raw(cx), "#AaBbCc");
            let touch_start = point(
                well.left() + well.size.width * 0.25,
                well.top() + well.size.height * 0.75,
            );
            for (phase, position) in [
                (TouchPhase::Started, touch_start),
                (TouchPhase::Moved, well.origin - point(px(100.), px(100.))),
                (TouchPhase::Ended, well.origin - point(px(100.), px(100.))),
            ] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(10),
                        phase,
                        position,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
                w.render_frame(cx);
            }
            assert_eq!(cell.read(cx).current_raw(cx), "#ffffff");
            assert!(cell.read(cx).color_picker.as_ref().unwrap().drag.is_none());
            let before = cell.read(cx).current_raw(cx);
            w.press("right", cx);
            assert_ne!(cell.read(cx).current_raw(cx), before);
            assert!(!cell.read(cx).saving);
            assert_eq!(cell.read(cx).accepted_text(), "#AaBbCc");
            w.press("escape", cx);
            assert!(cell.read(cx).color_picker.is_some());
            assert_eq!(cell.read(cx).current_raw(cx), "#aabbcc");
            w.press("escape", cx);
            assert!(cell.read(cx).color_picker.is_none());
            assert!(cell.read(cx).editing);
            w.click(color_id("input"), cx);
            w.click(color_id("format"), cx);
            assert_eq!(cell.read(cx).color_picker.as_ref().unwrap().format, 1);
            w.click(color_id("format"), cx);
            assert_eq!(cell.read(cx).color_picker.as_ref().unwrap().format, 2);
            w.click(format!("color-manual-0-{}-{}", ids().0, ids().1), cx);
            w.press("ctrl-a", cx);
            w.input("ff", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(cell.read(cx).current_raw(cx), "#0000ff");
            w.press("ctrl-a", cx);
            w.input("ZZ", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(cell.read(cx).current_raw(cx), "#0000ff");
            w.press("tab", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("color-manual-0-{}-{}", ids().0, ids().1))
                    .value(),
                Some("#0000FF")
            );
            assert_eq!(w.find(color_id("format")).focused(), Some(true));
            w.press("up", cx);
            assert_eq!(cell.read(cx).color_picker.as_ref().unwrap().format, 1);
            w.click(format!("color-manual-2-{}-{}", ids().0, ids().1), cx);
            w.press("ctrl-a", cx);
            w.input("0%", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(cell.read(cx).current_raw(cx), "#000000");
            assert!((cell.read(cx).color_picker.as_ref().unwrap().hsv[0] - 240.).abs() < 0.001);
            w.press("enter", cx);
            assert!(cell.read(cx).color_picker.is_none());
            assert!(!cell.read(cx).saving);
            w.click(color_id("cancel"), cx);
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn color_picker_empty_apply_black_clear_and_readonly_keep_explicit_typed_intents(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(color_snapshot(None), w, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(color_id("input")).description(), Some("#000000"));
            assert_eq!(w.find(color_id("input")).focused(), Some(true));
            assert!(cell.read(cx).current_raw(cx).is_empty());
            assert!(cell.read(cx).wanted.is_none());
            w.click(color_id("apply"), cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::ColorPicker(Some("#000000".into())))
            );
            let first = cell.read(cx).intent_generation;
            w.click(trigger(ids().1), cx);
            w.click(color_id("clear"), cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::ColorPicker(None))
            );
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    first,
                    "#000000".into(),
                    1,
                    Ok(TypedCell {
                        column_id: cell.column,
                        item_id: cell.item,
                        revision: 2,
                        value: CellValue::ColorPicker(Some("#000000".into())),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::ColorPicker(None))
            );
            let last = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    last,
                    String::new(),
                    1,
                    Ok(TypedCell {
                        column_id: cell.column,
                        item_id: cell.item,
                        revision: 3,
                        value: CellValue::ColorPicker(None),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            assert!(cell.read(cx).wanted.is_none());
            w.click(trigger(ids().1), cx);
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Desktop, false, false, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find(color_id("input")).disabled(), Some(true));
            assert_eq!(w.find(color_id("apply")).disabled(), Some(true));
            assert_eq!(w.find(color_id("clear")).disabled(), Some(true));
            w.click(color_id("input"), cx);
            assert!(cell.read(cx).color_picker.is_none());
            w.click(color_id("cancel"), cx);
            assert!(cell.read(cx).unsubmitted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn color_picker_mobile_suggestions_stage_set_cancel_outside_and_case_without_saving(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let read = color_snapshot(Some("#AaBbCc"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(color_id("input"), cx);
            assert!(w.find(color_id("picker")).visible());
            assert_eq!(w.find(color_id("picker-switch")).label(), Some("Custom"));
            w.click(color_id("picker-set"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "#AaBbCc");
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).wanted.is_none());
            w.click(color_id("input"), cx);
            assert!(cell.read(cx).color_picker.is_some(), "first open");
            w.click(color_choice("00ffff"), cx);
            assert_eq!(w.find(color_id("preview")).label(), Some("#00ffff"));
            assert_eq!(cell.read(cx).current_raw(cx), "#AaBbCc");
            assert!(cell.read(cx).wanted.is_none());
            w.click(color_id("picker-cancel"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "#AaBbCc");
            w.click(color_id("input"), cx);
            assert!(cell.read(cx).color_picker.is_some(), "second open");
            assert_eq!(w.find(color_id("preview")).label(), Some("#aabbcc"));
            w.click(color_choice("ff0000"), cx);
            let outside = gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.));
            w.pointer_down(outside, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(outside, gpui_kit::MouseButton::Left, cx);
            assert!(cell.read(cx).editing);
            assert!(cell.read(cx).color_picker.is_none());
            assert_eq!(cell.read(cx).current_raw(cx), "#ff0000");
            w.click(color_id("input"), cx);
            assert!(cell.read(cx).color_picker.is_some(), "after outside reopen");
            w.click(color_choice("00ffff"), cx);
            w.click(color_id("picker-set"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "#00ffff");
            assert!(cell.read(cx).color_focus.is_focused(w));
            assert_eq!(writes.get(), 0);
            let outside = gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.));
            w.pointer_down(outside, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(outside, gpui_kit::MouseButton::Left, cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(cell.read(cx).accepted_text(), "#AaBbCc");
            w.click(trigger(ids().1), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "#00ffff");
            w.press("escape", cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "#00ffff");
            w.click(color_id("cancel"), cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "#AaBbCc");
            assert_eq!(writes.get(), 0);
            w.click(color_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn color_picker_mobile_hsv_keeps_black_channels_and_quantizes_all_bars_on_first_edit(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(color_snapshot(None), w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(color_id("input"), cx);
            w.click(color_id("picker-switch"), cx);
            let slider = w.find_by_label("Hue").bounds();
            let middle = slider.center();
            w.pointer_down(middle, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(middle, gpui_kit::MouseButton::Left, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let slider = w.find_by_label("Hue").bounds();
            assert_eq!(w.find(color_id("preview")).label(), Some("#000000"));
            assert!(
                (cell.read(cx).color_picker.as_ref().unwrap().values(cx)[0] - 180.).abs() <= 1.,
                "bounds={slider:?}, values={:?}",
                cell.read(cx).color_picker.as_ref().unwrap().values(cx)
            );
            let value = w.find_by_label("Value").bounds();
            let body = w.find(color_id("picker-body")).bounds();
            assert!(
                value.center().y <= body.bottom(),
                "Value {value:?}, body {body:?}, panel {:?}",
                w.find(color_id("picker")).bounds()
            );
            let right = gpui_kit::point(value.right() - gpui_kit::px(0.1), value.center().y);
            w.pointer_down(right, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(right, gpui_kit::MouseButton::Left, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let value = w.find_by_label("Value").bounds();
            let body = w.find(color_id("picker-body")).bounds();
            assert_eq!(
                w.find(color_id("preview")).label(),
                Some("#ffffff"),
                "Value {value:?}, body {body:?}, progress {:?}",
                cell.read(cx).color_picker.as_ref().unwrap().values(cx)
            );
            let sat = w.find_by_label("Saturation").bounds();
            let right = gpui_kit::point(sat.right() - gpui_kit::px(0.1), sat.center().y);
            w.pointer_down(right, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(right, gpui_kit::MouseButton::Left, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(color_id("preview")).label(), Some("#00ffff"));
            assert!(cell.read(cx).current_raw(cx).is_empty());
            assert!(cell.read(cx).wanted.is_none());
            w.click(color_id("picker-switch"), cx);
            w.click(color_id("picker-switch"), cx);
            assert_eq!(w.find(color_id("preview")).label(), Some("#00ffff"));
            w.click(color_id("picker-set"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "#00ffff");
            w.click(color_id("cancel"), cx);
            table.update(cx, |table, cx| {
                table.accept_columns(color_snapshot(Some("#123456")), w, cx)
            });
            w.click(trigger(ids().1), cx);
            w.click(color_id("input"), cx);
            w.click(color_id("picker-switch"), cx);
            let before = cell.read(cx).color_picker.as_ref().unwrap().values(cx);
            assert_eq!(before, [210., 79., 34.]);
            assert_eq!(w.find(color_id("preview")).label(), Some("#123456"));
            // Keyboard operates on the public slider after a pointer focus.
            let hue = w.find_by_label("Hue").bounds();
            let point =
                gpui_kit::point(hue.left() + hue.size.width * (100. / 360.), hue.center().y);
            w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let after = cell.read(cx).color_picker.as_ref().unwrap().values(cx);
            assert_eq!(after, [100., 79., 34.]);
            assert_eq!(w.find(color_id("preview")).label(), Some("#295712"));
            w.click(color_id("picker-cancel"), cx);
            assert_eq!(cell.read(cx).current_raw(cx), "#123456");
            w.click(color_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn rating_buttons_select_clear_scaled_values_and_tab_space_enter_without_an_editor(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(rating_snapshot(Some("3.000")), w, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(rating_id(3)).label(), Some("Clear rating"));
            assert_eq!(w.find(rating_id(1)).label(), Some("1 star"));
            assert_eq!(w.find(rating_id(3)).role(), Some(Role::Button));
            assert_eq!(w.find(rating_id(3)).checked(), Some(true));
            assert_eq!(w.find(rating_id(1)).checked(), Some(false));
            w.click(rating_id(1), cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Rating(Some("1".into())))
            );
            assert_eq!(w.find(rating_id(1)).label(), Some("Clear rating"));
            assert_eq!(w.find(rating_id(1)).focused(), Some(true));
            w.click(rating_id(1), cx);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Rating(None)));
            for stars in 1..=5 {
                assert_eq!(w.find(rating_id(stars)).checked(), Some(false));
            }
            assert_eq!(cell.read(cx).rating_hover, 1);
            w.pointer_move(
                gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)),
                None,
                cx,
            );
            assert_eq!(cell.read(cx).rating_hover, 0);
            w.click(rating_id(3), cx);
            w.press("tab", cx);
            assert_eq!(w.find(rating_id(4)).focused(), Some(true));
            w.press("space", cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Rating(Some("4".into())))
            );
            w.press("space", cx);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Rating(None)));
            w.press("enter", cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Rating(Some("4".into())))
            );
            let generation = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Desktop, false, false, cx)
            });
            w.render_frame(cx);
            for stars in 1..=5 {
                assert_eq!(w.find(rating_id(stars)).disabled(), Some(true));
            }
            w.click(rating_id(2), cx);
            w.press("space", cx);
            assert_eq!(cell.read(cx).intent_generation, generation);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).wanted.is_none());
            assert!(!cell.read(cx).editing);
            assert!(w.try_find(input(ids().1)).is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn rating_pending_choices_keep_latest_preview_failure_reason_and_final_automation_value(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(rating_snapshot(None), w, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(rating_id(2), cx);
            let first = cell.read(cx).intent_generation;
            w.click(rating_id(5), cx);
            cell.update(cx, |cell, cx| {
                cell.finish_intent(first, "2".into(), 1, Err(EditError::Transport), None, w, cx)
            });
            w.render_frame(cx);
            assert!(!cell.read(cx).failed);
            assert_eq!(w.find(rating_id(5)).label(), Some("Clear rating"));
            assert_ne!(w.find(rating_id(5)).disabled(), Some(true));
            assert!(table.read(cx).is_busy(cx));
            w.click(rating_id(5), cx);
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    first + 1,
                    "5".into(),
                    1,
                    Ok(TypedCell {
                        column_id: cell.column,
                        item_id: cell.item,
                        revision: 2,
                        value: CellValue::Rating(Some("5".into())),
                    }),
                    None,
                    w,
                    cx,
                );
            });
            w.render_frame(cx);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Rating(None)));
            assert_eq!(cell.read(cx).intent_requests.len(), 1);
            assert_ne!(w.find(rating_id(3)).disabled(), Some(true));
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    first + 2,
                    String::new(),
                    1,
                    Err(EditError::InvalidDraft),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).pending());
            assert_eq!(w.find(rating_id(5)).label(), Some("Clear rating"));
            let saved = cell.read(cx).wanted.clone().unwrap();
            let journal: Draft = serde_json::from_str(&saved).unwrap();
            assert_eq!(journal.kind, Some(ColumnKind::Rating));
            assert!(journal.failed && journal.value.is_empty());
            assert_eq!(
                journal.reason.as_deref(),
                Some("Choose one to five stars, or clear the rating.")
            );
            assert!(journal.previous_failure.is_none());
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(saved.clone())), w, cx)
            });
            assert_eq!(cell.read(cx).wanted.as_deref(), Some(saved.as_str()));
            assert_eq!(
                cell.read(cx).failed_value.as_ref().unwrap().reason,
                journal.reason
            );
            w.click(rating_id(3), cx);
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).wanted.is_none());
            let generation = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    "3".into(),
                    2,
                    Ok(TypedCell {
                        column_id: cell.column,
                        item_id: cell.item,
                        revision: 3,
                        value: CellValue::Rating(Some("4.00".into())),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(w.find(rating_id(4)).label(), Some("Clear rating"));
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn rating_pointer_focus_blurs_another_text_editor_into_its_existing_save_lane(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let rating_column = Uuid::from_u128(502);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut read = crate::groups::columns::tests::snapshot(160);
                let mut column = read.columns[1].clone();
                column.id = rating_column;
                column.kind = ColumnKind::Rating;
                column.title = "Rating".into();
                column.position = 2;
                read.columns.push(column);
                for item in [59, 61] {
                    read.cells.push(TypedCell {
                        column_id: rating_column,
                        item_id: Uuid::from_u128(item),
                        revision: 1,
                        value: CellValue::Rating(None),
                    });
                }
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let text = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let rating = cx.update(|cx| table.read(cx).columns.text[&(rating_column, ids().1)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.input("Independent text", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let star = format!("cell-rating-{}-{rating_column}-3", ids().1);
            w.click(star.clone(), cx);
            assert_eq!(w.find(star).focused(), Some(true));
            assert!(rating.read(cx).pending());
            assert_eq!(
                rating.read(cx).intent_preview,
                Some(CellValue::Rating(Some("3".into())))
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(!text.read(cx).editing);
            assert_eq!(
                text.read(cx).failed_value.as_ref().unwrap().value,
                "Independent text"
            );
            assert!(rating.read(cx).unsubmitted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn rating_panned_mobile_touch_and_narrow_desktop_keep_five_compact_controls_reachable(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{PlatformInput, TouchEvent, TouchId, TouchPhase, point, px};
        for (width, presentation) in [
            (360., UiPresentation::Mobile),
            (673., UiPresentation::Desktop),
        ] {
            let (window, table) = crate::groups::columns::tests::visit(cx);
            cx.simulate_window_resize(window, gpui_kit::size(px(width), px(888.)));
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(presentation, cx);
                    table.accept_columns(rating_snapshot(None), w, cx);
                });
            })
            .unwrap();
            cx.run_until_parked();
            let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(point(px(-1000.), px(0.))),
                    cx,
                );
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(point(px(75.), px(0.))),
                    cx,
                );
                let frozen = w.find(format!("name-cell-{}", ids().1)).bounds();
                let mut previous = None::<gpui_kit::Pixels>;
                for stars in 1..=5 {
                    let bounds = w.find(rating_id(stars)).bounds();
                    assert!(
                        bounds.left() >= frozen.right() && bounds.right() <= px(width),
                        "{width}: star{stars}={bounds:?}, frozen={frozen:?}"
                    );
                    assert!(bounds.size.width < px(44.));
                    assert!((bounds.size.height - px(19.)).abs() <= px(0.5));
                    if let Some(previous) = previous {
                        assert!((bounds.center().x - previous - px(17.5)).abs() <= px(0.5));
                    }
                    previous = Some(bounds.center().x);
                }
                if presentation.is_touch() {
                    let position = w.find(rating_id(3)).bounds().center();
                    for phase in [TouchPhase::Started, TouchPhase::Ended] {
                        w.dispatch_event(
                            PlatformInput::Touch(TouchEvent {
                                id: TouchId(1),
                                phase,
                                position,
                                predicted_position: None,
                                force: None,
                            }),
                            cx,
                        );
                        w.render_frame(cx);
                    }
                } else {
                    w.click(rating_id(3), cx);
                }
                assert_eq!(
                    cell.read(cx).intent_preview,
                    Some(CellValue::Rating(Some("3".into())))
                );
                assert_eq!(w.find(rating_id(3)).focused(), Some(true));
                assert!(!cell.read(cx).editing);
                assert!(w.try_find(input(ids().1)).is_none());
                let generation = cell.read(cx).intent_generation;
                cell.update(cx, |cell, cx| {
                    cell.configure(presentation, false, false, cx)
                });
                w.render_frame(cx);
                w.click(rating_id(2), cx);
                assert_eq!(cell.read(cx).intent_generation, generation);
            })
            .unwrap();
            cx.update(|cx| {
                gpui_kit::component::Theme::update(cx, |theme| theme.font_size = px(20.))
            });
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                let mut previous = None::<gpui_kit::Pixels>;
                for stars in 1..=5 {
                    let bounds = w.find(rating_id(stars)).bounds();
                    assert!((bounds.size.height - px(23.75)).abs() <= px(0.5));
                    if let Some(previous) = previous {
                        assert!((bounds.center().x - previous - px(21.875)).abs() <= px(0.5));
                    }
                    previous = Some(bounds.center().x);
                }
            })
            .unwrap();
            cx.update(|cx| {
                gpui_kit::component::Theme::update(cx, |theme| theme.font_size = px(16.))
            });
            cx.run_until_parked();
        }
    }
    #[gpui_kit::test]
    fn rating_cold_orphan_and_stale_retry_keep_only_actual_failed_intent(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        let raw = serde_json::to_string(&Draft {
            kind: Some(ColumnKind::Rating),
            value: "3.000".into(),
            revision: 1,
            failed: true,
            reason: Some("Choose one to five stars, or clear the rating.".into()),
            item_name: "Ink".into(),
            column_title: "Rating".into(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(TextCell::stored_failure(&raw), Ok(true));
        let mut invalid: Draft = serde_json::from_str(&raw).unwrap();
        invalid.failed = false;
        assert_eq!(
            TextCell::stored_failure(&serde_json::to_string(&invalid).unwrap()),
            Err(())
        );
        invalid.failed = true;
        invalid.value = "3.5".into();
        assert_eq!(
            TextCell::stored_failure(&serde_json::to_string(&invalid).unwrap()),
            Err(())
        );
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut read = rating_snapshot(None);
                read.columns.retain(|column| column.id != ids().0);
                read.cells.clear();
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
                table.recover_stored_cells(
                    vec![session::StoredCellDraft {
                        item: ids().1,
                        column: ids().0,
                        value: raw.clone(),
                    }],
                    w,
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();
        let orphan = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(orphan.read(cx).failed && !orphan.read(cx).editing);
            assert!(orphan.read(cx).unsubmitted.is_none());
            w.click(format!("text-retry-{}-{}", ids().0, ids().1), cx);
            assert_eq!(writes.get(), 0);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 0);
            assert_eq!(
                orphan.read(cx).failed_value.as_ref().unwrap().value,
                "3.000"
            );
            w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
            assert!(orphan.read(cx).wanted.is_none());
            table.update(cx, |table, cx| {
                let read = rating_snapshot(Some("5"));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(raw.clone())), w, cx)
            });
            w.render_frame(cx);
            w.click(format!("text-retry-{}-{}", ids().0, ids().1), cx);
            assert!(cell.read(cx).reading);
            w.click(rating_id(2), cx);
            assert!(!cell.read(cx).failed);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 1);
            assert_eq!(cell.read(cx).failed_value.as_ref().unwrap().value, "2");
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(w.try_find(input(ids().1)).is_none());
            let mut clear: Draft = serde_json::from_str(&raw).unwrap();
            clear.value.clear();
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(serde_json::to_string(&clear).unwrap())), w, cx)
            });
            w.render_frame(cx);
            w.click(format!("text-retry-{}-{}", ids().0, ids().1), cx);
            assert_eq!(writes.get(), 1);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 2);
            assert_eq!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Rating(Some("5".into()))
            );
            assert!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .unwrap()
                    .value
                    .is_empty()
            );
            assert!(cell.read(cx).unsubmitted.is_none());
            w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    fn date_snapshot() -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::Date;
        read.columns[1].title = "Date".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Date(None);
        }
        read
    }
    fn long_text_snapshot(value: Option<&str>) -> boardcraft_mobile_edit_client::ColumnTable {
        let mut read = crate::groups::columns::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::LongText;
        read.columns[1].title = "Long text".into();
        for cell in &mut read.cells {
            cell.value = CellValue::LongText(None);
        }
        read.cells[0].value = CellValue::LongText(value.map(str::to_owned));
        read
    }
    fn long_text_id(control: &str) -> String {
        format!("long-text-{control}-{}-{}", ids().0, ids().1)
    }
    #[gpui_kit::test]
    fn long_text_enter_tab_outside_escape_reopen_and_cancel_keep_exact_raw_text(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = long_text_snapshot(None);
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let expected = "Foundation\n  multiline  \tkeep\u{a0}gap";
        assert_eq!(
            long_text_caption(expected),
            "Foundation multiline keep\u{a0}gap"
        );
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(long_text_id("apply")).focused(), Some(true));
            assert_eq!(
                w.find(long_text_id("input")).bounds().size.height,
                gpui_kit::px(108.)
            );
            w.press("tab", cx);
            assert_eq!(w.find(long_text_id("clear")).focused(), Some(true));
            w.click(long_text_id("input"), cx);
            w.input("Foundation", cx);
            w.press("enter", cx);
            w.input("  multiline  ", cx);
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                "\tkeep\u{a0}gap".into(),
            ));
            w.press("secondary-v", cx);
            assert_eq!(
                w.find_by_label("Long text for Long text").value(),
                Some(expected)
            );
            assert!(cell.read(cx).editing);
            assert!(!cell.read(cx).pending());
            w.press("tab", cx);
            assert_eq!(w.find(long_text_id("apply")).focused(), Some(true));
            w.click(trigger(ids().1), cx);
            assert!(!cell.read(cx).editing);
            let draft: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            assert_eq!(draft.kind, Some(ColumnKind::LongText));
            assert_eq!(draft.value, expected);
            w.click(trigger(ids().1), cx);
            assert_eq!(
                w.find_by_label("Long text for Long text").value(),
                Some(expected)
            );
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            w.click(trigger(ids().1), cx);
            let outside = gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.));
            w.pointer_down(outside, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(outside, gpui_kit::MouseButton::Left, cx);
            assert!(!cell.read(cx).editing);
            w.click(trigger(ids().1), cx);
            assert_eq!(
                w.find_by_label("Long text for Long text").value(),
                Some(expected)
            );
            w.click(long_text_id("cancel"), cx);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(writes.get(), 0);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn long_text_failed_apply_cold_reason_and_independent_fresh_draft_survive_retry_and_dismiss(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read = long_text_snapshot(None);
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let rejected = "Rejected\n  value\t🙂";
        let stored = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(trigger(ids().1), cx);
                w.click(long_text_id("input"), cx);
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(rejected.into()));
                w.press("secondary-v", cx);
                w.click(long_text_id("apply"), cx);
                let generation = cell.read(cx).intent_generation;
                cell.update(cx, |cell, cx| {
                    cell.finish_intent(
                        generation,
                        rejected.into(),
                        1,
                        Err(EditError::HostFault),
                        None,
                        w,
                        cx,
                    )
                });
                w.render_frame(cx);
                assert!(
                    w.find(format!("text-failure-{}-{}", ids().0, ids().1))
                        .label()
                        .unwrap()
                        .contains("We couldn't complete that request. Please try again.")
                );
                w.click(trigger(ids().1), cx);
                assert_eq!(w.find_by_label("Long text for Long text").value(), Some(""));
                w.press("escape", cx);
                let stored = cell.read(cx).wanted.clone().unwrap();
                table.update(cx, |table, cx| {
                    table.columns.text.remove(&ids());
                    table.accept_columns(long_text_snapshot(None), w, cx);
                });
                stored
            })
            .unwrap();
        drop(cell);
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(stored.clone())), w, cx)
            });
            w.render_frame(cx);
            assert!(!cell.read(cx).editing);
            assert!(w.try_find(long_text_id("editor")).is_none());
            assert!(cell.read(cx).failed);
            assert_eq!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .unwrap()
                    .reason
                    .as_deref(),
                Some("We couldn't complete that request. Please try again.")
            );
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find_by_label("Long text for Long text").value(), Some(""));
            w.click(long_text_id("input"), cx);
            w.press("secondary-a", cx);
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                "Fresh\n\tunfinished".into(),
            ));
            w.press("secondary-v", cx);
            w.press("escape", cx);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            assert_eq!(journal.value, "Fresh\n\tunfinished");
            assert_eq!(journal.previous_failure.as_ref().unwrap().value, rejected);
            assert_eq!(
                journal.previous_failure.as_ref().unwrap().reason.as_deref(),
                Some("We couldn't complete that request. Please try again.")
            );
            w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
            assert!(!cell.read(cx).failed);
            assert_eq!(
                cell.read(cx).unsubmitted.as_ref().unwrap().value,
                "Fresh\n\tunfinished"
            );
            w.click(trigger(ids().1), cx);
            assert_eq!(
                w.find_by_label("Long text for Long text").value(),
                Some("Fresh\n\tunfinished")
            );
            w.click(long_text_id("cancel"), cx);
            assert!(cell.read(cx).unsubmitted.is_none());
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(stored.clone())), w, cx)
            });
            assert!(cell.read(cx).failed);
            w.click(format!("text-retry-{}-{}", ids().0, ids().1), cx);
            assert!(cell.read(cx).reading);
            assert_eq!(writes.get(), 0);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 1);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert_eq!(cell.read(cx).failed_value.as_ref().unwrap().value, rejected);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            assert!(journal.failed && journal.previous_failure.is_none());
            assert_eq!(journal.kind, Some(ColumnKind::LongText));
            w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn long_text_blank_noop_spaces_only_value_and_clear_after_pending_use_typed_intents(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(long_text_snapshot(Some("")), w, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(long_text_id("apply"), cx);
            w.click(trigger(ids().1), cx);
            w.click(long_text_id("clear"), cx);
            assert!(!cell.read(cx).pending());
            assert_eq!(cell.read(cx).intent_generation, 0);
            assert!(cell.read(cx).wanted.is_none());
            w.click(trigger(ids().1), cx);
            w.click(long_text_id("input"), cx);
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(" \t\n ".into()));
            w.press("secondary-v", cx);
            w.click(long_text_id("apply"), cx);
            let first = cell.read(cx).intent_generation;
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::LongText(Some(" \t\n ".into())))
            );
            w.click(trigger(ids().1), cx);
            w.click(long_text_id("clear"), cx);
            let second = cell.read(cx).intent_generation;
            assert_eq!(cell.read(cx).intent_requests.len(), 2);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::LongText(None))
            );
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    first,
                    " \t\n ".into(),
                    1,
                    Ok(TypedCell {
                        column_id: ids().0,
                        item_id: ids().1,
                        revision: 2,
                        value: CellValue::LongText(Some(" \t\n ".into())),
                    }),
                    None,
                    w,
                    cx,
                );
                assert_eq!(cell.intent_preview, Some(CellValue::LongText(None)));
                cell.finish_intent(
                    second,
                    String::new(),
                    1,
                    Ok(TypedCell {
                        column_id: ids().0,
                        item_id: ids().1,
                        revision: 3,
                        value: CellValue::LongText(None),
                    }),
                    None,
                    w,
                    cx,
                );
            });
            assert!(!cell.read(cx).pending());
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).wanted.is_none());
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find_by_label("Long text for Long text").value(), Some(""));
            w.click(long_text_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn long_text_newer_generation_final_ack_and_refresh_keep_independent_fresh_raw(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(long_text_snapshot(Some("Accepted\n  original")), w, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(long_text_id("input"), cx);
            w.press("secondary-a", cx);
            w.input("First", cx);
            w.click(long_text_id("apply"), cx);
            let first = cell.read(cx).intent_generation;
            w.click(trigger(ids().1), cx);
            w.click(long_text_id("input"), cx);
            w.press("secondary-a", cx);
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                "Second\n\tchoice".into(),
            ));
            w.press("secondary-v", cx);
            w.click(long_text_id("apply"), cx);
            let second = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    first,
                    "First".into(),
                    1,
                    Err(EditError::Transport),
                    None,
                    w,
                    cx,
                )
            });
            assert!(!cell.read(cx).failed);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::LongText(Some("Second\n\tchoice".into())))
            );
            w.click(trigger(ids().1), cx);
            w.click(long_text_id("input"), cx);
            w.press("secondary-a", cx);
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                "Independent\n  draft\t".into(),
            ));
            w.press("secondary-v", cx);
            cell.update(cx, |cell, cx| cell.retain(w, cx));
            let fresh = cell.read(cx).wanted.clone();
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    second,
                    "Second\n\tchoice".into(),
                    1,
                    Ok(TypedCell {
                        column_id: ids().0,
                        item_id: ids().1,
                        revision: 2,
                        value: CellValue::LongText(Some("Final automated\nvalue".into())),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            assert_eq!(cell.read(cx).wanted, fresh);
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                read.cells[0].revision = 2;
                read.cells[0].value =
                    CellValue::LongText(Some("Authoritative\n same revision".into()));
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(
                w.find_by_label("Long text for Long text").value(),
                Some("Independent\n  draft\t")
            );
            assert_eq!(cell.read(cx).baseline, 1);
            assert_eq!(
                cell.read(cx).accepted_text(),
                "Authoritative\n same revision"
            );
            assert!(w.find(long_text_id("changed")).visible());
            assert_eq!(cell.read(cx).wanted, fresh);
            w.click(long_text_id("cancel"), cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(
                w.find_by_label("Long text for Long text").value(),
                Some("Authoritative\n same revision")
            );
            w.click(long_text_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn long_text_panned_mobile_and_narrow_desktop_keep_compact_actions_and_readonly_text(
        cx: &mut TestAppContext,
    ) {
        for (width, presentation) in [
            (360., UiPresentation::Mobile),
            (673., UiPresentation::Desktop),
        ] {
            let (window, table) = crate::groups::columns::tests::visit(cx);
            cx.simulate_window_resize(
                window,
                gpui_kit::size(gpui_kit::px(width), gpui_kit::px(888.)),
            );
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(presentation, cx);
                    table.accept_columns(long_text_snapshot(Some("Raw\n  accepted\tvalue")), w, cx);
                });
            })
            .unwrap();
            cx.run_until_parked();
            let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(-244.),
                        gpui_kit::px(0.),
                    )),
                    cx,
                );
                let bounds = w.find(trigger(ids().1)).bounds();
                let frozen = w.find(format!("name-cell-{}", ids().1)).bounds();
                let point = gpui_kit::point(
                    (bounds.left() + gpui_kit::px(12.)).max(frozen.right() + gpui_kit::px(8.)),
                    bounds.center().y,
                );
                w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
                w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
                let panel = w.find(long_text_id("editor")).bounds();
                assert!(
                    panel.left() >= gpui_kit::px(8.) && panel.right() <= gpui_kit::px(width - 8.)
                );
                assert!(panel.size.width <= gpui_kit::px(360.));
                let area = w.find(long_text_id("input")).bounds();
                assert_eq!(area.size.height, gpui_kit::px(108.));
                let apply = w.find(long_text_id("apply")).bounds();
                let clear = w.find(long_text_id("clear")).bounds();
                let cancel = w.find(long_text_id("cancel")).bounds();
                assert!(
                    (clear.center().y - apply.center().y - gpui_kit::px(26.)).abs()
                        <= gpui_kit::px(1.)
                );
                assert!(
                    (cancel.center().y - clear.center().y - gpui_kit::px(26.)).abs()
                        <= gpui_kit::px(1.)
                );
                assert!(cancel.bottom() <= panel.bottom());
                assert_eq!(w.find(long_text_id("apply")).focused(), Some(true));
                assert_eq!(
                    w.find_by_label("Long text for Long text").value(),
                    Some("Raw\n  accepted\tvalue")
                );
                cell.update(cx, |cell, cx| {
                    cell.configure(presentation, false, false, cx)
                });
                w.render_frame(cx);
                assert_eq!(w.find(long_text_id("apply")).disabled(), Some(true));
                assert_eq!(w.find(long_text_id("clear")).disabled(), Some(true));
                w.click(long_text_id("input"), cx);
                w.input("ignored", cx);
                assert_eq!(
                    w.find_by_label("Long text for Long text").value(),
                    Some("Raw\n  accepted\tvalue")
                );
                w.click(long_text_id("cancel"), cx);
                assert!(cell.read(cx).unsubmitted.is_none());
                assert!(!cell.read(cx).pending());
            })
            .unwrap();
        }
    }
    #[gpui_kit::test]
    fn long_text_corner_grip_resizes_resets_and_rejects_stale_gestures_without_editing(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
            let (window, table) = crate::groups::columns::tests::visit(cx);
            let writes = Rc::new(Cell::new(0));
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(presentation, cx);
                    let read = long_text_snapshot(Some("Foundation\n  multiline  \t"));
                    table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                        table.read.clone(),
                        read.clone(),
                        writes.clone(),
                    );
                    table.columns.text.clear();
                    table.accept_columns(read, w, cx);
                });
            })
            .unwrap();
            cx.run_until_parked();
            let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(trigger(ids().1), cx);
                let initial = w.find(long_text_id("input")).bounds();
                let apply = w.find(long_text_id("apply")).bounds().top()
                    - w.find(long_text_id("editor")).bounds().top();
                let grip = w.find(long_text_id("grip")).bounds();
                assert!(grip.left() >= initial.right() - gpui_kit::px(14.));
                assert!(grip.bottom() <= initial.bottom());
                assert!(grip.size.width <= gpui_kit::px(14.));
                w.pointer_down(grip.center(), gpui_kit::MouseButton::Left, cx);
                w.render_frame(cx);
                w.pointer_move(
                    grip.center() + gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(4.)),
                    Some(gpui_kit::MouseButton::Left),
                    cx,
                );
                w.render_frame(cx);
                w.pointer_move(
                    grip.center() + gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(60.)),
                    Some(gpui_kit::MouseButton::Left),
                    cx,
                );
                w.pointer_up(
                    grip.center() + gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(60.)),
                    gpui_kit::MouseButton::Left,
                    cx,
                );
                let grown = w.find(long_text_id("input")).bounds();
                assert_eq!(grown.size.height, gpui_kit::px(168.));
                assert_eq!(grown.size.width, initial.size.width);
                assert_eq!(
                    w.find(long_text_id("apply")).bounds().top()
                        - w.find(long_text_id("editor")).bounds().top(),
                    apply + gpui_kit::px(60.)
                );
                assert_eq!(w.find(long_text_id("apply")).focused(), Some(true));
                w.click(long_text_id("input"), cx);
                w.press("secondary-a", cx);
                let selection = cell
                    .read(cx)
                    .long_text
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .selected_range();
                let grip = w.find(long_text_id("grip")).bounds().center();
                w.drag(
                    grip,
                    grip + gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-156.)),
                    cx,
                );
                assert_eq!(
                    w.find(long_text_id("input")).bounds().size.height,
                    gpui_kit::px(14.)
                );
                assert_eq!(
                    w.find_by_label("Long text for Long text").focused(),
                    Some(true)
                );
                assert_eq!(
                    cell.read(cx)
                        .long_text
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .selected_range(),
                    selection
                );
                let viewport = cell
                    .read(cx)
                    .long_text
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .input_bounds();
                assert!(
                    viewport.size.height > gpui_kit::px(0.)
                        && viewport.size.height <= gpui_kit::px(14.),
                    "textarea viewport={viewport:?}"
                );
                w.scroll(
                    long_text_id("input"),
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(500.),
                    )),
                    cx,
                );
                let top = cell
                    .read(cx)
                    .long_text
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .scroll_offset()
                    .y;
                w.scroll(
                    long_text_id("input"),
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(-500.),
                    )),
                    cx,
                );
                assert_ne!(
                    cell.read(cx)
                        .long_text
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .scroll_offset()
                        .y,
                    top
                );
                assert_eq!(
                    w.find_by_label("Long text for Long text").value(),
                    Some("Foundation\n  multiline  \t")
                );
                assert!(cell.read(cx).wanted.is_none());
                assert!(!cell.read(cx).pending());
                let stale = LongTextResize {
                    owner: cell.entity_id(),
                    visit: cell.read(cx).long_text_visit,
                    start: Rc::new(Cell::new(Some((
                        gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                        cell.read(cx).long_text_height,
                    )))),
                };
                let outside = gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.));
                w.pointer_down(outside, gpui_kit::MouseButton::Left, cx);
                w.pointer_up(outside, gpui_kit::MouseButton::Left, cx);
                w.click(trigger(ids().1), cx);
                assert_eq!(
                    w.find(long_text_id("input")).bounds().size.height,
                    gpui_kit::px(108.)
                );
                cell.update(cx, |cell, cx| {
                    cell.resize_long_text(&stale, gpui_kit::px(300.), w, cx)
                });
                assert_eq!(cell.read(cx).long_text_height, 6.75);
            })
            .unwrap();
            cx.update(|cx| {
                gpui_kit::component::Theme::update(cx, |theme| theme.font_size = gpui_kit::px(20.))
            });
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert_eq!(
                    w.find(long_text_id("input")).bounds().size.height,
                    gpui_kit::px(135.)
                );
                let grip = w.find(long_text_id("grip")).bounds().center();
                w.drag(
                    grip,
                    grip + gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(75.)),
                    cx,
                );
                assert_eq!(
                    w.find(long_text_id("input")).bounds().size.height,
                    gpui_kit::px(210.)
                );
                let access_drag = LongTextResize {
                    owner: cell.entity_id(),
                    visit: cell.read(cx).long_text_visit,
                    start: Rc::new(Cell::new(Some((
                        gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                        cell.read(cx).long_text_height,
                    )))),
                };
                cell.update(cx, |cell, cx| {
                    cell.configure(presentation, false, false, cx)
                });
                cell.update(cx, |cell, cx| cell.configure(presentation, true, false, cx));
                cell.update(cx, |cell, cx| {
                    cell.resize_long_text(&access_drag, gpui_kit::px(600.), w, cx)
                });
                assert_eq!(cell.read(cx).long_text_height, 10.5);
                assert!(cell.read(cx).wanted.is_none());
            })
            .unwrap();
            cx.simulate_window_resize(
                window,
                gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(380.)),
            );
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                let panel = w.find(long_text_id("editor")).bounds();
                assert!(panel.left() >= gpui_kit::px(8.) && panel.right() <= gpui_kit::px(352.));
                assert!(panel.top() >= gpui_kit::px(8.) && panel.bottom() <= gpui_kit::px(372.));
                w.scroll(
                    long_text_id("editor"),
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(-500.),
                    )),
                    cx,
                );
                assert!(w.find(long_text_id("cancel")).visible());
                w.click(long_text_id("cancel"), cx);
                assert!(cell.read(cx).wanted.is_none());
                assert_eq!(writes.get(), 0);
            })
            .unwrap();
            cx.update(|cx| {
                gpui_kit::component::Theme::update(cx, |theme| theme.font_size = gpui_kit::px(16.))
            });
        }
    }
    #[gpui_kit::test]
    fn long_text_corner_touch_claim_resizes_and_leaves_text_pan_cancel_and_late_contacts_safe(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{PlatformInput, TouchEvent, TouchId, TouchPhase, point, px};
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        let raw = (0..20)
            .map(|line| format!("Line {line}\n"))
            .collect::<String>();
        cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(640.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let read = long_text_snapshot(Some(&raw));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            let touch = |id, phase, position, w: &mut Window, cx: &mut App| {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(id),
                        phase,
                        position,
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
                w.render_frame(cx);
            };
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(-244.), px(0.))),
                cx,
            );
            let bounds = w.find(trigger(ids().1)).bounds();
            let frozen = w.find(format!("name-cell-{}", ids().1)).bounds();
            let exposed = point(
                (bounds.left() + px(12.)).max(frozen.right() + px(8.)),
                bounds.center().y,
            );
            w.pointer_down(exposed, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(exposed, gpui_kit::MouseButton::Left, cx);
            let initial = w.find(long_text_id("input")).bounds();
            let start = point(initial.right() - px(3.), initial.bottom() - px(3.));
            touch(1, TouchPhase::Started, start, w, cx);
            assert!(cell.read(cx).long_text_resize_start.get().is_some());
            touch(1, TouchPhase::Moved, start + point(px(0.), px(4.)), w, cx);
            touch(1, TouchPhase::Moved, start + point(px(0.), px(60.)), w, cx);
            touch(1, TouchPhase::Ended, start + point(px(0.), px(60.)), w, cx);
            assert_eq!(w.find(long_text_id("input")).bounds().size.height, px(168.));
            assert!(cell.read(cx).long_text_resize_start.get().is_none());
            assert_eq!(w.find(long_text_id("apply")).focused(), Some(true));

            let area = w.find(long_text_id("input")).bounds();
            let start = point(area.right() - px(3.), area.bottom() - px(3.));
            touch(2, TouchPhase::Started, start, w, cx);
            touch(2, TouchPhase::Moved, start + point(px(0.), px(-20.)), w, cx);
            touch(
                2,
                TouchPhase::Cancelled,
                start + point(px(0.), px(-20.)),
                w,
                cx,
            );
            assert_eq!(w.find(long_text_id("input")).bounds().size.height, px(148.));
            assert!(cell.read(cx).long_text_resize_start.get().is_none());
            touch(2, TouchPhase::Moved, start + point(px(0.), px(100.)), w, cx);
            assert_eq!(w.find(long_text_id("input")).bounds().size.height, px(148.));

            let before = cell
                .read(cx)
                .long_text
                .as_ref()
                .unwrap()
                .read(cx)
                .scroll_offset()
                .y;
            let start = w.find(long_text_id("input")).bounds().center();
            touch(3, TouchPhase::Started, start, w, cx);
            assert!(cell.read(cx).long_text_resize_start.get().is_none());
            touch(3, TouchPhase::Moved, start + point(px(0.), px(-40.)), w, cx);
            touch(
                3,
                TouchPhase::Cancelled,
                start + point(px(0.), px(-40.)),
                w,
                cx,
            );
            assert_eq!(w.find(long_text_id("input")).bounds().size.height, px(148.));
            assert_ne!(
                cell.read(cx)
                    .long_text
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .scroll_offset()
                    .y,
                before
            );

            let area = w.find(long_text_id("input")).bounds();
            let start = point(area.right() - px(3.), area.bottom() - px(3.));
            touch(4, TouchPhase::Started, start, w, cx);
            w.click(long_text_id("cancel"), cx);
            w.pointer_down(exposed, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(exposed, gpui_kit::MouseButton::Left, cx);
            assert_eq!(w.find(long_text_id("input")).bounds().size.height, px(108.));
            touch(4, TouchPhase::Moved, start + point(px(0.), px(100.)), w, cx);
            touch(4, TouchPhase::Ended, start + point(px(0.), px(100.)), w, cx);
            assert_eq!(w.find(long_text_id("input")).bounds().size.height, px(108.));
            assert!(cell.read(cx).long_text_resize_start.get().is_none());

            let area = w.find(long_text_id("input")).bounds();
            let start = point(area.right() - px(3.), area.bottom() - px(3.));
            touch(5, TouchPhase::Started, start, w, cx);
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Mobile, false, false, cx)
            });
            w.render_frame(cx);
            touch(5, TouchPhase::Moved, start + point(px(0.), px(60.)), w, cx);
            touch(5, TouchPhase::Ended, start + point(px(0.), px(60.)), w, cx);
            assert_eq!(w.find(long_text_id("input")).bounds().size.height, px(108.));
            assert!(cell.read(cx).long_text_resize_start.get().is_none());
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Mobile, true, false, cx)
            });
            w.render_frame(cx);
            assert_eq!(
                w.find_by_label("Long text for Long text").value(),
                Some(raw.as_str())
            );
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(writes.get(), 0);

            let outside = point(px(4.), px(4.));
            touch(6, TouchPhase::Started, outside, w, cx);
            assert!(cell.read(cx).long_text_resize_start.get().is_none());
            touch(6, TouchPhase::Ended, outside, w, cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(cell.read(cx).long_text_height, 6.75);
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(writes.get(), 0);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_personal_formats_update_accepted_captions_without_rewriting_structured_drafts_or_saves(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let twelve =
            UserPresentation::new(1, UserDateFormat::MonthFirst, UserTimeFormat::TwelveHour);
        assert_eq!(
            date_summary(
                Some(&DateValue::new(
                    "2026-11-03".into(),
                    Some("14:05:00".into())
                )),
                &twelve
            ),
            "Nov 3, 2026 02:05 PM Brisbane"
        );
        assert_eq!(
            date_summary(
                Some(&DateValue::new(
                    "2026-11-03".into(),
                    Some("23:59:01".into())
                )),
                &twelve
            ),
            "Nov 3, 2026 11:59:01 PM Brisbane"
        );
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut read = date_snapshot();
                read.cells[0].revision = 2;
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-03".into(),
                    Some("00:04:05".into()),
                )));
                read.cells[1].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-29".into(),
                    Some("12:15:00".into()),
                )));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(
                w.find(trigger(ids().1))
                    .label()
                    .unwrap()
                    .contains("3 Nov, 2026 00:04:05 Brisbane")
            );
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some("11/03/2026"));
            assert_eq!(w.find(date_id("time")).value(), Some("00:04:05"));
            w.press("secondary-a", cx);
            w.input("12/31/2030", cx);
            w.click(date_id("time"), cx);
            w.press("secondary-a", cx);
            w.input("09:", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let journal = cx
            .update_window(window, |_, w, cx| {
                let journal = cell.read(cx).wanted.clone();
                assert!(journal.is_some());
                table.update(cx, |table, cx| {
                    let mut read = table.columns.accepted.clone().unwrap();
                    read.user_presentation = UserPresentation::new(
                        2,
                        UserDateFormat::MonthFirst,
                        UserTimeFormat::TwelveHour,
                    );
                    read.cells[0].revision = 3;
                    read.cells[0].value = CellValue::Date(Some(DateValue::new(
                        "2026-11-04".into(),
                        Some("00:04:05".into()),
                    )));
                    table.accept_columns(read, w, cx);
                });
                journal
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).editing);
            assert!(
                w.find(trigger(ids().1))
                    .label()
                    .unwrap()
                    .contains("Nov 4, 2026 12:04:05 AM Brisbane")
            );
            assert!(
                w.find(trigger(Uuid::from_u128(61)))
                    .label()
                    .unwrap()
                    .contains("Nov 29, 2026 12:15 PM Brisbane")
            );
            let notice = w.find(date_id("changed"));
            assert!(gpui_kit::base::test_support::texts(w).iter().any(|text| {
                text.path().starts_with(notice.path())
                    && text
                        .text()
                        .contains("Latest saved: Nov 4, 2026 12:04:05 AM Brisbane")
                    && text.visible()
            }));
            assert_eq!(w.find(date_id("input")).value(), Some("12/31/2030"));
            assert_eq!(w.find(date_id("time")).value(), Some("09:"));
            assert_eq!(cell.read(cx).wanted, journal);
            assert_eq!(cell.read(cx).baseline, 2);
            assert_eq!(writes.get(), 0);
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                read.user_presentation = UserPresentation::new(
                    1,
                    UserDateFormat::DayFirst,
                    UserTimeFormat::TwentyFourHour,
                );
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(table.read(cx).binding.user_presentation().revision, 2);
            assert!(
                w.find(trigger(ids().1))
                    .label()
                    .unwrap()
                    .contains("Nov 4, 2026 12:04:05 AM Brisbane")
            );
            assert_eq!(cell.read(cx).wanted, journal);
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                read.user_presentation = UserPresentation::new(
                    3,
                    UserDateFormat::DayFirst,
                    UserTimeFormat::TwentyFourHour,
                );
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            let notice = w.find(date_id("changed"));
            assert!(gpui_kit::base::test_support::texts(w).iter().any(|text| {
                text.path().starts_with(notice.path())
                    && text
                        .text()
                        .contains("Latest saved: 4 Nov, 2026 00:04:05 Brisbane")
                    && text.visible()
            }));
            assert_eq!(w.find(date_id("time")).value(), Some("09:"));
            assert_eq!(cell.read(cx).wanted, journal);
            assert_eq!(writes.get(), 0);
            w.click(date_id("time"), cx);
            w.press("secondary-a", cx);
            w.input("09:15:07", cx);
            w.click(date_id("apply"), cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Date(Some(DateValue::new(
                    "2030-12-31".into(),
                    Some("09:15:07".into())
                ))))
            );
            assert_eq!(cell.read(cx).unsubmitted.as_ref().unwrap().revision, 2);
            assert_eq!(cell.read(cx).accepted_revision(), 3);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 1);
            assert_eq!(cell.read(cx).accepted_revision(), 3);
            assert_eq!(cell.read(cx).accepted_date().unwrap().date, "2026-11-04");
            assert!(cell.read(cx).failed);
        })
        .unwrap();
    }
    fn date_id(control: &str) -> String {
        format!("date-{control}-{}-{}", ids().0, ids().1)
    }
    fn time_id(control: &str) -> String {
        format!("time-{control}-{}-{}", ids().0, ids().1)
    }
    #[gpui_kit::test]
    fn date_mobile_time_pending_center_tab_and_set_retain_only_time_until_apply(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        let reads = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-22".into(),
                    Some("13:15:07".into()),
                )));
                let calls = reads.clone();
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                )
                .with_local_clock(move || {
                    calls.set(calls.get() + 1);
                    Some((9, 30, UserTimeFormat::TwelveHour))
                });
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(reads.get(), 1);
            assert!(
                w.find(date_id("time"))
                    .label()
                    .unwrap()
                    .contains("1:15:07 PM")
            );
            w.click(date_id("time"), cx);
            assert_eq!(reads.get(), 2);
            assert!(
                cell.read(cx)
                    .time_picker
                    .as_ref()
                    .unwrap()
                    .focus
                    .is_focused(w)
            );
            assert_eq!(w.find(time_id("center-2")).value(), Some("00"));
            assert_eq!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .as_ref(),
                "13:15:07"
            );
            w.click(time_id("center-2"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(time_id("center-2")).focused(), Some(true));
            assert_eq!(
                cell.read(cx).time_picker.as_ref().unwrap().inputs[2]
                    .read(cx)
                    .selected_range(),
                0..2
            );
            w.input("42", cx);
            assert_eq!(w.find(time_id("center-2")).value(), Some("42"));
            w.click(time_id("center-2"), cx);
            assert!(
                cell.read(cx).time_picker.as_ref().unwrap().inputs[2]
                    .read(cx)
                    .selected_range()
                    .is_empty()
            );
            assert_eq!(
                cell.read(cx)
                    .time_picker
                    .as_ref()
                    .unwrap()
                    .candidate
                    .read(cx)
                    .time()
                    .second(),
                0
            );
            w.press("tab", cx);
            assert_eq!(w.find(time_id("center-3")).focused(), Some(true));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                cell.read(cx)
                    .time_picker
                    .as_ref()
                    .unwrap()
                    .candidate
                    .read(cx)
                    .time()
                    .second(),
                42
            );
            w.click(time_id("picker-set"), cx);
            assert!(cell.read(cx).editing);
            assert!(cell.read(cx).time_picker.is_none());
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/22/2026");
            assert_eq!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .as_ref(),
                "13:15:42"
            );
            assert_eq!(writes.get(), 0);
            assert!(!cell.read(cx).pending());
            let draft: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            let pair: DateDraft = serde_json::from_str(&draft.value).unwrap();
            assert_eq!(
                (pair.date.as_str(), pair.time.as_str()),
                ("11/22/2026", "13:15:42")
            );
            w.click(date_id("apply"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
    }
    #[gpui_kit::test]
    fn date_mobile_time_cancel_outside_escape_clear_and_noop_keep_raw_pair_and_journal(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-22".into(),
                    Some("13:15:07".into()),
                )));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                )
                .with_local_clock(|| Some((9, 30, UserTimeFormat::TwelveHour)));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            for close in ["cancel", "escape", "outside"] {
                w.click(date_id("time"), cx);
                assert_eq!(w.find(time_id("center-2")).value(), Some("00"));
                w.click(time_id("center-2"), cx);
                w.input("42", cx);
                match close {
                    "cancel" => w.click(time_id("picker-cancel"), cx),
                    "escape" => w.press("escape", cx),
                    _ => {
                        let point = gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.));
                        w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
                        w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
                    }
                }
                assert!(cell.read(cx).time_picker.is_none());
                assert!(cell.read(cx).editing);
                assert_eq!(
                    cell.read(cx)
                        .time_input
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .value()
                        .as_ref(),
                    "13:15:07"
                );
                assert!(cell.read(cx).wanted.is_none());
            }
            w.click(date_id("time"), cx);
            w.click(time_id("picker-set"), cx);
            assert_eq!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .as_ref(),
                "13:15:00"
            );
            let journal = cell.read(cx).wanted.clone();
            let baseline = cell.read(cx).baseline;
            w.click(date_id("time"), cx);
            w.click(time_id("picker-set"), cx);
            assert_eq!(cell.read(cx).wanted, journal);
            assert_eq!(cell.read(cx).baseline, baseline);
            w.click(date_id("time"), cx);
            w.click(time_id("picker-clear"), cx);
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/22/2026");
            assert!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .is_empty()
            );
            let empty_journal = cell.read(cx).wanted.clone();
            w.click(date_id("time"), cx);
            w.click(time_id("picker-clear"), cx);
            assert_eq!(cell.read(cx).wanted, empty_journal);
            assert_eq!(writes.get(), 0);
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_mobile_time_clock_is_fresh_per_open_and_unavailable_empty_clock_keeps_typing(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let clock = Rc::new(Cell::new(Some((13, 15, UserTimeFormat::TwelveHour))));
        let reads = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value =
                    CellValue::Date(Some(DateValue::new("2026-11-22".into(), None)));
                let (clock, reads) = (clock.clone(), reads.clone());
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_local_clock(move || {
                    reads.set(reads.get() + 1);
                    clock.get()
                });
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(reads.get(), 1);
            w.render_frame(cx);
            assert_eq!(reads.get(), 1);
            w.click(date_id("time"), cx);
            assert_eq!(reads.get(), 2);
            assert_eq!(w.find(time_id("center-0")).value(), Some("1"));
            assert_eq!(w.find(time_id("center-1")).value(), Some("15"));
            assert_eq!(w.find(time_id("center-2")).value(), Some("00"));
            assert_eq!(w.find(time_id("center-3")).value(), Some("PM"));
            w.click(time_id("picker-cancel"), cx);
            clock.set(Some((23, 59, UserTimeFormat::TwentyFourHour)));
            w.click(date_id("time"), cx);
            assert_eq!(reads.get(), 3);
            assert_eq!(w.find(time_id("center-0")).value(), Some("23"));
            assert_eq!(w.find(time_id("center-1")).value(), Some("59"));
            assert!(w.try_find(time_id("center-3")).is_none());
            w.click(time_id("picker-cancel"), cx);
            clock.set(None);
            w.click(date_id("time"), cx);
            assert_eq!(reads.get(), 4);
            assert!(cell.read(cx).time_picker.is_none());
            assert_eq!(w.find(date_id("time")).focused(), Some(true));
            w.input("09:14:23", cx);
            assert_eq!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .as_ref(),
                "09:14:23"
            );
            w.press("escape", cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(reads.get(), 5);
            assert!(!cell.read(cx).time_text_fallback);
            w.click(date_id("time"), cx);
            assert_eq!(reads.get(), 6);
            assert_eq!(w.find(time_id("center-0")).value(), Some("9"));
            assert_eq!(w.find(time_id("center-1")).value(), Some("14"));
            assert_eq!(w.find(time_id("center-2")).value(), Some("00"));
            assert!(w.try_find(time_id("center-3")).is_none());
            w.click(time_id("picker-cancel"), cx);
            w.click(date_id("cancel"), cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(reads.get(), 7);
            assert!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .is_empty()
            );
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_mobile_time_center_filters_empty_restore_and_independent_wrap_have_no_carry(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-22".into(),
                    Some("23:59:07".into()),
                )));
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_local_clock(|| Some((9, 30, UserTimeFormat::TwelveHour)));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(date_id("time"), cx);
            w.click(time_id("center-2"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.input("60", cx);
            assert_eq!(w.find(time_id("center-2")).value(), Some("6"));
            w.press("secondary-a", cx);
            w.input("42", cx);
            w.press("tab", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(time_id("center-2"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.press("backspace", cx);
            assert_eq!(w.find(time_id("center-2")).value(), Some(""));
            assert_eq!(
                cell.read(cx)
                    .time_picker
                    .as_ref()
                    .unwrap()
                    .candidate
                    .read(cx)
                    .time()
                    .second(),
                42
            );
            w.press("tab", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(time_id("center-2")).value(), Some("42"));
            w.click(time_id("center-0"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.input("0", cx);
            w.press("tab", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(time_id("center-0")).value(), Some("12"));
            assert_eq!(
                cell.read(cx)
                    .time_picker
                    .as_ref()
                    .unwrap()
                    .candidate
                    .read(cx)
                    .time()
                    .hour(),
                12
            );
            w.click(time_id("center-3"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.input("a", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(time_id("center-3")).value(), Some("AM"));
            w.press("tab", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                cell.read(cx)
                    .time_picker
                    .as_ref()
                    .unwrap()
                    .candidate
                    .read(cx)
                    .time()
                    .hour(),
                0
            );
            w.click(time_id("center-1"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.input("٥٩", cx);
            w.press("tab", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(time_id("center-1")).value(), Some("59"));
            w.scroll(
                time_id("wheel-1"),
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-60.),
                )),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.background_executor
            .advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let time = cell
                .read(cx)
                .time_picker
                .as_ref()
                .unwrap()
                .candidate
                .read(cx)
                .time();
            assert_eq!((time.hour(), time.minute(), time.second()), (0, 0, 42));
            w.click(time_id("center-3"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.press("up", cx);
            w.press("up", cx);
            assert_eq!(w.find(time_id("center-3")).value(), Some("AM"));
            w.press("down", cx);
            w.press("down", cx);
            assert_eq!(w.find(time_id("center-3")).value(), Some("PM"));
            let time = cell
                .read(cx)
                .time_picker
                .as_ref()
                .unwrap()
                .candidate
                .read(cx)
                .time();
            assert_eq!((time.hour(), time.minute(), time.second()), (12, 0, 42));
            assert_eq!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .as_ref(),
                "23:59:07"
            );
            assert!(cell.read(cx).wanted.is_none());
            w.click(time_id("picker-cancel"), cx);
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_mobile_time_wheel_pan_resize_and_zoom_keep_centers_and_actions_reachable(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(640.)),
        );
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-22".into(),
                    Some("13:15:07".into()),
                )));
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_local_clock(|| Some((9, 30, UserTimeFormat::TwelveHour)));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let before_resize = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(-244.),
                        gpui_kit::px(0.),
                    )),
                    cx,
                );
                let bounds = w.find(trigger(ids().1)).bounds();
                let frozen = w.find(format!("name-cell-{}", ids().1)).bounds();
                let point = gpui_kit::point(
                    (bounds.left() + gpui_kit::px(12.)).max(frozen.right() + gpui_kit::px(8.)),
                    bounds.center().y,
                );
                w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
                w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
                w.click(date_id("time"), cx);
                let card = w.find(time_id("picker")).bounds();
                assert!((card.size.width - gpui_kit::px(310.)).abs() <= gpui_kit::px(1.));
                assert_eq!(card.size.height, gpui_kit::px(276.));
                assert!((card.center().x - gpui_kit::px(180.)).abs() <= gpui_kit::px(0.5));
                for part in 0..4 {
                    let center = w.find(time_id(&format!("center-{part}"))).bounds();
                    assert!(center.left() >= card.left() && center.right() <= card.right());
                }
                let wheel = w.find(time_id("wheel-2")).bounds();
                let point = gpui_kit::point(wheel.center().x, wheel.top() + gpui_kit::px(20.));
                w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
                w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
                w.scroll(
                    time_id("wheel-2"),
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(-180.),
                    )),
                    cx,
                );
                assert!(cell.read(cx).time_picker.as_ref().unwrap().wheels[2].scrolling);
                w.click(time_id("center-0"), cx);
                w.input("2", cx);
                cell.read(cx)
                    .time_picker
                    .as_ref()
                    .unwrap()
                    .candidate
                    .read(cx)
                    .time()
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(380.)),
        );
        cx.update(|cx| {
            gpui_kit::component::Theme::update(cx, |theme| theme.font_size = gpui_kit::px(20.))
        });
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let card = w.find(time_id("picker")).bounds();
            assert!(card.left() >= gpui_kit::px(8.) && card.right() <= gpui_kit::px(352.));
            assert!(card.top() >= gpui_kit::px(8.) && card.bottom() <= gpui_kit::px(372.));
            for part in 0..4 {
                let center = w.find(time_id(&format!("center-{part}"))).bounds();
                assert!(center.left() >= card.left() && center.right() <= card.right());
                assert!(center.top() >= card.top() && center.bottom() <= card.bottom());
            }
            for action in ["clear", "cancel", "set"] {
                let button = w.find(time_id(&format!("picker-{action}")));
                assert!(button.visible());
                assert!(
                    button.bounds().left() >= card.left()
                        && button.bounds().right() <= card.right()
                );
                assert!(button.bounds().bottom() <= card.bottom());
            }
            let candidate = cell
                .read(cx)
                .time_picker
                .as_ref()
                .unwrap()
                .candidate
                .read(cx)
                .time();
            assert_eq!(candidate, before_resize);
            assert_eq!(w.find(time_id("center-0")).value(), Some("2"));
            assert_eq!(
                w.find(time_id("center-2")).value(),
                Some(format!("{:02}", candidate.second()).as_str())
            );
            assert_eq!((candidate.hour(), candidate.minute()), (13, 15));
            assert_ne!(candidate.second(), 0);
            assert_eq!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .as_ref(),
                "13:15:07"
            );
            assert!(cell.read(cx).wanted.is_none());
            w.click(time_id("picker-set"), cx);
            assert!(cell.read(cx).time_picker.is_none());
            assert!(cell.read(cx).editing);
            assert_eq!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .as_ref(),
                format!("14:15:{:02}", candidate.second())
            );
        })
        .unwrap();
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(640.)),
        );
        cx.update(|cx| {
            gpui_kit::component::Theme::update(cx, |theme| theme.font_size = gpui_kit::px(16.))
        });
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_mobile_time_access_changes_and_late_centers_cannot_mutate_raw_or_new_picker(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-22".into(),
                    Some("13:15:07".into()),
                )));
                table.binding = session::Session::with_column_snapshot_for_tests(
                    table.read.clone(),
                    read.clone(),
                )
                .with_local_clock(|| Some((9, 30, UserTimeFormat::TwelveHour)));
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let (old_input, old_id, calendar, focus) = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(trigger(ids().1), cx);
                let calendar = cell.read(cx).calendar.as_ref().unwrap().clone();
                let focus = calendar.read(cx).focus_handle.clone();
                w.click(date_id("input"), cx);
                assert_eq!(
                    cell.read(cx).calendar.as_ref().unwrap().entity_id(),
                    calendar.entity_id()
                );
                assert_eq!(calendar.read(cx).focus_handle, focus);
                w.click(date_id("picker-cancel"), cx);
                w.click(date_id("time"), cx);
                let picker = cell.read(cx).time_picker.as_ref().unwrap();
                let (input, id) = (picker.inputs[2].clone(), picker.id);
                w.click(time_id("center-2"), cx);
                w.input("42", cx);
                cell.update(cx, |cell, cx| {
                    cell.configure(UiPresentation::Mobile, false, false, cx)
                });
                (input, id, calendar, focus)
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).time_picker.is_none());
            assert!(cell.read(cx).focus.is_focused(w));
            assert_eq!(w.find(date_id("time")).disabled(), Some(true));
            w.click(date_id("time"), cx);
            assert!(cell.read(cx).time_picker.is_none());
            assert!(cell.read(cx).wanted.is_none());
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Mobile, true, false, cx)
            });
            w.render_frame(cx);
            w.click(date_id("time"), cx);
            let current_id = cell.read(cx).time_picker.as_ref().unwrap().id;
            assert_ne!(current_id, old_id);
            old_input.update(cx, |input, cx| {
                input.set_value("59", w, cx);
                cx.emit(InputEvent::Blur);
            });
            assert_eq!(
                cell.read(cx)
                    .time_picker
                    .as_ref()
                    .unwrap()
                    .candidate
                    .read(cx)
                    .time()
                    .second(),
                0
            );
            assert_eq!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .as_ref(),
                "13:15:07"
            );
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Mobile, true, true, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).time_picker.is_none());
            assert!(cell.read(cx).focus.is_focused(w));
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Mobile, true, false, cx)
            });
            w.render_frame(cx);
            w.click(date_id("time"), cx);
            w.click(time_id("center-2"), cx);
            w.input("42", cx);
            cell.update(cx, |cell, cx| cell.unavailable(w, cx));
            assert!(cell.read(cx).time_picker.is_none());
            assert!(!cell.read(cx).editing);
            let raw: DateDraft =
                serde_json::from_str(&cell.read(cx).unsubmitted.as_ref().unwrap().value).unwrap();
            assert_eq!(
                (raw.date.as_str(), raw.time.as_str()),
                ("11/22/2026", "13:15:07")
            );
            assert_eq!(
                cell.read(cx).calendar.as_ref().unwrap().entity_id(),
                calendar.entity_id()
            );
            assert_eq!(calendar.read(cx).focus_handle, focus);
        })
        .unwrap();
    }
    fn date_year_cursor(cell: &Entity<TextCell>, cx: &App) -> Option<i32> {
        cell.read(cx).calendar_years.as_ref().unwrap().cursor
    }
    #[gpui_kit::test]
    fn date_mobile_variable_year_geometry_scroll_and_pointer_reset_keep_raw_pair(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(640.)),
        );
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-22".into(),
                    Some("13:15:07".into()),
                )));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(-244.),
                    gpui_kit::px(0.),
                )),
                cx,
            );
            let bounds = w.find(trigger(ids().1)).bounds();
            let frozen = w.find(format!("name-cell-{}", ids().1)).bounds();
            let point = gpui_kit::point(
                (bounds.left() + gpui_kit::px(12.)).max(frozen.right() + gpui_kit::px(8.)),
                bounds.center().y,
            );
            w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
            w.click(date_id("input"), cx);
            let selected = w.find("calendar-2026-11-22-0-3");
            let circle = w.find(date_id("picker-selection")).bounds();
            assert_eq!(
                circle.size,
                gpui_kit::size(gpui_kit::px(40.), gpui_kit::px(40.))
            );
            assert_eq!(selected.bounds().size.width, gpui_kit::px(36.));
            assert_eq!(circle.center(), selected.bounds().center());
            let card = w.find(date_id("picker")).bounds();
            assert_eq!(
                w.find("calendar-2026-11-01-0-0").bounds().center().y - card.top(),
                gpui_kit::px(211.)
            );
            assert_eq!(
                w.find("calendar-2026-11-29-0-4").bounds().center().y - card.top(),
                gpui_kit::px(371.)
            );
            assert!(gpui_kit::base::test_support::texts(w).iter().any(|text| {
                text.path().starts_with(selected.path()) && text.text() == "22" && text.visible()
            }));
            let next = w.find("calendar-2026-11-23-0-3").bounds();
            assert_eq!(
                next.center().x - selected.bounds().center().x,
                gpui_kit::px(36.)
            );
            w.click("calendar-2026-11-23-0-3", cx);
            assert_eq!(
                w.find(date_id("picker-selection")).bounds().center(),
                w.find("calendar-2026-11-23-0-3").bounds().center()
            );
            w.click("calendar-2026-11-22-0-3", cx);
            w.click(date_id("picker-year"), cx);
            let card = w.find(date_id("picker")).bounds();
            let body = w.find(date_id("picker-years")).bounds();
            let candidate = w.find("date-year-2026").bounds();
            assert_eq!(candidate.size.height, gpui_kit::px(60.));
            assert_eq!(
                w.find("date-year-2025").bounds().size.height,
                gpui_kit::px(48.)
            );
            assert!(
                (candidate.center().y - card.top() - gpui_kit::px(206.)).abs() < gpui_kit::px(0.5)
            );
            assert!(w.find("date-year-2024").bounds().top() < body.top());
            assert!(w.find("date-year-2024").visible());
            assert_eq!(date_year_cursor(&cell, cx), None);
            assert!(
                cell.read(cx)
                    .calendar_years
                    .as_ref()
                    .unwrap()
                    .focus
                    .is_focused(w)
            );
            w.press("tab", cx);
            assert!(cell.read(cx).calendar_focus.contains_focused(w, cx));
            assert!(!cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            assert!(
                !cell
                    .read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            w.click(date_id("picker-year"), cx);
            w.scroll(
                date_id("picker-years"),
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-96.),
                )),
                cx,
            );
            assert_eq!(
                cell.read(cx)
                    .calendar
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .date()
                    .to_string(),
                "2026-11-22"
            );
            w.click("date-year-2028", cx);
            assert_eq!(
                cell.read(cx)
                    .calendar
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .date()
                    .to_string(),
                "2028-11-22"
            );
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/22/2026");
            assert_eq!(w.find(date_id("time")).value(), Some("13:15:07"));
            w.click(date_id("picker-year"), cx);
            assert_eq!(
                w.find("date-year-2028").bounds().size.height,
                gpui_kit::px(60.)
            );
            assert_eq!(
                w.find("date-year-2026").bounds().size.height,
                gpui_kit::px(48.)
            );
            assert!(
                (w.find("date-year-2028").bounds().center().y
                    - w.find(date_id("picker")).bounds().top()
                    - gpui_kit::px(206.))
                .abs()
                    < gpui_kit::px(0.5)
            );
            assert_eq!(date_year_cursor(&cell, cx), None);
            w.press("enter", cx);
            assert!(cell.read(cx).calendar_open);
            assert_eq!(
                cell.read(cx).calendar.as_ref().unwrap().read(cx).view(),
                CalendarView::Day
            );
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(cell.read(cx).baseline, 1);
            assert_eq!(writes.get(), 0);
            w.click(date_id("picker-cancel"), cx);
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_mobile_variable_year_sizes_follow_zoom_and_short_viewport_open(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-22".into(),
                    Some("13:15:07".into()),
                )));
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(date_id("input"), cx);
            w.click(date_id("picker-year"), cx);
        })
        .unwrap();
        cx.update(|cx| {
            gpui_kit::component::Theme::update(cx, |theme| theme.font_size = gpui_kit::px(20.))
        });
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.rem_size(), gpui_kit::px(20.));
            assert_eq!(
                w.find("date-year-2026").bounds().size.height,
                gpui_kit::px(75.)
            );
            assert_eq!(
                w.find("date-year-2025").bounds().size.height,
                gpui_kit::px(60.)
            );
            let relative = w.find("date-year-2026").bounds().center().y
                - w.find(date_id("picker")).bounds().top();
            // Fractional rem geometry is rounded to the rendered pixel grid.
            assert!(
                (relative - gpui_kit::px(257.5)).abs() <= gpui_kit::px(0.5),
                "relative={relative:?}, header={:?}, body={:?}, offset={:?}",
                w.find(date_id("picker-header")).bounds(),
                w.find(date_id("picker-years")).bounds(),
                cell.read(cx)
                    .calendar_years
                    .as_ref()
                    .unwrap()
                    .scroll
                    .offset()
            );
        })
        .unwrap();
        cx.update(|cx| {
            gpui_kit::component::Theme::update(cx, |theme| theme.font_size = gpui_kit::px(16.))
        });
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(380.)),
        );
        cx.run_until_parked();
        let offset = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                let body = w.find(date_id("picker-years")).bounds();
                let candidate = w.find("date-year-2026").bounds();
                assert!(
                    candidate.top() >= body.top() && candidate.bottom() <= body.bottom(),
                    "open resize candidate={candidate:?}, body={body:?}"
                );
                assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/22/2026");
                assert_eq!(w.find(date_id("time")).value(), Some("13:15:07"));
                assert!(cell.read(cx).wanted.is_none());
                w.scroll(
                    date_id("picker-years"),
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(-500.),
                    )),
                    cx,
                );
                assert!(
                    w.try_find("date-year-2026")
                        .is_none_or(|row| !row.visible())
                );
                cell.read(cx)
                    .calendar_years
                    .as_ref()
                    .unwrap()
                    .scroll
                    .offset()
            })
            .unwrap();
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(400.)),
        );
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                cell.read(cx)
                    .calendar_years
                    .as_ref()
                    .unwrap()
                    .scroll
                    .offset(),
                offset
            );
            assert!(
                w.try_find("date-year-2026")
                    .is_none_or(|row| !row.visible())
            );
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(date_year_cursor(&cell, cx), None);
        })
        .unwrap();
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(360.)),
        );
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(date_id("picker-day"), cx);
            w.click(date_id("picker-year"), cx);
            let body = w.find(date_id("picker-years")).bounds();
            let candidate = w.find("date-year-2026").bounds();
            assert_eq!(candidate.size.height, gpui_kit::px(60.));
            assert!(candidate.top() >= body.top() && candidate.bottom() <= body.bottom());
            assert_eq!(date_year_cursor(&cell, cx), None);
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/22/2026");
            w.press("escape", cx);
            assert!(cell.read(cx).editing);
            assert!(!cell.read(cx).calendar_open);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_mobile_variable_year_endpoints_scroll_and_keyboard_use_existing_clamps(
        cx: &mut TestAppContext,
    ) {
        for (date, year, key, delta) in [
            ("0001-01-22", 1, "up", 1_000_000.),
            ("9999-12-22", 9999, "down", -1_000_000.),
        ] {
            let (window, table) = crate::groups::columns::tests::visit(cx);
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(UiPresentation::Mobile, cx);
                    let mut read = date_snapshot();
                    read.cells[0].value = CellValue::Date(Some(DateValue::new(date.into(), None)));
                    table.accept_columns(read, w, cx);
                })
            })
            .unwrap();
            cx.run_until_parked();
            let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(trigger(ids().1), cx);
                w.click(date_id("input"), cx);
                w.click(date_id("picker-year"), cx);
                let bounds = w.find(format!("date-year-{year}")).bounds();
                let body = w.find(date_id("picker-years")).bounds();
                assert!(bounds.top() >= body.top() && bounds.bottom() <= body.bottom());
                w.press(key, cx);
                w.press(key, cx);
                assert_eq!(date_year_cursor(&cell, cx), Some(year));
                w.scroll(
                    date_id("picker-years"),
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(delta),
                    )),
                    cx,
                );
                assert!(w.find(format!("date-year-{year}")).visible());
                assert!(
                    cell.read(cx)
                        .calendar_years
                        .as_ref()
                        .unwrap()
                        .scroll
                        .offset()
                        .y
                        <= gpui_kit::px(0.)
                );
                w.click(format!("date-year-{year}"), cx);
                assert_eq!(
                    cell.read(cx).calendar.as_ref().unwrap().read(cx).view(),
                    CalendarView::Day
                );
                let circle = w.find(date_id("picker-selection")).bounds();
                assert_eq!(
                    circle.size,
                    gpui_kit::size(gpui_kit::px(40.), gpui_kit::px(40.))
                );
                assert_eq!(
                    circle.center(),
                    w.find(format!("boundary-calendar-{date}"))
                        .bounds()
                        .center()
                );
                w.click(date_id("picker-set"), cx);
                assert!(cell.read(cx).wanted.is_none());
                assert!(!cell.read(cx).pending());
                assert_eq!(
                    cell.read(cx).input.read(cx).value().as_ref(),
                    date_input(date)
                );
            })
            .unwrap();
        }
    }
    #[gpui_kit::test]
    fn date_mobile_chooser_stages_set_cancel_and_cold_pair_without_saving(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-22".into(),
                    Some("13:15:07".into()),
                )));
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    read.clone(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(date_id("input"), cx);
            assert!(cell.read(cx).calendar_focus.is_focused(w));
            assert!(!cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            assert!(w.find(date_id("picker")).visible());
            w.press("tab", cx);
            assert!(cell.read(cx).calendar_focus.contains_focused(w, cx));
            assert!(!cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            assert!(
                !cell
                    .read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            w.click(date_id("picker-set"), cx);
            assert!(cell.read(cx).editing);
            assert!(!cell.read(cx).calendar_open);
            assert!(cell.read(cx).wanted.is_none());
            assert!(cell.read(cx).unsubmitted.is_none());
            assert_eq!(cell.read(cx).baseline, 1);
            w.click(date_id("input"), cx);
            assert_eq!(
                w.find("calendar-2026-11-28-0-3").bounds().left()
                    - w.find("calendar-2026-11-22-0-3").bounds().left(),
                gpui_kit::px(216.)
            );
            assert_eq!(
                w.find("calendar-2026-11-22-0-3").bounds().size.height,
                gpui_kit::px(40.)
            );
            w.click("calendar-2026-11-28-0-3", cx);
            assert_eq!(
                cell.read(cx)
                    .calendar
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .date()
                    .to_string(),
                "2026-11-28"
            );
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/22/2026");
            assert!(cell.read(cx).wanted.is_none());
            w.click(date_id("picker-cancel"), cx);
            assert!(cell.read(cx).editing);
            w.click(date_id("input"), cx);
            assert_eq!(
                cell.read(cx)
                    .calendar
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .date()
                    .to_string(),
                "2026-11-22"
            );
            w.click("calendar-2026-11-28-0-3", cx);
            w.click(date_id("picker-set"), cx);
            assert!(cell.read(cx).editing);
            assert!(!cell.read(cx).calendar_open);
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/28/2026");
            assert_eq!(w.find(date_id("time")).value(), Some("13:15:07"));
            assert!(!cell.read(cx).pending());
            assert_eq!(writes.get(), 0);
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let journal = cell.read(cx).wanted.clone().unwrap();
            let draft: Draft = serde_json::from_str(&journal).unwrap();
            let pair: DateDraft = serde_json::from_str(&draft.value).unwrap();
            assert_eq!(
                (pair.date.as_str(), pair.time.as_str()),
                ("11/28/2026", "13:15:07")
            );
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(journal)), w, cx)
            });
            w.render_frame(cx);
            assert!(!cell.read(cx).editing);
            assert!(!cell.read(cx).calendar_open);
            assert!(w.try_find(date_id("picker")).is_none());
            w.click(trigger(ids().1), cx);
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/28/2026");
            assert_eq!(w.find(date_id("time")).value(), Some("13:15:07"));
            w.click(date_id("apply"), cx);
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Date(Some(DateValue::new(
                    "2026-11-28".into(),
                    Some("13:15:07".into()),
                ))))
            );
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
    }
    #[gpui_kit::test]
    fn date_mobile_chooser_clear_today_outside_and_picker_back_preserve_raw_time(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(888.)),
        );
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(date_snapshot(), w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(-244.),
                    gpui_kit::px(0.),
                )),
                cx,
            );
            let bounds = w.find(trigger(ids().1)).bounds();
            let frozen = w.find(format!("name-cell-{}", ids().1)).bounds();
            let point = gpui_kit::point(
                (bounds.left() + gpui_kit::px(12.)).max(frozen.right() + gpui_kit::px(8.)),
                bounds.center().y,
            );
            w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
            w.click(date_id("input"), cx);
            let picker = w.find(date_id("picker")).bounds();
            assert_eq!(picker.size.width, gpui_kit::px(290.));
            assert_eq!(picker.size.height, gpui_kit::px(585.));
            assert_eq!(
                w.find(date_id("picker-header")).bounds().size.height,
                gpui_kit::px(93.)
            );
            let header = w.find(date_id("picker-header")).bounds();
            for (caption, text, height) in [
                (
                    "picker-year-caption",
                    cell.read(cx)
                        .calendar
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .today()
                        .year()
                        .to_string(),
                    19.,
                ),
                (
                    "picker-day-caption",
                    cell.read(cx)
                        .calendar
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .today()
                        .strftime("%a, %b %-d")
                        .to_string(),
                    40.,
                ),
            ] {
                let caption = w.find(date_id(caption));
                assert_eq!(caption.bounds().left(), picker.left() + gpui_kit::px(24.));
                assert_eq!(caption.bounds().size.height, gpui_kit::px(height));
                assert!(
                    gpui_kit::base::test_support::texts(w)
                        .iter()
                        .any(|painted| painted.path().starts_with(caption.path())
                            && painted.text() == text
                            && painted.visible())
                );
            }
            let navigation = w.find("date-picker-prev").bounds();
            assert_eq!(navigation.top(), header.bottom() + gpui_kit::px(6.));
            assert_eq!(navigation.size.height, gpui_kit::px(56.));
            assert_eq!(
                w.find(date_id("picker-year")).bounds().size.height,
                gpui_kit::px(35.)
            );
            assert_eq!(
                w.find("weekday-0-0").bounds().size.height,
                gpui_kit::px(36.)
            );
            assert_eq!(
                picker.bottom() - w.find(date_id("picker-clear")).bounds().bottom(),
                gpui_kit::px(5.)
            );
            assert_eq!(
                picker.center(),
                gpui_kit::point(w.viewport_size().width / 2., w.viewport_size().height / 2.)
            );
            assert!(picker.left() >= gpui_kit::px(8.) && picker.right() <= gpui_kit::px(352.));
            for action in ["picker-set", "picker-cancel", "picker-clear"] {
                let bounds = w.find(date_id(action)).bounds();
                assert!(bounds.top() >= picker.top() && bounds.bottom() <= picker.bottom());
                assert!(bounds.size.height >= gpui_kit::px(44.));
                assert!(bounds.center().x > picker.center().x);
            }
            for (action, center) in [
                ("picker-set", 460.),
                ("picker-cancel", 508.),
                ("picker-clear", 556.),
            ] {
                assert_eq!(
                    w.find(date_id(action)).bounds().center().y - picker.top(),
                    gpui_kit::px(center)
                );
            }
            assert_eq!(
                cell.read(cx)
                    .calendar
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .date()
                    .start(),
                Some(cell.read(cx).calendar.as_ref().unwrap().read(cx).today())
            );
            assert!(cell.read(cx).input.read(cx).value().is_empty());
            w.click(date_id("picker-clear"), cx);
            assert!(cell.read(cx).wanted.is_none());
            let field = w.find(date_id("input"));
            assert!(
                !gpui_kit::base::test_support::texts(w)
                    .iter()
                    .any(|painted| painted.path().starts_with(field.path())
                        && !painted.text().is_empty())
            );
            w.click(date_id("input"), cx);
            w.press("escape", cx);
            assert!(cell.read(cx).editing);
            assert!(!cell.read(cx).calendar_open);
            assert!(cell.read(cx).wanted.is_none());
            w.click(date_id("time"), cx);
            w.input("13:15:07", cx);
            w.click(date_id("input"), cx);
            assert!(
                !cell
                    .read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            let outside = gpui_kit::point(gpui_kit::px(8.), gpui_kit::px(8.));
            w.pointer_down(outside, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(outside, gpui_kit::MouseButton::Left, cx);
            assert!(cell.read(cx).editing);
            assert!(!cell.read(cx).calendar_open);
            assert_eq!(w.find(date_id("time")).value(), Some("13:15:07"));
            w.click(date_id("input"), cx);
            w.click(date_id("picker-set"), cx);
            assert!(!cell.read(cx).input.read(cx).value().is_empty());
            w.click(date_id("input"), cx);
            w.click(date_id("picker-clear"), cx);
            assert!(cell.read(cx).input.read(cx).value().is_empty());
            assert_eq!(w.find(date_id("time")).value(), Some("13:15:07"));
            w.click(date_id("apply"), cx);
            assert_eq!(
                cell.read(cx).error.as_deref(),
                Some("Choose a date before adding a time.")
            );
            assert!(!cell.read(cx).pending());
            w.click(date_id("cancel"), cx);
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_mobile_year_list_pointer_enter_and_escape_change_only_candidate(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "1555-11-22".into(),
                    Some("13:15:07".into()),
                )));
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(date_id("input"), cx);
            w.click(date_id("picker-year"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("date-year-1556").visible());
            w.click("date-year-1556", cx);
            assert!(cell.read(cx).calendar_open);
            assert_eq!(
                cell.read(cx).calendar.as_ref().unwrap().read(cx).view(),
                CalendarView::Day
            );
            assert_eq!(
                cell.read(cx)
                    .calendar
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .date()
                    .to_string(),
                "1556-11-22"
            );
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/22/1555");
            w.click(date_id("picker-year"), cx);
            assert_eq!(date_year_cursor(&cell, cx), None);
            w.press("down", cx);
            assert_eq!(date_year_cursor(&cell, cx), Some(1556));
            w.press("down", cx);
            assert_eq!(date_year_cursor(&cell, cx), Some(1557));
            assert_eq!(
                cell.read(cx)
                    .calendar
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .date()
                    .to_string(),
                "1556-11-22"
            );
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/22/1555");
            w.press("enter", cx);
            assert!(cell.read(cx).calendar_open);
            assert_eq!(
                cell.read(cx)
                    .calendar
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .date()
                    .to_string(),
                "1557-11-22"
            );
            assert!(cell.read(cx).wanted.is_none());
            w.click(date_id("picker-year"), cx);
            assert_eq!(date_year_cursor(&cell, cx), None);
            w.press("up", cx);
            assert_eq!(date_year_cursor(&cell, cx), Some(1557));
            w.click(date_id("picker-day"), cx);
            assert_eq!(
                cell.read(cx).calendar.as_ref().unwrap().read(cx).view(),
                CalendarView::Day
            );
            assert_eq!(
                cell.read(cx)
                    .calendar
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .date()
                    .to_string(),
                "1557-11-22"
            );
            assert_eq!(
                w.find(date_id("picker-header")).bounds().size.height,
                gpui_kit::px(93.)
            );
            assert!(cell.read(cx).wanted.is_none());
            w.click(date_id("picker-year"), cx);
            assert_eq!(date_year_cursor(&cell, cx), None);
            w.press("down", cx);
            assert_eq!(date_year_cursor(&cell, cx), Some(1557));
            w.press("down", cx);
            assert_eq!(date_year_cursor(&cell, cx), Some(1558));
            w.press("escape", cx);
            assert!(!cell.read(cx).calendar_open);
            assert!(cell.read(cx).editing);
            assert!(cell.read(cx).wanted.is_none());
            w.click(date_id("input"), cx);
            assert_eq!(
                cell.read(cx)
                    .calendar
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .date()
                    .to_string(),
                "1555-11-22"
            );
            w.click(date_id("picker-cancel"), cx);
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_calendar_month_arrows_and_day_controls_keep_valid_civil_bounds(
        cx: &mut TestAppContext,
    ) {
        for (value, next, presentation) in [
            ("9999-12-22", true, UiPresentation::Desktop),
            ("0001-01-22", false, UiPresentation::Desktop),
            ("9999-12-22", true, UiPresentation::Mobile),
            ("0001-01-22", false, UiPresentation::Mobile),
        ] {
            let (window, table) = crate::groups::columns::tests::visit(cx);
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(presentation, cx);
                    let mut read = date_snapshot();
                    read.cells[0].value = CellValue::Date(Some(DateValue::new(value.into(), None)));
                    table.accept_columns(read, w, cx);
                })
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(trigger(ids().1), cx);
                w.click(
                    date_id(if presentation.is_touch() {
                        "input"
                    } else {
                        "calendar-button"
                    }),
                    cx,
                );
                let arrow = match (presentation.is_touch(), next) {
                    (true, true) => "date-picker-next",
                    (true, false) => "date-picker-prev",
                    (false, true) => "calendar-next",
                    (false, false) => "calendar-prev",
                };
                assert_eq!(w.find(arrow).disabled(), Some(true));
                w.click(arrow, cx);
                let cell = table.read(cx).columns.text[&ids()].clone();
                assert!(
                    (1..=9999).contains(
                        &cell
                            .read(cx)
                            .calendar
                            .as_ref()
                            .unwrap()
                            .read(cx)
                            .current_year()
                    )
                );
                assert_eq!(
                    cell.read(cx).input.read(cx).value().as_ref(),
                    date_input(value)
                );
                assert!(cell.read(cx).wanted.is_none());
                let chosen = value.replace("-22", "-23");
                w.click(format!("boundary-calendar-{chosen}"), cx);
                if presentation.is_touch() {
                    assert_eq!(
                        cell.read(cx).input.read(cx).value().as_ref(),
                        date_input(value)
                    );
                    w.click(date_id("picker-set"), cx);
                }
            })
            .unwrap();
            // CalendarEvent::Selected is delivered through the existing
            // subscription, like the ordinary Desktop calendar day control.
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                let cell = table.read(cx).columns.text[&ids()].read(cx);
                assert!(!cell.calendar_open, "{value} in {presentation:?}");
                assert_eq!(
                    cell.input.read(cx).value().as_ref(),
                    date_input(&value.replace("-22", "-23"))
                );
                assert!(!cell.pending());
            })
            .unwrap();
        }
    }
    #[gpui_kit::test]
    fn date_mobile_open_keeps_nontext_focus_until_time_input_and_reopens_retained_pair(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(900.), gpui_kit::px(888.)),
        );
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = date_snapshot();
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-11-22".into(),
                    Some("13:15:07".into()),
                )));
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).editing);
            assert!(cell.read(cx).focus.is_focused(w));
            assert_eq!(w.find(date_id("editor")).focused(), Some(true));
            assert!(!cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            assert!(
                !cell
                    .read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/22/2026");
            assert_eq!(w.find(date_id("time")).value(), Some("13:15:07"));
            assert_eq!(cell.read(cx).baseline, 1);
            assert!(!cell.read(cx).pending());
        })
        .unwrap();
        // Controlled Popover synchronization may move focus after the frame.
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).focus.is_focused(w));
            assert!(!cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            assert!(
                !cell
                    .read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            assert!(cell.read(cx).wanted.is_none());
            w.press("tab", cx);
            assert!(!cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            w.click(date_id("time"), cx);
            assert!(
                cell.read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            w.press("secondary-a", cx);
            w.input("09:15", cx);
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).focus.is_focused(w));
            assert!(!cell.read(cx).pending());
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let journal = cell.read(cx).wanted.clone();
            assert!(journal.is_some());
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).focus.is_focused(w));
            assert!(!cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            assert!(
                !cell
                    .read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "11/22/2026");
            assert_eq!(w.find(date_id("time")).value(), Some("09:15"));
            assert_eq!(cell.read(cx).wanted, journal);
            w.click(date_id("input"), cx);
            assert!(cell.read(cx).calendar_open);
            assert!(!cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            w.press("escape", cx);
            assert!(cell.read(cx).editing);
            w.press("escape", cx);
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Mobile, false, false, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find(trigger(ids().1)).disabled(), Some(true));
            w.click(trigger(ids().1), cx);
            assert!(!cell.read(cx).editing);
            assert!(w.try_find(date_id("editor")).is_none());
            assert!(!cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            assert!(
                !cell
                    .read(cx)
                    .time_input
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            assert_eq!(cell.read(cx).wanted, journal);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_open_focus_uses_explicit_presentation_and_keeps_mobile_text_and_number_typing(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(888.)),
        );
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(date_snapshot(), w, cx))
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(-244.),
                    gpui_kit::px(0.),
                )),
                cx,
            );
            let bounds = w.find(trigger(ids().1)).bounds();
            let frozen = w.find(format!("name-cell-{}", ids().1)).bounds();
            let point = gpui_kit::point(
                (bounds.left() + gpui_kit::px(12.)).max(frozen.right() + gpui_kit::px(8.)),
                bounds.center().y,
            );
            w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
            let cell = table.read(cx).columns.text[&ids()].clone();
            assert!(cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(900.), gpui_kit::px(888.)),
        );
        for kind in [ColumnKind::Text, ColumnKind::Number] {
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(UiPresentation::Mobile, cx);
                    table.columns.text.clear();
                    let read = if kind == ColumnKind::Number {
                        crate::groups::columns::tests::number_snapshot(160)
                    } else {
                        crate::groups::columns::tests::snapshot(160)
                    };
                    table.accept_columns(read, w, cx);
                })
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(trigger(ids().1), cx);
                let cell = table.read(cx).columns.text[&ids()].clone();
                assert!(cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
                w.press("escape", cx);
                assert!(!cell.read(cx).editing);
            })
            .unwrap();
        }
    }
    #[gpui_kit::test]
    fn date_pair_close_reopen_cancel_and_cold_recovery_never_submit(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(date_snapshot(), w, cx))
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            assert!(cell.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            w.input("11/29/2026", cx);
            w.click(date_id("time"), cx);
            w.input("14:05", cx);
            assert!(!cell.read(cx).pending());
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            assert!(!cell.read(cx).pending());
            let stored = cell.read(cx).wanted.clone().unwrap();
            let journal: Draft = serde_json::from_str(&stored).unwrap();
            assert_eq!(journal.kind, Some(ColumnKind::Date));
            assert!(!journal.failed);
            let pair: DateDraft = serde_json::from_str(&journal.value).unwrap();
            assert_eq!(
                (pair.date.as_str(), pair.time.as_str()),
                ("11/29/2026", "14:05")
            );
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(stored)), w, cx));
            w.render_frame(cx);
            assert!(!cell.read(cx).editing);
            assert!(w.try_find(date_id("editor")).is_none());
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some("11/29/2026"));
            assert_eq!(w.find(date_id("time")).value(), Some("14:05"));
            // The trigger closes the paired editor while preserving both fields.
            w.click(trigger(ids().1), cx);
            assert!(!cell.read(cx).editing);
            w.click(trigger(ids().1), cx);
            w.pointer_down(
                gpui_kit::point(gpui_kit::px(8.), gpui_kit::px(8.)),
                gpui_kit::MouseButton::Left,
                cx,
            );
            w.pointer_up(
                gpui_kit::point(gpui_kit::px(8.), gpui_kit::px(8.)),
                gpui_kit::MouseButton::Left,
                cx,
            );
            assert!(!cell.read(cx).editing);
            assert!(!cell.read(cx).pending());
            w.click(trigger(ids().1), cx);
            w.click(date_id("cancel"), cx);
            assert!(cell.read(cx).wanted.is_none());
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(!cell.read(cx).pending());
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some(""));
            assert_eq!(w.find(date_id("time")).value(), Some(""));
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_apply_enter_clear_and_failed_pair_keep_independent_fresh_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(date_snapshot(), w, cx))
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.click(date_id("time"), cx);
            w.input("14:05", cx);
            w.click(date_id("apply"), cx);
            assert!(cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).error.as_deref(),
                Some("Choose a date before adding a time.")
            );
            assert!(!cell.read(cx).pending());
            w.click(date_id("input"), cx);
            w.input("01/01/0000", cx);
            w.press("enter", cx);
            assert!(cell.read(cx).editing);
            assert_eq!(cell.read(cx).error.as_deref(), Some("Choose a valid date."));
            assert!(!cell.read(cx).pending());
            w.press("secondary-a", cx);
            w.input("11/29/2026", cx);
            w.click(date_id("time"), cx);
            w.press("secondary-a", cx);
            w.input("+1:05", cx);
            w.press("enter", cx);
            assert!(cell.read(cx).editing);
            assert_eq!(cell.read(cx).error.as_deref(), Some("Choose a valid time."));
            assert!(!cell.read(cx).pending());
            w.press("secondary-a", cx);
            w.input("14:05", cx);
            w.press("enter", cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).pending());
            assert_eq!(
                cell.read(cx).intent_preview,
                Some(CellValue::Date(Some(DateValue::new(
                    "2026-11-29".into(),
                    Some("14:05:00".into())
                ))))
            );
            let generation = cell.read(cx).intent_generation;
            w.click(trigger(ids().1), cx);
            w.click(date_id("input"), cx);
            w.press("secondary-a", cx);
            w.input("12/01/2026", cx);
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    serde_json::to_string(&DateDraft {
                        date: "11/29/2026".into(),
                        time: "14:05".into(),
                    })
                    .unwrap(),
                    1,
                    Err(EditError::DateClock),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(w.find(date_id("input")).value(), Some("12/01/2026"));
            let saved = cell.read(cx).wanted.clone().unwrap();
            let journal: Draft = serde_json::from_str(&saved).unwrap();
            assert!(!journal.failed);
            assert!(
                journal
                    .previous_failure
                    .as_ref()
                    .unwrap()
                    .reason
                    .as_deref()
                    .unwrap()
                    .contains("unambiguous Brisbane")
            );
            w.press("escape", cx);
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(saved)), w, cx));
            w.render_frame(cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).failed);
            w.click(trigger(ids().1), cx);
            w.click(date_id("cancel"), cx);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).failed_value.is_some());
            // A new explicit Apply owns the queued intent and clears the older failure.
            w.click(trigger(ids().1), cx);
            w.input("11/29/2026", cx);
            w.click(date_id("time"), cx);
            w.input("14:05", cx);
            w.click(date_id("apply"), cx);
            let generation = cell.read(cx).intent_generation;
            let accepted = CellValue::Date(Some(DateValue::new(
                "2026-11-29".into(),
                Some("14:05:00".into()),
            )));
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    cell.current_raw(cx),
                    1,
                    Ok(TypedCell {
                        column_id: ids().0,
                        item_id: ids().1,
                        revision: 2,
                        value: accepted,
                    }),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert!(
                w.find(trigger(ids().1))
                    .label()
                    .unwrap()
                    .contains("29 Nov, 2026 14:05 Brisbane")
            );
            assert!(!cell.read(cx).failed);
            w.click(trigger(ids().1), cx);
            w.click(date_id("clear"), cx);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Date(None)));
            let generation = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    serde_json::to_string(&DateDraft::default()).unwrap(),
                    2,
                    Ok(TypedCell {
                        column_id: ids().0,
                        item_id: ids().1,
                        revision: 3,
                        value: CellValue::Date(None),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert!(cell.read(cx).accepted_date().is_none());
            assert!(!cell.read(cx).pending());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_newer_queued_pair_owns_preview_and_failure_while_older_ack_advances_snapshot(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(date_snapshot(), w, cx))
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.input("11/29/2026", cx);
            w.click(date_id("apply"), cx);
            let first = cell.read(cx).intent_generation;
            w.click(trigger(ids().1), cx);
            w.press("secondary-a", cx);
            w.input("12/01/2026", cx);
            w.click(date_id("apply"), cx);
            assert_eq!(cell.read(cx).intent_requests.len(), 2);
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    first,
                    String::new(),
                    1,
                    Ok(TypedCell {
                        column_id: ids().0,
                        item_id: ids().1,
                        revision: 2,
                        value: CellValue::Date(Some(DateValue::new("2026-11-29".into(), None))),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert!(cell.read(cx).pending());
            assert!(!cell.read(cx).failed);
            assert!(
                w.find(trigger(ids().1))
                    .label()
                    .unwrap()
                    .contains("1 Dec, 2026")
            );
            w.click(trigger(ids().1), cx);
            w.press("secondary-a", cx);
            w.input("12/02/2026", cx);
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    first + 1,
                    serde_json::to_string(&DateDraft {
                        date: "12/01/2026".into(),
                        time: String::new(),
                    })
                    .unwrap(),
                    1,
                    Err(EditError::DateRange),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(w.find(date_id("input")).value(), Some("12/02/2026"));
            assert_eq!(cell.read(cx).accepted_date().unwrap().date, "2026-11-29");
            assert_eq!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .unwrap()
                    .reason
                    .as_deref(),
                Some("The Brisbane time falls outside the source UTC calendar.")
            );
            w.click(date_id("cancel"), cx);
            w.click(trigger(ids().1), cx);
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Desktop, false, false, cx)
            });
            w.render_frame(cx);
            // Input's frame is presentational; exercise its protected editor.
            let date = w.find(date_id("input")).value().unwrap().to_owned();
            let time = w.find(date_id("time")).value().unwrap().to_owned();
            w.click(date_id("input"), cx);
            w.input("ignored", cx);
            assert_eq!(w.find(date_id("input")).value(), Some(date.as_str()));
            w.click(date_id("time"), cx);
            w.input("ignored", cx);
            assert_eq!(w.find(date_id("time")).value(), Some(time.as_str()));
            assert_eq!(w.find(date_id("apply")).disabled(), Some(true));
            assert_eq!(w.find(date_id("clear")).disabled(), Some(true));
            assert_ne!(w.find(date_id("cancel")).disabled(), Some(true));
            w.click(date_id("cancel"), cx);
            assert_eq!(w.find(trigger(ids().1)).disabled(), Some(true));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_clear_queues_after_pending_value_even_when_accepted_cell_is_empty(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(date_snapshot(), w, cx))
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.input("11/29/2026", cx);
            w.click(date_id("apply"), cx);
            assert!(cell.read(cx).accepted_date().is_none());
            w.click(trigger(ids().1), cx);
            w.click(date_id("clear"), cx);
            assert_eq!(cell.read(cx).intent_requests.len(), 2);
            assert_eq!(cell.read(cx).intent_preview, Some(CellValue::Date(None)));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_cold_failed_pair_retry_preserves_independent_fresh_pair_and_dismiss(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    date_snapshot(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(date_snapshot(), w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let fresh = serde_json::to_string(&DateDraft {
            date: "12/02/2026".into(),
            time: "09:".into(),
        })
        .unwrap();
        let failure = serde_json::to_string(&DateDraft {
            date: "11/29/2026".into(),
            time: "14:05".into(),
        })
        .unwrap();
        cx.update_window(window, |_, w, cx| {
            let raw = serde_json::to_string(&Draft {
                kind: Some(ColumnKind::Date),
                value: fresh.clone(),
                revision: 1,
                failed: false,
                previous_failure: Some(RetainedValue {
                    value: failure.clone(),
                    revision: 1,
                    reason: Some("The Brisbane time falls outside the source UTC calendar.".into()),
                }),
                ..Default::default()
            })
            .unwrap();
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(raw)), w, cx));
            w.render_frame(cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).failed);
            assert_eq!(writes.get(), 0);
            w.click(format!("text-retry-{}-{}", ids().0, ids().1), cx);
            assert!(cell.read(cx).reading);
            assert_eq!(writes.get(), 0);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 1);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).accepted_date().is_none());
            assert_eq!(cell.read(cx).failed_value.as_ref().unwrap().value, failure);
            assert_eq!(cell.read(cx).unsubmitted.as_ref().unwrap().value, fresh);
            w.click(format!("text-dismiss-{}-{}", ids().0, ids().1), cx);
            assert!(!cell.read(cx).failed);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            assert_eq!(journal.kind, Some(ColumnKind::Date));
            assert_eq!(journal.value, fresh);
            assert!(!journal.failed && journal.previous_failure.is_none());
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some("12/02/2026"));
            assert_eq!(w.find(date_id("time")).value(), Some("09:"));
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_failed_apply_reopens_structured_pair_cold_and_cancel_retry_does_not_recreate_it(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    date_snapshot(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(date_snapshot(), w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        let stored = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(trigger(ids().1), cx);
                w.input("03/01/1992", cx);
                w.click(date_id("time"), cx);
                w.input("02:30:00", cx);
                w.press("enter", cx);
                let generation = cell.read(cx).intent_generation;
                cell.update(cx, |cell, cx| {
                    cell.finish_intent(
                        generation,
                        cell.current_raw(cx),
                        1,
                        Err(EditError::DateClock),
                        None,
                        w,
                        cx,
                    )
                });
                w.render_frame(cx);
                assert!(cell.read(cx).failed);
                assert!(cell.read(cx).accepted_date().is_none());
                assert!(!cell.read(cx).editing);
                w.click(trigger(ids().1), cx);
                assert_eq!(w.find(date_id("input")).value(), Some("03/01/1992"));
                assert_eq!(w.find(date_id("time")).value(), Some("02:30:00"));
                w.press("escape", cx);
                let stored = cell.read(cx).wanted.clone().unwrap();
                let journal: Draft = serde_json::from_str(&stored).unwrap();
                assert!(!journal.failed && journal.previous_failure.is_some());
                table.update(cx, |table, cx| {
                    table.columns.text.remove(&ids());
                    table.accept_columns(date_snapshot(), w, cx);
                });
                stored
            })
            .unwrap();
        drop(cell);
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(stored)), w, cx));
            w.render_frame(cx);
            assert!(!cell.read(cx).editing);
            assert!(w.try_find(date_id("editor")).is_none());
            assert!(cell.read(cx).failed);
            assert_eq!(writes.get(), 0);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some("03/01/1992"));
            assert_eq!(w.find(date_id("time")).value(), Some("02:30:00"));
            w.click(date_id("cancel"), cx);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).failed);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            assert!(journal.failed && journal.previous_failure.is_none());
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some(""));
            assert_eq!(w.find(date_id("time")).value(), Some(""));
            w.press("escape", cx);
            w.click(format!("text-retry-{}-{}", ids().0, ids().1), cx);
            assert!(cell.read(cx).reading);
            assert_eq!(writes.get(), 0);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 1);
            assert!(cell.read(cx).failed);
            assert!(cell.read(cx).unsubmitted.is_none());
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            assert!(journal.failed && journal.previous_failure.is_none());
            assert_eq!(
                journal.reason.as_deref(),
                Some("The server could not be reached. Retry when the connection is restored.")
            );
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some(""));
            assert_eq!(w.find(date_id("time")).value(), Some(""));
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_successful_different_final_value_keeps_structured_pair_until_cancel(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(date_snapshot(), w, cx))
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.input("11/29/2026", cx);
            w.click(date_id("time"), cx);
            w.input("14:05", cx);
            w.click(date_id("apply"), cx);
            let generation = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    cell.current_raw(cx),
                    1,
                    Ok(TypedCell {
                        column_id: ids().0,
                        item_id: ids().1,
                        revision: 2,
                        value: CellValue::Date(Some(DateValue::new(
                            "2026-12-01".into(),
                            Some("09:10:00".into()),
                        ))),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).unsubmitted.is_some());
            assert_eq!(cell.read(cx).accepted_date().unwrap().date, "2026-12-01");
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some("11/29/2026"));
            assert_eq!(w.find(date_id("time")).value(), Some("14:05"));
            w.click(date_id("cancel"), cx);
            assert!(cell.read(cx).wanted.is_none());
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some("12/01/2026"));
            assert_eq!(w.find(date_id("time")).value(), Some("09:10:00"));
            // Matching canonical HH:mm:ss acknowledges and releases a new pair.
            w.click(date_id("input"), cx);
            w.press("secondary-a", cx);
            w.input("11/29/2026", cx);
            w.click(date_id("time"), cx);
            w.press("secondary-a", cx);
            w.input("14:05", cx);
            w.press("enter", cx);
            let generation = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    cell.current_raw(cx),
                    2,
                    Ok(TypedCell {
                        column_id: ids().0,
                        item_id: ids().1,
                        revision: 3,
                        value: CellValue::Date(Some(DateValue::new(
                            "2026-11-29".into(),
                            Some("14:05:00".into()),
                        ))),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_stale_matching_ack_keeps_pair_when_a_newer_read_is_the_effective_accepted_value(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(date_snapshot(), w, cx))
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(ids().1), cx);
            w.input("11/29/2026", cx);
            w.click(date_id("time"), cx);
            w.input("14:05", cx);
            w.click(date_id("apply"), cx);
            let generation = cell.read(cx).intent_generation;
            table.update(cx, |table, cx| {
                let mut read = date_snapshot();
                read.cells[0].revision = 3;
                read.cells[0].value = CellValue::Date(Some(DateValue::new(
                    "2026-12-01".into(),
                    Some("09:10:00".into()),
                )));
                table.accept_columns(read, w, cx);
            });
            cell.update(cx, |cell, cx| {
                cell.finish_intent(
                    generation,
                    cell.current_raw(cx),
                    1,
                    Ok(TypedCell {
                        column_id: ids().0,
                        item_id: ids().1,
                        revision: 2,
                        value: CellValue::Date(Some(DateValue::new(
                            "2026-11-29".into(),
                            Some("14:05:00".into()),
                        ))),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(cell.read(cx).accepted_revision(), 3);
            assert_eq!(cell.read(cx).accepted_date().unwrap().date, "2026-12-01");
            assert_eq!(
                w.find(format!("number-total-g-a-{}", ids().0)).label(),
                Some("1 Dec, 2026")
            );
            assert!(cell.read(cx).unsubmitted.is_some());
            assert!(!cell.read(cx).failed);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some("11/29/2026"));
            assert_eq!(w.find(date_id("time")).value(), Some("14:05"));
            w.click(date_id("cancel"), cx);
            w.click(trigger(ids().1), cx);
            assert_eq!(w.find(date_id("input")).value(), Some("12/01/2026"));
            assert_eq!(w.find(date_id("time")).value(), Some("09:10:00"));
            w.click(date_id("cancel"), cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_panned_popover_clamps_to_mobile_and_narrow_desktop_and_keeps_actions_reachable(
        cx: &mut TestAppContext,
    ) {
        for (width, presentation) in [
            (360., UiPresentation::Mobile),
            (673., UiPresentation::Desktop),
        ] {
            let (window, table) = crate::groups::columns::tests::visit(cx);
            cx.simulate_window_resize(
                window,
                gpui_kit::size(gpui_kit::px(width), gpui_kit::px(888.)),
            );
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(presentation, cx);
                    table.accept_columns(date_snapshot(), w, cx);
                })
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.render_frame(cx);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(-244.),
                        gpui_kit::px(0.),
                    )),
                    cx,
                );
                let bounds = w.find(trigger(ids().1)).bounds();
                let frozen = w.find(format!("name-cell-{}", ids().1)).bounds();
                let point = gpui_kit::point(
                    (bounds.left() + gpui_kit::px(12.)).max(frozen.right() + gpui_kit::px(8.)),
                    bounds.center().y,
                );
                w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
                w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
                let panel = w.find(date_id("editor")).bounds();
                assert!(panel.left() >= gpui_kit::px(8.));
                assert!(panel.right() <= gpui_kit::px(width - 8.));
                assert!(panel.bottom() <= w.viewport_size().height - gpui_kit::px(8.));
                for action in ["apply", "clear", "cancel"] {
                    let bounds = w.find(date_id(action)).bounds();
                    assert!(bounds.left() >= panel.left() && bounds.right() <= panel.right());
                    if presentation.is_touch() {
                        assert!(bounds.size.height >= gpui_kit::px(44.));
                    }
                }
                assert!(
                    w.find(date_id("apply")).bounds().bottom()
                        < w.find(date_id("clear")).bounds().top()
                );
                assert!(
                    w.find(date_id("clear")).bounds().bottom()
                        < w.find(date_id("cancel")).bounds().top()
                );
                if !presentation.is_touch() {
                    assert_eq!(
                        w.find(date_id("input")).bounds().size.height,
                        gpui_kit::px(22.)
                    );
                    assert!(panel.size.height <= gpui_kit::px(245.));
                }
                assert_eq!(
                    w.find(date_id("input")).focused(),
                    Some(!presentation.is_touch())
                );
                w.click(date_id("input"), cx);
                if presentation.is_touch() {
                    assert!(w.find(date_id("picker")).visible());
                    w.click(date_id("picker-set"), cx);
                } else {
                    w.input("11/29/2026", cx);
                }
                w.click(date_id("cancel"), cx);
            })
            .unwrap();
        }
    }
    fn deliver(
        cell: &Entity<TextCell>,
        value: Option<&str>,
        revision: i64,
        w: &mut Window,
        cx: &mut App,
    ) {
        cell.update(cx, |cell, cx| {
            cell.request = None;
            cell.pending = None;
            cell.finish_save(
                Ok(TypedCell {
                    column_id: cell.column,
                    item_id: cell.item,
                    revision,
                    value: if cell.kind == ColumnKind::Number {
                        CellValue::Number(value.map(str::to_owned))
                    } else {
                        CellValue::Text(value.map(str::to_owned))
                    },
                }),
                None,
                w,
                cx,
            );
        });
    }
    #[gpui_kit::test]
    fn checkbox_rapid_choices_keep_latest_preview_and_only_latest_actual_failure(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(checkbox_snapshot(), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let (column, item) = ids();
        let checkbox = format!("cell-checkbox-{item}-{column}");
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(checkbox.clone()).checked(), Some(false));
            w.click(checkbox.clone(), cx);
            assert_eq!(w.find(checkbox.clone()).checked(), Some(true));
            assert!(cell.read(cx).wanted.is_none());
            assert!(!cell.read(cx).editing);
            assert_ne!(w.find(checkbox.clone()).disabled(), Some(true));
            w.click(checkbox.clone(), cx);
            assert_eq!(w.find(checkbox.clone()).checked(), Some(false));
            assert_eq!(cell.read(cx).intent_requests.len(), 2);
            assert!(cell.read(cx).pending());
            assert!(!table.read(cx).pending);
            let first = cell.read(cx).intent_generation - 1;
            cell.update(cx, |cell, cx| {
                cell.finish_checkbox(first, true, 1, Err(EditError::Transport), None, w, cx)
            });
            w.render_frame(cx);
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(w.find(checkbox.clone()).checked(), Some(false));
            w.click(checkbox.clone(), cx);
            cell.update(cx, |cell, cx| {
                cell.finish_checkbox(
                    first + 1,
                    false,
                    1,
                    Ok(TypedCell {
                        column_id: column,
                        item_id: item,
                        revision: 2,
                        value: CellValue::Checkbox(Some(false)),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            table.update(cx, |table, cx| {
                let mut read = checkbox_snapshot();
                read.cells[0].revision = 2;
                read.cells[0].value = CellValue::Checkbox(Some(false));
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(cell.read(cx).intent_requests.len(), 1);
            assert_eq!(w.find(checkbox.clone()).checked(), Some(true));
            assert_ne!(w.find(checkbox.clone()).disabled(), Some(true));
            assert!(!cell.read(cx).blocked);
            assert!(table.read(cx).is_busy(cx));
            assert!(table.update(cx, |table, cx| table.dismiss_top(w, cx)));
            assert_eq!(cell.read(cx).intent_requests.len(), 1);
            w.click(checkbox.clone(), cx);
            assert_eq!(cell.read(cx).intent_requests.len(), 2);
            let latest = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_checkbox(latest - 1, true, 1, Err(EditError::Transport), None, w, cx);
                cell.finish_checkbox(latest, false, 2, Err(EditError::Transport), None, w, cx);
            });
            w.render_frame(cx);
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).pending());
            assert_eq!(
                cell.read(cx).error.as_deref(),
                Some("The server could not be reached. Retry when the connection is restored.")
            );
            assert_eq!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Checkbox(Some(false))
            );
            let draft: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            assert_eq!(draft.kind, Some(ColumnKind::Checkbox));
            assert_eq!(draft.value, "false");
            assert!(draft.failed);
            assert_eq!(
                draft.reason.as_deref(),
                Some("The server could not be reached. Retry when the connection is restored.")
            );
            assert!(draft.previous_failure.is_none());
            w.click(checkbox.clone(), cx);
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).wanted.is_none());
            let generation = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_checkbox(
                    generation,
                    true,
                    2,
                    Err(EditError::InvalidDraft),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert!(cell.read(cx).failed);
            assert_eq!(
                cell.read(cx).error.as_deref(),
                Some("This change could not be saved. Your choice is retained.")
            );
            assert_eq!(cell.read(cx).failed_value.as_ref().unwrap().value, "true");
            assert_eq!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .unwrap()
                    .reason
                    .as_deref(),
                Some("This change could not be saved. Your choice is retained.")
            );
            assert!(w.try_find(input(item)).is_none());
            let saved = cell.read(cx).wanted.clone();
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(saved.clone()), w, cx)
            });
            w.render_frame(cx);
            assert_eq!(cell.read(cx).wanted, saved);
            assert_eq!(
                cell.read(cx).error.as_deref(),
                Some("This change could not be saved. Your choice is retained.")
            );
            assert!(!cell.read(cx).pending());
            assert!(
                w.find(format!("text-failure-{column}-{item}"))
                    .label()
                    .unwrap()
                    .contains("Your choice is retained.")
            );
            w.click(checkbox.clone(), cx);
            assert!(!cell.read(cx).failed);
            let generation = cell.read(cx).intent_generation;
            cell.update(cx, |cell, cx| {
                cell.finish_checkbox(
                    generation,
                    true,
                    2,
                    Ok(TypedCell {
                        column_id: column,
                        item_id: item,
                        revision: 3,
                        value: CellValue::Checkbox(Some(false)),
                    }),
                    None,
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(w.find(checkbox.clone()).checked(), Some(false));
            assert_eq!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Checkbox(Some(false))
            );
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).wanted.is_none());
            assert!(w.try_find(input(item)).is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn checkbox_pointer_blurs_other_editor_and_keyboard_space_toggles_without_enter_or_clear(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let checkbox_column = Uuid::from_u128(502);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut read = crate::groups::columns::tests::snapshot(160);
                let mut checkbox = read.columns[1].clone();
                checkbox.id = checkbox_column;
                checkbox.kind = ColumnKind::Checkbox;
                checkbox.title = "Checkbox".into();
                checkbox.position = 2;
                read.columns.push(checkbox);
                for id in [59, 61] {
                    read.cells.push(TypedCell {
                        column_id: checkbox_column,
                        item_id: Uuid::from_u128(id),
                        revision: 1,
                        value: CellValue::Checkbox(None),
                    });
                }
                table.accept_columns(read, w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(checkbox_column, item)].clone());
        let text_cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        let checkbox = format!("cell-checkbox-{item}-{checkbox_column}");
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(item), cx);
            w.input("Retain this text", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click(checkbox.clone(), cx);
            assert!(cell.read(cx).pending());
            assert_eq!(w.find(checkbox.clone()).checked(), Some(true));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(!text_cell.read(cx).editing);
            assert!(text_cell.read(cx).failed);
            assert_eq!(
                text_cell.read(cx).failed_value.as_ref().unwrap().value,
                "Retain this text"
            );
            // Pointer activation leaves no keyboard focus. Tab reaches this
            // same semantic Checkbox and Space is its activation key.
            for _ in 0..50 {
                if w.find(checkbox.clone()).focused() == Some(true) {
                    break;
                }
                w.press("tab", cx);
            }
            assert_eq!(w.find(checkbox.clone()).focused(), Some(true));
            let generation = cell.read(cx).intent_generation;
            for key in ["enter", "delete", "backspace"] {
                w.press(key, cx);
            }
            assert_eq!(cell.read(cx).intent_generation, generation);
            w.press("space", cx);
            assert_eq!(cell.read(cx).intent_generation, generation + 1);
            assert_eq!(w.find(checkbox.clone()).checked(), Some(true));
            cell.update(cx, |cell, cx| {
                cell.configure(UiPresentation::Mobile, false, false, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find(checkbox.clone()).disabled(), Some(true));
            assert!(w.find(checkbox.clone()).bounds().size.height >= gpui_kit::px(44.));
            w.click(checkbox.clone(), cx);
            assert_eq!(cell.read(cx).intent_generation, generation + 1);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn checkbox_cold_orphan_failure_retries_only_after_read_and_never_opens_text_editor(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (_, item) = ids();
        let column = Uuid::from_u128(902);
        let writes = Rc::new(Cell::new(0));
        let raw = serde_json::to_string(&Draft {
            kind: Some(ColumnKind::Checkbox),
            value: "false".into(),
            revision: 1,
            failed: true,
            item_name: "Ink".into(),
            column_title: "Checkbox".into(),
            ..Default::default()
        })
        .unwrap();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut schema = checkbox_snapshot();
                schema.columns.retain(|entry| entry.id != column);
                schema.cells.clear();
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    schema.clone(),
                    writes.clone(),
                );
                table.accept_columns(schema, w, cx);
                table.recover_stored_cells(
                    vec![session::StoredCellDraft {
                        item,
                        column,
                        value: raw,
                    }],
                    w,
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(w.try_find(input(item)).is_none());
            assert_eq!(writes.get(), 0);
            w.click(format!("text-retry-{column}-{item}"), cx);
            assert!(cell.read(cx).reading);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 0);
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).pending());
            w.click(format!("text-dismiss-{column}-{item}"), cx);
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).wanted.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn checkbox_retry_reads_before_saving_false_over_null_and_keeps_only_actual_failure(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::Cell, rc::Rc};
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    checkbox_snapshot(),
                    writes.clone(),
                );
                table.columns.text.clear();
                table.accept_columns(checkbox_snapshot(), w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            let raw = serde_json::to_string(&Draft {
                kind: Some(ColumnKind::Checkbox),
                value: "false".into(),
                revision: 1,
                failed: true,
                ..Default::default()
            })
            .unwrap();
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(raw)), w, cx));
            w.render_frame(cx);
            assert_eq!(writes.get(), 0);
            assert!(!cell.read(cx).editing);
            w.click(format!("text-retry-{column}-{item}"), cx);
            assert!(cell.read(cx).reading);
            assert_eq!(writes.get(), 0);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 1);
            assert_eq!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Checkbox(None)
            );
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).pending());
            assert_eq!(cell.read(cx).failed_value.as_ref().unwrap().value, "false");
            assert!(cell.read(cx).unsubmitted.is_none());
            assert!(w.try_find(input(item)).is_none());
            w.click(format!("text-dismiss-{column}-{item}"), cx);
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).wanted.is_none());
            assert_eq!(writes.get(), 1);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn number_cell_validates_raw_draft_trims_saves_canonical_ack_and_clears(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(crate::groups::columns::tests::number_snapshot(160), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(item), cx);
            w.input("1,000", cx);
            w.press("enter", cx);
            assert!(cell.read(cx).editing);
            assert!(!cell.read(cx).pending());
            assert_eq!(cell.read(cx).error.as_deref(), Some(NUMBER_ERROR));
            assert!(w.find(format!("cell-error-{column}-{item}")).visible());
            w.press("secondary-a", cx);
            w.input(" +001.2300 ", cx);
            w.press("enter", cx);
            assert!(cell.read(cx).saving);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert_eq!(journal.kind, Some(ColumnKind::Number));
            assert_eq!(journal.value, " +001.2300 ");
            deliver(&cell, Some("1.2300"), 2, w, cx);
            assert_eq!(cell.read(cx).accepted_number(), Some("1.2300"));
            w.click(trigger(item), cx);
            w.press("enter", cx);
            assert!(!cell.read(cx).pending());
            assert_eq!(cell.read(cx).accepted_revision(), 2);
            w.click(trigger(item), cx);
            w.press("secondary-a", cx);
            w.input("   ", cx);
            w.click("board-search-input", cx);
            assert!(cell.read(cx).saving);
            deliver(&cell, None, 3, w, cx);
            assert!(matches!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Number(None)
            ));
            assert!(!cell.read(cx).failed);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn number_scale_ack_then_same_revision_read_refreshes_total_without_replacing_fresh_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let mut read = crate::groups::columns::tests::number_snapshot(160);
        read.cells[0].value = CellValue::Number(Some("12.50".into()));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(read.clone(), w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("number-total-g-a-{column}")).label(),
                Some("12.50")
            );
            w.click(trigger(item), cx);
            w.press("secondary-a", cx);
            w.input("12.500", cx);
            w.press("enter", cx);
            assert!(cell.read(cx).saving);
            deliver(&cell, Some("12.500"), 2, w, cx);
            w.render_frame(cx);
            assert_eq!(cell.read(cx).accepted_number(), Some("12.500"));
            assert_eq!(cell.read(cx).accepted_revision(), 2);
            assert_eq!(
                w.find(format!("number-total-g-a-{column}")).label(),
                Some("12.500")
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click(trigger(item), cx);
            w.press("secondary-a", cx);
            w.input(" +0007.0000 ", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let raw = " +0007.0000 ";
            let journal = cell.read(cx).wanted.clone();
            assert!(journal.is_some());
            read.cells[0].revision = 2;
            table.update(cx, |table, cx| table.accept_columns(read.clone(), w, cx));
            w.render_frame(cx);
            let state = cell.read(cx);
            assert_eq!(state.accepted_number(), Some("12.50"));
            assert_eq!(state.accepted_revision(), 2);
            assert!(state.editing);
            assert_eq!(w.find(input(item)).value(), Some(raw));
            assert_eq!(state.wanted, journal);
            let draft: Draft = serde_json::from_str(state.wanted.as_deref().unwrap()).unwrap();
            assert_eq!(draft.kind, Some(ColumnKind::Number));
            assert_eq!(draft.value, raw);
            assert_eq!(draft.revision, 2);
            assert!(!draft.failed);
            assert_eq!(
                w.find(format!("number-total-g-a-{column}")).label(),
                Some("12.50")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn number_precision_failures_show_preservation_advice_and_retain_exact_raw_intent(
        cx: &mut TestAppContext,
    ) {
        for (error, raw, message) in [
            (
                EditError::NumberFormat,
                " +79228162514264337593543950336 ",
                NUMBER_FORMAT_ERROR,
            ),
            (
                EditError::NumberInexact,
                " 0.00000000000000000000000000001 ",
                NUMBER_INEXACT_ERROR,
            ),
        ] {
            let (window, table) = crate::groups::columns::tests::visit(cx);
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.accept_columns(crate::groups::columns::tests::number_snapshot(160), w, cx)
                });
            })
            .unwrap();
            cx.run_until_parked();
            let (column, item) = ids();
            let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(trigger(item), cx);
                w.input(raw, cx);
                w.press("enter", cx);
                assert!(cell.read(cx).saving);
                cell.update(cx, |cell, cx| {
                    cell.request = None;
                    cell.finish_save(Err(error), None, w, cx);
                });
                w.render_frame(cx);
                assert!(w.find(format!("text-failure-{column}-{item}")).visible());
                let state = cell.read(cx);
                assert!(state.failed);
                assert_eq!(state.error.as_deref(), Some(message));
                assert_eq!(state.accepted_number(), None);
                let draft: Draft = serde_json::from_str(state.wanted.as_deref().unwrap()).unwrap();
                assert_eq!(draft.kind, Some(ColumnKind::Number));
                assert_eq!(draft.value, raw);
                assert!(draft.failed);
                assert_eq!(draft.reason.as_deref(), Some(message));
                let saved = cell.read(cx).wanted.clone();
                cell.update(cx, |cell, cx| {
                    cell.finish_recovery(Ok(saved.clone()), w, cx)
                });
                assert_eq!(cell.read(cx).error.as_deref(), Some(message));
                assert_eq!(
                    cell.read(cx)
                        .failed_value
                        .as_ref()
                        .unwrap()
                        .reason
                        .as_deref(),
                    Some(message)
                );
                assert_eq!(cell.read(cx).wanted, saved);
                assert!(!cell.read(cx).editing);
                assert!(!cell.read(cx).pending());
            })
            .unwrap();
        }
    }
    #[gpui_kit::test]
    fn panned_number_failure_banner_keeps_retry_and_dismiss_inside_the_visible_board(
        cx: &mut TestAppContext,
    ) {
        for (width, presentation, inset) in [
            (360., UiPresentation::Mobile, 16.),
            (673., UiPresentation::Desktop, 24.),
        ] {
            let (window, table) = crate::groups::columns::tests::visit(cx);
            cx.simulate_window_resize(
                window,
                gpui_kit::size(gpui_kit::px(width), gpui_kit::px(888.)),
            );
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(presentation, cx);
                    table.accept_columns(
                        crate::groups::columns::tests::number_snapshot(160),
                        w,
                        cx,
                    );
                });
            })
            .unwrap();
            cx.run_until_parked();
            let (column, item) = ids();
            let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.render_frame(cx);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(-244.),
                        gpui_kit::px(0.),
                    )),
                    cx,
                );
                let bounds = w.find(trigger(item)).bounds();
                let frozen = w.find(format!("name-cell-{item}")).bounds();
                let point = gpui_kit::point(
                    (bounds.left() + gpui_kit::px(12.)).max(frozen.right() + gpui_kit::px(8.)),
                    bounds.center().y,
                );
                w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
                w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
                w.input("0.00000000000000000000000000001", cx);
                w.press("enter", cx);
                cell.update(cx, |cell, cx| {
                    cell.request = None;
                    cell.finish_save(Err(EditError::NumberInexact), None, w, cx);
                });
                w.render_frame(cx);
                let viewport = w.find("content-scroll").bounds();
                let notice = w.find(format!("text-failure-{column}-{item}")).bounds();
                assert_eq!(notice.left(), viewport.left() + gpui_kit::px(inset));
                assert!(notice.right() <= viewport.right());
                for action in ["text-retry", "text-dismiss"] {
                    let bounds = w.find(format!("{action}-{column}-{item}")).bounds();
                    assert!(bounds.left() >= viewport.left());
                    assert!(bounds.right() <= viewport.right());
                    if presentation.is_touch() {
                        assert!(bounds.size.height >= gpui_kit::px(44.));
                    }
                }
                w.click(format!("text-retry-{column}-{item}"), cx);
                assert!(cell.read(cx).reading);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert!(cell.read(cx).failed);
                assert!(!cell.read(cx).reading);
                let alert = w.find("cell-retry-read-error");
                assert_eq!(
                    alert.label(),
                    Some("The server could not be reached. Retry when the connection is restored.")
                );
                let viewport = w.find("content-scroll").bounds();
                let retained = w.find(format!("text-failure-{column}-{item}"));
                assert_eq!(alert.bounds().left(), viewport.left() + gpui_kit::px(inset));
                assert!(alert.bounds().right() <= viewport.right());
                assert!(alert.bounds().bottom() <= retained.bounds().top());
                let expected_height = if presentation.is_touch() { 56. } else { 41. };
                assert!(
                    (alert.bounds().size.height - gpui_kit::px(expected_height)).abs()
                        <= gpui_kit::px(1.)
                );
                assert!(
                    (retained.bounds().top() - alert.bounds().bottom() - gpui_kit::px(12.)).abs()
                        <= gpui_kit::px(1.)
                );
                assert!(retained.label().unwrap().contains(NUMBER_INEXACT_ERROR));
                let journal: Draft =
                    serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
                assert_eq!(journal.reason.as_deref(), Some(NUMBER_INEXACT_ERROR));
                w.click(format!("text-dismiss-{column}-{item}"), cx);
                assert!(!cell.read(cx).failed);
                assert!(cell.read(cx).failed_value.is_none());
                assert!(w.find("cell-retry-read-error").visible());
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn retry_read_alert_survives_success_and_refresh_but_not_a_new_visit_or_actor(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        let original = serde_json::to_string(&Draft {
            value: "Retained value".into(),
            revision: 1,
            failed: true,
            reason: Some("The original save was rejected.".into()),
            ..Default::default()
        })
        .unwrap();
        cx.update_window(window, |_, w, cx| {
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(original.clone())), w, cx)
            });
            w.render_frame(cx);
            assert!(w.try_find("cell-retry-read-error").is_none());
            w.click(format!("text-retry-{column}-{item}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(cell.read(cx).wanted.as_deref(), Some(original.as_str()));
            assert!(w.find("cell-retry-read-error").visible());
            assert!(
                w.find(format!("text-failure-{column}-{item}"))
                    .label()
                    .unwrap()
                    .contains("The original save was rejected.")
            );
            let mut read = crate::groups::columns::tests::snapshot(160);
            read.cells[0].value = CellValue::Text(Some("Retained value".into()));
            let binding =
                session::Session::with_column_snapshot_for_tests(table.read(cx).read.clone(), read);
            cell.update(cx, |cell, _| cell.binding = binding.clone());
            table.update(cx, |table, _| table.binding = binding);
            w.click(format!("text-retry-{column}-{item}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).wanted.is_none());
            assert!(w.find("cell-retry-read-error").visible());
            table.update(cx, |table, cx| table.reload(w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("cell-retry-read-error").visible());
        })
        .unwrap();
        let (other_window, _) = crate::groups::columns::tests::visit(cx);
        cx.update_window(other_window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("cell-retry-read-error").is_none());
        })
        .unwrap();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut read = crate::groups::columns::tests::snapshot(160);
                read.actor_id = Uuid::from_u128(701);
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert!(w.try_find("cell-retry-read-error").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn stale_checkbox_retry_read_cannot_publish_a_board_alert_for_a_newer_choice(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(checkbox_snapshot(), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            let raw = serde_json::to_string(&Draft {
                kind: Some(ColumnKind::Checkbox),
                value: "false".into(),
                revision: 1,
                failed: true,
                reason: Some("The original choice was rejected.".into()),
                ..Default::default()
            })
            .unwrap();
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(raw)), w, cx));
            w.render_frame(cx);
            w.click(format!("text-retry-{column}-{item}"), cx);
            assert!(cell.read(cx).reading);
            w.click(format!("cell-checkbox-{item}-{column}"), cx);
            assert_eq!(cell.read(cx).intent_generation, 1);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("cell-retry-read-error").is_none());
            assert!(cell.read(cx).failed);
            assert_eq!(cell.read(cx).failed_value.as_ref().unwrap().value, "true");
            assert!(!cell.read(cx).pending());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn number_cell_recovery_keeps_kind_raw_failure_and_independent_fresh_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (_, item) = ids();
        let orphan = Uuid::from_u128(950);
        let raw = serde_json::to_string(&Draft {
            kind: Some(ColumnKind::Number),
            value: " +.2500 ".into(),
            revision: 1,
            failed: false,
            reason: None,
            previous_failure: Some(RetainedValue {
                value: "79228162514264337593543950336".into(),
                revision: 1,
                reason: Some(NUMBER_FORMAT_ERROR.into()),
            }),
            item_name: "Ink".into(),
            column_title: "Numbers".into(),
        })
        .unwrap();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.recover_stored_cells(
                    vec![session::StoredCellDraft {
                        item,
                        column: orphan,
                        value: raw,
                    }],
                    w,
                    cx,
                )
            });
            let cell = table.read(cx).columns.text[&(orphan, item)].clone();
            assert_eq!(cell.read(cx).kind, ColumnKind::Number);
            assert!(cell.read(cx).accepted.is_none());
            assert_eq!(cell.read(cx).error.as_deref(), Some(NUMBER_FORMAT_ERROR));
            w.render_frame(cx);
            w.click(format!("text-dismiss-{orphan}-{item}"), cx);
            let draft: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert_eq!(draft.kind, Some(ColumnKind::Number));
            assert_eq!(draft.value, " +.2500 ");
            assert!(draft.reason.is_none());
            assert!(draft.previous_failure.is_none());
            let mut read = crate::groups::columns::tests::number_snapshot(160);
            read.columns[1].id = orphan;
            for cell in &mut read.cells {
                cell.column_id = orphan;
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.click(format!("text-cell-{orphan}-{item}"), cx);
            assert_eq!(
                w.find(format!("text-input-{orphan}-{item}")).value(),
                Some(" +.2500 ")
            );
            w.press("escape", cx);
            assert_eq!(cell.read(cx).kind, ColumnKind::Number);
            assert!(!cell.read(cx).failed);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn number_fresh_validation_keeps_failed_reason_in_banner_and_cold_journal(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(crate::groups::columns::tests::number_snapshot(160), w, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            let raw = serde_json::to_string(&Draft {
                kind: Some(ColumnKind::Number),
                value: "0.00000000000000000000000000001".into(),
                revision: 1,
                failed: true,
                reason: Some(NUMBER_INEXACT_ERROR.into()),
                ..Default::default()
            })
            .unwrap();
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(raw)), w, cx));
            w.render_frame(cx);
            w.click(trigger(item), cx);
            w.input("1,234", cx);
            w.press("enter", cx);
            assert_eq!(cell.read(cx).error.as_deref(), Some(NUMBER_ERROR));
            assert!(w.find(format!("cell-error-{column}-{item}")).visible());
            let notice = w.find(format!("text-failure-{column}-{item}"));
            assert!(notice.label().unwrap().contains(NUMBER_INEXACT_ERROR));
            assert!(!notice.label().unwrap().contains(NUMBER_ERROR));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let raw = cell.read(cx).wanted.clone().unwrap();
            let draft: Draft = serde_json::from_str(&raw).unwrap();
            assert_eq!(draft.value, "1,234");
            assert!(draft.reason.is_none());
            assert_eq!(
                draft.previous_failure.as_ref().unwrap().reason.as_deref(),
                Some(NUMBER_INEXACT_ERROR)
            );
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(raw.clone())), w, cx)
            });
            w.render_frame(cx);
            assert_eq!(cell.read(cx).wanted.as_deref(), Some(raw.as_str()));
            assert_eq!(w.find(input(item)).value(), Some("1,234"));
            assert_eq!(cell.read(cx).error.as_deref(), Some(NUMBER_INEXACT_ERROR));
            assert!(!cell.read(cx).pending());
            w.press("escape", cx);
            let failed: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_deref().unwrap()).unwrap();
            assert!(failed.failed);
            assert_eq!(failed.reason.as_deref(), Some(NUMBER_INEXACT_ERROR));
            assert_eq!(failed.value, "0.00000000000000000000000000001");
            w.click(format!("text-dismiss-{column}-{item}"), cx);
            assert!(cell.read(cx).wanted.is_none());
            assert!(cell.read(cx).failed_value.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn number_error_panel_wraps_below_the_editor_and_occludes_the_following_cell(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(673.), gpui_kit::px(888.)),
        );
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let groups = serde_json::from_value(serde_json::json!([{"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[{"id":Uuid::from_u128(59),"title":"Ink","revision":1},{"id":Uuid::from_u128(61),"title":"Sketch","revision":1}]}])).unwrap();
                table.read = MainTableRead::from_response(groups,7,1,true,true).unwrap();
                table.mount(w,cx);
                table.accept_columns(crate::groups::columns::tests::number_snapshot(160),w,cx);
            });
        }).unwrap();
        cx.run_until_parked();
        let (column, item) = ids();
        let other = Uuid::from_u128(61);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(-10_000.),
                    gpui_kit::px(0.),
                )),
                cx,
            );
            w.click(trigger(item), cx);
            w.input("1,234", cx);
            w.press("enter", cx);
            let input = w.find(input(item)).bounds();
            let error = w.find(format!("cell-error-{column}-{item}")).bounds();
            assert_eq!(error.size.width, gpui_kit::px(240.));
            assert_eq!(error.left(), input.left());
            assert!(error.top() >= input.bottom());
            assert!(error.top() - input.bottom() <= gpui_kit::px(4.));
            let point = w.find(trigger(other)).bounds().center();
            assert!(point.x >= error.left() && point.x <= error.right());
            assert!(point.y >= error.top() && point.y <= error.bottom());
            w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
            assert!(
                table.read(cx).columns.text[&(column, item)]
                    .read(cx)
                    .editing
            );
            assert!(
                !table.read(cx).columns.text[&(column, other)]
                    .read(cx)
                    .editing
            );
            assert!(w.try_find(format!("text-input-{column}-{other}")).is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_preserves_whitespace_cancels_and_clears_through_keyboard(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(item), cx);
            w.input("  draft  ", cx);
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(cell.read(cx).accepted_text(), "");
            w.click(trigger(item), cx);
            w.input("  accepted  ", cx);
            assert!(
                cell.read(cx).editing,
                "editing={}, value={:?}, blocked={}, editable={}, loaded={}",
                cell.read(cx).editing,
                cell.read(cx).input.read(cx).value(),
                cell.read(cx).blocked,
                cell.read(cx).editable,
                cell.read(cx).loaded
            );
            assert_eq!(
                cell.read(cx).input.read(cx).value().as_ref(),
                "  accepted  "
            );
            w.press("enter", cx);
            assert!(
                cell.read(cx).saving,
                "editing={}, value={:?}, failed={}, error={:?}",
                cell.read(cx).editing,
                cell.read(cx).input.read(cx).value(),
                cell.read(cx).failed,
                cell.read(cx).error
            );
            assert!(!cell.read(cx).editing);
            deliver(&cell, Some("  accepted  "), 2, w, cx);
            w.render_frame(cx);
            assert_eq!(cell.read(cx).accepted_text(), "  accepted  ");
            let read = table.read(cx).read.clone();
            table.update(cx, |table, _| {
                table.binding = session::Session::with_snapshot_for_tests(read)
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(item), cx);
            w.press("secondary-a", cx);
            w.press("backspace", cx);
            w.press("enter", cx);
            assert!(cell.read(cx).saving);
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "");
            deliver(&cell, None, 3, w, cx);
            w.render_frame(cx);
            assert_eq!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Text(None)
            );
            assert!(!cell.read(cx).editing);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_failed_save_keeps_intent_and_other_cell_usable(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let other = Uuid::from_u128(61);
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(item), cx);
            w.input("  retained  ", cx);
            w.click(trigger(other), cx);
            assert!(!table.read(cx).pending);
            assert_eq!(w.find(input(other)).focused(), Some(true));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(
                cell.read(cx).failed,
                "editing={},saving={},reading={},value={:?},editable={},blocked={}",
                cell.read(cx).editing,
                cell.read(cx).saving,
                cell.read(cx).reading,
                cell.read(cx).input.read(cx).value(),
                cell.read(cx).editable,
                cell.read(cx).blocked
            );
            assert!(!cell.read(cx).saving);
            assert_eq!(cell.read(cx).accepted_text(), "");
            let stored = cell.read(cx).stored.clone().unwrap();
            let retained: Draft = serde_json::from_str(&stored).unwrap();
            assert_eq!(retained.value, "  retained  ");
            assert!(retained.failed);
            assert_eq!(
                retained.reason.as_deref(),
                Some("The server could not be reached. Retry when the connection is restored.")
            );
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(stored.clone())), w, cx)
            });
            assert_eq!(cell.read(cx).error, retained.reason);
            assert_eq!(cell.read(cx).wanted.as_deref(), Some(stored.as_str()));
            assert!(!cell.read(cx).editing);
            assert!(!cell.read(cx).pending());
            assert_eq!(w.find(input(other)).focused(), Some(true));
            w.click(format!("text-retry-{column}-{item}"), cx);
            assert!(cell.read(cx).reading);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).saving);
            assert_eq!(
                cell.read(cx).input.read(cx).value().as_ref(),
                "  retained  "
            );
            w.click(format!("text-dismiss-{column}-{item}"), cx);
            assert!(!cell.read(cx).failed);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_reopens_retained_draft_and_failed_intent_without_replay(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            let raw = serde_json::to_string(&Draft {
                value: "  recovered  ".into(),
                revision: 1,
                failed: false,
                previous_failure: None,
                ..Default::default()
            })
            .unwrap();
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(raw)), w, cx));
            w.render_frame(cx);
            assert_eq!(w.find(input(item)).value(), Some("  recovered  "));
            cell.update(cx, |cell, cx| {
                cell.sync(
                    &TypedCell {
                        column_id: column,
                        item_id: item,
                        revision: 2,
                        value: CellValue::Text(Some("Peer value".into())),
                    },
                    "Notes",
                    "Ink",
                    &[],
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(w.find(input(item)).value(), Some("  recovered  "));
            w.press("escape", cx);
            let raw = serde_json::to_string(&Draft {
                value: "failed intent".into(),
                revision: 1,
                failed: true,
                previous_failure: None,
                ..Default::default()
            })
            .unwrap();
            assert!(!raw.contains("\"reason\""));
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(raw)), w, cx));
            w.render_frame(cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).pending());
            assert!(cell.read(cx).request.is_none());
            assert_eq!(cell.read(cx).error.as_deref(), Some(RETAINED_FAILURE));
            assert!(
                cell.read(cx)
                    .failed_value
                    .as_ref()
                    .unwrap()
                    .reason
                    .is_none()
            );
            assert!(w.find(format!("text-retry-{column}-{item}")).visible());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_corrupt_or_unavailable_local_storage_does_not_block_server_submission(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some("corrupt bytes".into())), w, cx)
            });
            w.render_frame(cx);
            assert_ne!(w.find(trigger(item)).disabled(), Some(true));
            assert_eq!(cell.read(cx).stored.as_deref(), Some("corrupt bytes"));
            let unknown =
                r#"{"value":"Original","revision":1,"failed":true,"future_reason":"preserve me"}"#;
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some(unknown.into())), w, cx)
            });
            assert!(cell.read(cx).unreadable);
            assert_eq!(cell.read(cx).stored.as_deref(), Some(unknown));
            assert_eq!(cell.read(cx).wanted.as_deref(), Some(unknown));
            w.click(trigger(item), cx);
            w.input("Replacement", cx);
            cell.update(cx, |cell, _| cell.storage_failed = true);
            w.press("enter", cx);
            assert!(cell.read(cx).saving);
            assert!(cell.read(cx).request.is_some());
            cell.update(cx, |cell, cx| {
                cell.request = None;
                cell.saving = false;
                cell.failed = false;
                cell.finish_recovery(Err(()), w, cx);
            });
            w.render_frame(cx);
            w.click(trigger(item), cx);
            assert!(cell.read(cx).editing);
            cell.read(cx)
                .input
                .clone()
                .update(cx, |input, cx| input.set_value("😀".repeat(50_001), w, cx));
            w.press("enter", cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).saving);
            assert!(cell.read(cx).request.is_some());
            cell.update(cx, |cell, cx| {
                cell.request = None;
                cell.finish_save(Err(EditError::InvalidDraft), None, w, cx);
            });
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).input.read(cx).value().encode_utf16().count(),
                100_002
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_fresh_draft_escape_and_retry_keep_the_original_failed_intent(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            let raw = serde_json::to_string(&Draft {
                value: "Original failed text".into(),
                revision: 1,
                failed: true,
                previous_failure: None,
                reason: Some(
                    "The server could not be reached. Retry when the connection is restored."
                        .into(),
                ),
                ..Default::default()
            })
            .unwrap();
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(raw)), w, cx));
            w.render_frame(cx);
            w.click(trigger(item), cx);
            assert_eq!(w.find(input(item)).value(), Some(""));
            w.input("Fresh draft", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert_eq!(journal.value, "Fresh draft");
            assert!(!journal.failed);
            assert!(journal.reason.is_none());
            assert_eq!(
                journal.previous_failure.as_ref().unwrap().reason.as_deref(),
                Some("The server could not be reached. Retry when the connection is restored.")
            );
            assert_eq!(
                journal.previous_failure.unwrap().value,
                "Original failed text"
            );
            w.press("escape", cx);
            assert!(cell.read(cx).failed);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert!(journal.failed);
            assert_eq!(journal.value, "Original failed text");
            assert_eq!(
                journal.reason.as_deref(),
                Some("The server could not be reached. Retry when the connection is restored.")
            );
            w.click(format!("text-retry-{column}-{item}"), cx);
            assert!(cell.read(cx).reading);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).failed);
            assert_eq!(
                cell.read(cx).failed_value.as_ref().unwrap().value,
                "Original failed text"
            );
            assert!(!cell.read(cx).pending());
            assert_eq!(
                cell.read(cx).error.as_deref(),
                Some("Could not read the current value. Your draft is retained.")
            );
            let raw = cell.read(cx).wanted.clone();
            let failure: Draft = serde_json::from_str(raw.as_deref().unwrap()).unwrap();
            assert_eq!(
                failure.reason.as_deref(),
                Some("The server could not be reached. Retry when the connection is restored.")
            );
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(raw), w, cx));
            assert_eq!(
                cell.read(cx).error.as_deref(),
                Some("The server could not be reached. Retry when the connection is restored.")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_cold_orphan_failures_retry_without_writes_and_dismiss_keeps_fresh_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let missing_column = Uuid::from_u128(900);
        let missing_item = Uuid::from_u128(999);
        let active_column = Uuid::from_u128(501);
        let item = Uuid::from_u128(59);
        let unsubmitted_column = Uuid::from_u128(901);
        let writes = std::rc::Rc::new(std::cell::Cell::new(0));
        let missing_column_record = serde_json::to_string(&Draft {
            kind: None,
            value: "Independent unsubmitted text".into(),
            revision: 1,
            failed: false,
            reason: None,
            previous_failure: Some(RetainedValue {
                value: "Failed original text".into(),
                revision: 1,
                reason: None,
            }),
            item_name: "Captured Ink".into(),
            column_title: "Removed Notes".into(),
        })
        .unwrap();
        let missing_item_record = serde_json::to_string(&Draft {
            kind: None,
            value: "Another failed value".into(),
            revision: 2,
            failed: true,
            reason: None,
            previous_failure: None,
            item_name: "Archived Sketch".into(),
            column_title: "Notes".into(),
        })
        .unwrap();
        let only_draft = serde_json::to_string(&Draft {
            value: "Keep without a surrogate row".into(),
            revision: 1,
            failed: false,
            ..Default::default()
        })
        .unwrap();
        cx.update_window(window, |_, w, cx| {
            let read = table.read(cx).read.clone();
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    read,
                    crate::groups::columns::tests::snapshot(240),
                    writes.clone(),
                );
                table.recover_stored_cells(
                    vec![
                        session::StoredCellDraft {
                            item,
                            column: missing_column,
                            value: missing_column_record,
                        },
                        session::StoredCellDraft {
                            item: missing_item,
                            column: active_column,
                            value: missing_item_record,
                        },
                        session::StoredCellDraft {
                            item,
                            column: unsubmitted_column,
                            value: only_draft,
                        },
                    ],
                    w,
                    cx,
                );
            });
            w.render_frame(cx);
            let column_cell = table.read(cx).columns.text[&(missing_column, item)].clone();
            let item_cell = table.read(cx).columns.text[&(active_column, missing_item)].clone();
            assert!(column_cell.read(cx).accepted.is_none());
            assert!(item_cell.read(cx).accepted.is_none());
            assert!(
                !table
                    .read(cx)
                    .columns
                    .text
                    .contains_key(&(unsubmitted_column, item))
            );
            assert_eq!(column_cell.read(cx).name, "Captured Ink");
            assert_eq!(column_cell.read(cx).title, "Removed Notes");
            assert!(w.try_find(trigger(missing_item)).is_none());
            assert!(
                w.try_find(format!("text-cell-{missing_column}-{item}"))
                    .is_none()
            );
            assert!(
                w.find(format!("text-retry-{missing_column}-{item}"))
                    .visible()
            );
            assert!(
                w.find(format!("text-retry-{active_column}-{missing_item}"))
                    .visible()
            );
            w.click(format!("text-retry-{missing_column}-{item}"), cx);
            w.click(format!("text-retry-{active_column}-{missing_item}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 0);
            for id in [(missing_column, item), (active_column, missing_item)] {
                let cell = &table.read(cx).columns.text[&id];
                assert!(cell.read(cx).accepted.is_none());
                assert!(!cell.read(cx).saving);
                assert!(cell.read(cx).pending.is_none());
                assert!(
                    cell.read(cx)
                        .error
                        .as_ref()
                        .unwrap()
                        .contains("unavailable")
                );
            }
            w.click(format!("text-dismiss-{missing_column}-{item}"), cx);
            let cell = table.read(cx).columns.text[&(missing_column, item)].clone();
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).failed_value.is_none());
            let kept: Draft = serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert_eq!(kept.value, "Independent unsubmitted text");
            assert!(!kept.failed);
            assert!(kept.previous_failure.is_none());
            assert!(cell.read(cx).accepted.is_none());
            assert!(!cell.read(cx).editing);
            w.render_frame(cx);
            assert!(
                w.try_find(format!("text-retry-{missing_column}-{item}"))
                    .is_none()
            );
            let mut returned = crate::groups::columns::tests::snapshot(240);
            let mut column = returned.columns[1].clone();
            column.id = missing_column;
            column.title = "Removed Notes".into();
            column.position = 2;
            returned.columns.push(column);
            returned.cells.push(TypedCell {
                column_id: missing_column,
                item_id: item,
                revision: 1,
                value: CellValue::Text(None),
            });
            let read = table.read(cx).read.clone();
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_column_snapshot_for_tests(read, returned);
                table.load_columns(w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let cell = table.read(cx).columns.text[&(missing_column, item)].clone();
            assert!(cell.read(cx).accepted.is_some());
            assert!(!cell.read(cx).failed);
            w.click(format!("text-cell-{missing_column}-{item}"), cx);
            w.render_frame(cx);
            assert_eq!(
                cell.read(cx).input.read(cx).value().as_str(),
                "Independent unsubmitted text"
            );
            assert_eq!(writes.get(), 0);
        })
        .unwrap();
    }
}
