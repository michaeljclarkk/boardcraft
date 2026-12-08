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
