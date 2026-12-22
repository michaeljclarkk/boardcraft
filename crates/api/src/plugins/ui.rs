//! Native UI descriptions. The host resolves fields locally from the open item.
//! No plugin code runs in a client and these components perform no network I/O.
use serde::{Deserialize, Serialize};

/// Named contribution points on an installation's approved board.
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contributions {
    /// Section of the Item Card tab.
    pub item_panel: Option<Panel>,
    /// Shortcut to the approved board in its workspace.
    pub workspace_sidebar: Option<Entry>,
}

/// An authorized contribution, attributed to its installation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    /// Installation directory name.
    pub id: String,
    /// Components for this board.
    pub ui: Contributions,
}

/// One native button. The host supplies the board destination.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Visible shortcut name, up to 64 characters.
    pub label: String,
}

/// An ordered group of 1–16 components.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    /// Section heading, up to 64 characters.
    pub title: String,
    /// Read-only native content in display order.
    pub components: Vec<Component>,
}

/// Native content available in an item panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Component {
    /// Plain text, without markup or interpolation.
    Text {
        /// Up to 512 characters.
        text: String,
    },
    /// Label and current host value.
    Field {
        /// Up to 64 characters.
        label: String,
        /// Which authorized item value to display.
        source: Source,
    },
}

/// Context fields resolved on the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Active item title.
    ItemTitle,
    /// Name of the containing board.
    BoardName,
    /// Name of the item's group.
    GroupName,
}

impl Contributions {
    /// True for installations that do not request any native UI.
    pub fn is_empty(&self) -> bool {
        self.item_panel.is_none() && self.workspace_sidebar.is_none()
    }

    /// Check content limits before installing a manifest.
    pub fn is_valid(&self) -> bool {
        fn valid(value: &str, limit: usize) -> bool {
            !value.trim().is_empty()
                && value.chars().count() <= limit
                && !value.chars().any(char::is_control)
        }
        self.workspace_sidebar
            .as_ref()
            .is_none_or(|entry| valid(&entry.label, 64))
            && self.item_panel.as_ref().is_none_or(|panel| {
                valid(&panel.title, 64)
                    && (1..=16).contains(&panel.components.len())
                    && panel.components.iter().all(|component| match component {
                        Component::Text { text } => valid(text, 512),
                        Component::Field { label, .. } => valid(label, 64),
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_content_bounds() {
        let make = |components| Contributions {
            item_panel: Some(Panel {
                title: "Summary".into(),
                components,
            }),
            workspace_sidebar: Some(Entry {
                label: "Jobs".into(),
            }),
        };
        let text = Component::Text {
            text: "é".repeat(512),
        };
        assert!(make(vec![text.clone(); 16]).is_valid());
        assert!(!make(vec![text; 17]).is_valid());
        assert!(!make(vec![]).is_valid());
        for text in [" ".into(), "a\nb".into(), "é".repeat(513)] {
            assert!(!make(vec![Component::Text { text }]).is_valid());
        }
    }
}
