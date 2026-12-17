use boardcraft_mobile_edit_client::ThemePalette;
use gpui_kit::{
    App,
    component::{ActiveTheme, Theme, ThemeMode},
    px, rgb,
};

use crate::home::parse;

// These values are also the stored preference keys for existing accounts.
pub(crate) const CHOICES: [(&str, &str); 4] = [
    ("system", "Match system"),
    ("light", "Paper"),
    ("dark", "Ink"),
    ("night", "Dusk"),
];

pub(crate) fn view_lane_foreground() -> gpui_kit::Hsla {
    rgb(0xffffff).into()
}

/// The reference app's data-assigned person tints, stable for imported source identities.
pub(crate) fn view_person_tint(id: &str) -> gpui_kit::Hsla {
    let color = if id.starts_with("monday:")
        || id.starts_with("team:")
        || uuid::Uuid::try_parse(id).is_ok()
    {
        let colors = [0x8d4777, 0x22677b, 0x7952a2, 0x356d4b, 0x98502f, 0x365f9a];
        let hash = id.chars().fold(0u32, |hash, character| {
            hash.wrapping_mul(31).wrapping_add(character as u32)
        });
        colors[hash as usize % colors.len()]
    } else {
        match id {
            "owner" => 0xdea821,
            "member" => 0x1565c0,
            "support" => 0x5957d6,
            "viewer" => 0x26ada6,
            _ => 0xe8478c,
        }
    };
    rgb(color).into()
}

#[non_exhaustive]
pub(crate) struct MapPalette {
    pub land: gpui_kit::Hsla,
    pub water: gpui_kit::Hsla,
    pub vegetation: gpui_kit::Hsla,
    pub boundary: gpui_kit::Hsla,
    pub road: gpui_kit::Hsla,
    pub major_road: gpui_kit::Hsla,
    pub road_outline: gpui_kit::Hsla,
    pub text: gpui_kit::Hsla,
    pub pin: gpui_kit::Hsla,
    pub cluster: gpui_kit::Hsla,
    pub pin_foreground: gpui_kit::Hsla,
    pub pin_border: gpui_kit::Hsla,
    pub box_border: gpui_kit::Hsla,
    pub box_fill: gpui_kit::Hsla,
    pub settings_action: gpui_kit::Hsla,
    pub settings_action_foreground: gpui_kit::Hsla,
    pub notice_background: gpui_kit::Hsla,
    pub notice_border: gpui_kit::Hsla,
}

pub(crate) fn map_palette(cx: &App) -> MapPalette {
    let colors = if cx.theme().mode.is_dark() {
        [
            0x242b33, 0x152330, 0x2c3b33, 0x696171, 0x667580, 0xb39c71, 0x192129, 0xd2d8de,
        ]
    } else {
        [
            0xf2efe9, 0xaad3df, 0xcde3c1, 0xa9a0b0, 0xffffff, 0xf6d290, 0xc8bdae, 0x4d5559,
        ]
    };
    let [
        land,
        water,
        vegetation,
        boundary,
        road,
        major_road,
        road_outline,
        text,
    ] = colors.map(|color| rgb(color).into());
    MapPalette {
        land,
        water,
        vegetation,
        boundary,
        road,
        major_road,
        road_outline,
        text,
        pin: rgb(0x0073ea).into(),
        cluster: rgb(0x005aba).into(),
        pin_foreground: rgb(0xffffff).into(),
        pin_border: rgb(0xffffff).into(),
        box_border: rgb(0x3388ff).into(),
        box_fill: gpui_kit::hsla(0., 0., 1., 0.5),
        settings_action: rgb(0x1565c0).into(),
        settings_action_foreground: rgb(0xffffff).into(),
        notice_background: rgb(if cx.theme().mode.is_dark() {
            0x503e02
        } else {
            0xfceba1
        })
        .into(),
        notice_border: rgb(0xf59e0b).into(),
    }
}

pub(crate) fn choice_label(preference: &str) -> &'static str {
    CHOICES
        .iter()
        .find(|(key, _)| *key == preference)
        .map_or(CHOICES[0].1, |(_, label)| *label)
}

/// Apply the system default before the signed-in workspace loads its preference.
pub fn apply_board_theme(appearance: Option<bool>, cx: &mut App) {
    let light = appearance.unwrap_or_else(|| !ThemeMode::from(cx.window_appearance()).is_dark());
    let appearance = if light { "light" } else { "dark" };
    apply_palette(&ThemePalette::for_preference("system", appearance), cx);
}

pub(crate) fn apply_palette(palette: &ThemePalette, cx: &mut App) {
    let light = palette.mode == "light";
    let mode = if light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    if cx.theme().mode != mode {
        let font = cx.theme().font_family.clone();
        let mono_font = cx.theme().mono_font_family.clone();
        Theme::change(mode, None, cx);
        Theme::update(cx, |theme| {
            theme.font_family = font;
            theme.mono_font_family = mono_font;
        });
    }
    Theme::update(cx, |theme| {
        let background = parse(&palette.background);
        let chrome = parse(&palette.home_background);
        let surface = parse(&palette.surface);
        let raised = parse(&palette.raised);
        let foreground = parse(&palette.foreground);
        let secondary = parse(&palette.secondary);
        let outline = parse(&palette.outline);
        let accent = parse(&palette.accent);
        let selected = parse(&palette.selected);
        let (action, hover, active) = if palette.mode == "night" {
            (0xD3B4FF, 0xE1CBFF, 0xBC95F2)
        } else {
            (0xC5EF62, 0xD4F583, 0xAED747)
        };

        theme.radius = px(5.);
        theme.background = background;
        theme.foreground = foreground;
        theme.border = outline;
        theme.input = outline;
        theme.muted = surface;
        theme.muted_foreground = secondary;
        theme.group_box = surface;
        theme.group_box_foreground = foreground;
        theme.popover = surface;
        theme.popover_foreground = foreground;
        theme.sidebar = chrome;
        theme.sidebar_foreground = foreground;
        theme.sidebar_border = outline;
        theme.sidebar_accent = selected;
        theme.sidebar_accent_foreground = accent;
        theme.accent = raised;
        theme.accent_foreground = foreground;
        theme.button = background;
        theme.button_foreground = foreground;
        theme.button_hover = raised;
        theme.button_active = surface;
        theme.primary = accent;
        theme.primary_foreground = if light {
            rgb(0xFFFFFF).into()
        } else {
            rgb(0x1C2114).into()
        };
        theme.primary_hover = rgb(if light { 0x3B5410 } else { hover }).into();
        theme.primary_active = rgb(if light { 0x30450D } else { active }).into();
        theme.button_primary = rgb(action).into();
        theme.button_primary_foreground = rgb(0x1C2114).into();
        theme.button_primary_hover = rgb(hover).into();
        theme.button_primary_active = rgb(active).into();
        theme.secondary = surface;
        theme.secondary_foreground = foreground;
        theme.secondary_hover = raised;
        theme.secondary_active = surface;
        theme.selection = selected;
        theme.ring = accent;
        theme.caret = foreground;
        theme.link = parse(&palette.link);
        theme.colors.list = background;
        theme.list_hover = raised;
        theme.list_active = selected;
        theme.list_active_border = accent;
        theme.tab_bar = chrome;
        theme.tab = chrome;
        theme.tab_active = selected;
        theme.tab_active_foreground = accent;
        theme.tab_foreground = secondary;
    });
}
