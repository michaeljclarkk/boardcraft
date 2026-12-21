//! One Rust application UI for desktop, browser and mobile. Screens own their
//! presentation state here; client shells supply transport and OS integration.

/// The user-facing product name shared by every client surface.
pub const PRODUCT_NAME: &str = "Boardcraft";
/// The release version shared by the workspace clients.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The per-user application data directory used by native clients when they
/// choose a subdirectory of the platform data root.
pub const DATA_DIRECTORY: &str = "Boardcraft";

mod activity;
pub mod automation;
mod board_chrome;
mod board_search;
mod board_view;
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
mod name_failure_notice;
mod navigation;
pub mod notification_policy;
mod presentation;
mod quick_search;
pub mod session;
mod settings;
mod status_labels;
mod status_palette;
mod tab_bar;
mod theme;
pub mod workspace;
pub use activity::ActivityContent;
pub use board_chrome::{BoardFindDock, BoardHeader, BoardRow, BoardSelectionBar, BoardToolbar};
pub use heading_drag::{HeadingDrag, SectionBounds};
pub use inbox::{InboxContent, InboxEvent, InboxSwipe, NotificationAction, NotificationFilter};
pub use item_name::{ItemNameAction, ItemNameEditor};
pub use login::{LoginForm, SignIn, SignInFailure, SignInSubmitted};
pub use login::{SetupForm, SetupSubmitted};
pub(crate) use name_failure_notice::NameFailureNotice;
pub use presentation::UiPresentation;
pub use status_labels::{LabelEntry, STATUS_LABEL_COLORS, StatusLabelEditor, StatusLabelEvent};
pub use status_palette::StatusPalette;
pub use theme::apply_board_theme;
