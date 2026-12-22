//! Public contracts for independently running, read-only Boardcraft plugins.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub mod automation;
pub mod ui;

/// Supported boardcraft.toml and HTTP protocol version.
pub const API_VERSION: u32 = 1;

/// Operator-installed boardcraft.toml. No secrets or grants belong here.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Name of the installation directory under custom_plugins.
    pub id: String,
    /// Must match [API_VERSION].
    pub api_version: u32,
    /// Requested capabilities, independently approved by the operator.
    pub permissions: Vec<Permission>,
    /// Native contributions rendered only on the granted board.
    #[serde(default)]
    pub ui: ui::Contributions,
    /// Templates offered in the board's automation builder.
    #[serde(default)]
    pub automations: Vec<automation::AutomationExtension>,
}

/// Independently grantable scopes on one board.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// Read active item and subitem titles.
    ReadTitles,
    /// Receive rename hints. Also requires [Permission::ReadTitles].
    WatchTitles,
    /// Present approved UI components.
    ContributeUi,
    /// Offer named blocks for host-executed automation rules.
    ContributeAutomations,
}

/// The title projection for a single authorised board.
#[derive(Debug, Serialize, Deserialize)]
pub struct BoardTitles {
    /// Board that was requested.
    pub board_id: Uuid,
    /// Active titles, including duplicates.
    pub titles: Vec<String>,
}

/// An item rename was committed. Reread [BoardTitles] for current values.
#[derive(Debug, Serialize, Deserialize)]
pub struct TitlesChanged {
    /// Board to refresh.
    pub board_id: Uuid,
}

/// GET this path for a [BoardTitles] snapshot.
pub fn titles_path(board: Uuid) -> String {
    format!("/extensions/v{API_VERSION}/boards/{board}/titles")
}

/// GET this path for server-sent [TitlesChanged] events.
pub fn events_path(board: Uuid) -> String {
    format!("/extensions/v{API_VERSION}/boards/{board}/events")
}
