//! One Rust application UI for desktop, browser and mobile. Screens own their
//! presentation state here; client shells supply transport and OS integration.
mod activity;
pub mod automation;
mod board_chrome;
mod board_search;
mod board_view;
mod developer_board;
mod global_search;
pub mod groups;
mod heading_drag;
mod home;
mod inbox;
mod item;
mod item_name;
mod item_value;
mod login;
pub mod media;
mod my_work;
mod navigation;
mod presentation;
mod quick_search;
pub mod session;
mod settings;
mod status_labels;
mod status_palette;
mod tab_bar;
pub mod workspace;
pub use activity::ActivityContent;
pub use board_chrome::{
    BoardFindDock, BoardHeader, BoardRow, BoardSelectionBar, BoardTabs, BoardToolbar,
};
pub use developer_board::{DeveloperBoard, NameFailureNotice};
pub use heading_drag::{HeadingDrag, SectionBounds};
pub use inbox::{InboxContent, InboxEvent, InboxSwipe, NotificationAction, NotificationFilter};
pub use item_name::{ItemNameAction, ItemNameEditor};
pub use login::{LoginForm, SignIn, SignInFailure, SignInSubmitted};
pub use presentation::UiPresentation;
pub use status_labels::{LabelEntry, STATUS_LABEL_COLORS, StatusLabelEditor, StatusLabelEvent};
pub use status_palette::StatusPalette;

/// The reference desktop's default Night palette (MobileTheme.Night).
/// Clients call this once after Kit initialization; screens resolve the
/// account's own server-side theme separately.
pub fn apply_board_theme(cx: &mut gpui_kit::App) {
    apply_desktop_dark_theme(true, cx);
}

fn apply_desktop_dark_theme(night: bool, cx: &mut gpui_kit::App) {
    use gpui_kit::{
        component::{Theme, ThemeMode},
        rgb,
    };
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        let (background, surface, raised, foreground, secondary, outline) = if night {
            (0x111111, 0x2c2c2c, 0x3b3b3b, 0xeeeeee, 0xaaaaaa, 0x636363)
        } else {
            (0x181b34, 0x30324e, 0x35384d, 0xd5d8df, 0x9699a6, 0x797e93)
        };
        let background = rgb(background).into();
        let surface = rgb(surface).into();
        let raised = rgb(raised).into();
        let foreground = rgb(foreground).into();
        let secondary = rgb(secondary).into();
        let outline = rgb(outline).into();
        let accent = rgb(0x0073ea).into();
        let selected = rgb(0x133774).into();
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
        theme.sidebar = surface;
        theme.sidebar_foreground = foreground;
        theme.sidebar_border = outline;
        theme.sidebar_accent = raised;
        theme.sidebar_accent_foreground = foreground;
        theme.accent = raised;
        theme.accent_foreground = foreground;
        theme.button = background;
        theme.button_foreground = foreground;
        theme.button_hover = raised;
        theme.button_active = surface;
        theme.primary = accent;
        theme.primary_foreground = rgb(0xffffff).into();
        theme.primary_hover = rgb(0x0060b9).into();
        theme.primary_active = rgb(0x0056a8).into();
        theme.button_primary = theme.primary;
        theme.button_primary_foreground = theme.primary_foreground;
        theme.button_primary_hover = theme.primary_hover;
        theme.button_primary_active = theme.primary_active;
        theme.secondary = surface;
        theme.secondary_foreground = foreground;
        theme.secondary_hover = raised;
        theme.secondary_active = surface;
        theme.selection = selected;
        theme.ring = accent;
        theme.caret = foreground;
        theme.link = rgb(if night { 0x86b7ff } else { 0x69a7ef }).into();
        theme.colors.list = background;
        theme.list_hover = raised;
        theme.list_active = selected;
        theme.list_active_border = accent;
        theme.tab_bar = background;
        theme.tab = background;
        theme.tab_active = background;
        theme.tab_active_foreground = foreground;
        theme.tab_foreground = secondary;
    });
}
