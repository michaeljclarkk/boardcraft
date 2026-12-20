//! Pure draft-key policy shared by the native shells.
//!
//! Screens choose draft keys, so the key grammar and the mapping to a stored
//! JSON file name belong to the shared UI. A shell only chooses the
//! app-private, per-origin directory for a connection and performs the
//! filesystem I/O.

use uuid::Uuid;

/// The key is not one of the product draft keys or its identifiers are not
/// the exact canonical identifiers those keys require.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidDraftKey;

/// Validates a product draft key and returns the JSON file name stored under
/// the shell's per-origin draft directory.
///
/// Every key carries only canonical UUIDs for its identifiers. The file name
/// replaces the key's `:` separators with `-`; validation happens first so a
/// rejected key can never become a path component.
pub fn draft_file_name(key: &str) -> Result<String, InvalidDraftKey> {
    let (suffix, count) = if let Some(suffix) = key
        .strip_prefix("status-labels:")
        .or_else(|| key.strip_prefix("map-view:"))
        .or_else(|| key.strip_prefix("kanban-view:"))
        .or_else(|| key.strip_prefix("calendar-view:"))
        .or_else(|| key.strip_prefix("timeline-view:"))
        .or_else(|| key.strip_prefix("gantt-view:"))
        .or_else(|| key.strip_prefix("charts-view:"))
        .or_else(|| key.strip_prefix("chart-widgets:"))
        .or_else(|| key.strip_prefix("table-view:"))
        .or_else(|| key.strip_prefix("form-draft:"))
        .or_else(|| key.strip_prefix("form-response:"))
        .or_else(|| key.strip_prefix("conversation:"))
        .or_else(|| key.strip_prefix("item-files:"))
    {
        (suffix, 3)
    } else if let Some(suffix) = key
        .strip_prefix("cell:")
        .or_else(|| key.strip_prefix("extraction:"))
        .or_else(|| key.strip_prefix("dont-miss:"))
    {
        (suffix, 4)
    } else if let Some(suffix) = key.strip_prefix("column-files:") {
        (suffix, 4)
    } else if let Some(suffix) = key
        .strip_prefix("item-import:")
        .or_else(|| key.strip_prefix("item-entry:"))
        .or_else(|| key.strip_prefix("automation:"))
        .or_else(|| key.strip_prefix("workspace-chat:"))
        .or_else(|| key.strip_prefix("bulk-status:"))
    {
        (suffix, 2)
    } else if let Some(actor) = key
        .strip_prefix("profile-title:")
        .or_else(|| key.strip_prefix("personal:"))
        .or_else(|| key.strip_prefix("sidekick-personal:"))
        .or_else(|| key.strip_prefix("teams:"))
    {
        let id = Uuid::parse_str(actor).map_err(|_| InvalidDraftKey)?;
        if id.is_nil() || actor != id.to_string() {
            return Err(InvalidDraftKey);
        }
        (actor, 1)
    } else {
        return Err(InvalidDraftKey);
    };
    let parts: Vec<_> = suffix.split(':').collect();
    if parts.len() != count || parts.iter().any(|part| Uuid::parse_str(part).is_err()) {
        return Err(InvalidDraftKey);
    }
    Ok(format!("{}.json", key.replace(':', "-")))
}

/// The suffix of a pre-per-origin `status-labels:` draft file.
///
/// The legacy filename layout itself is owned by each shell because Windows
/// and Android stored it in different directories. Both shells derive the
/// file from this same key suffix and their connection port.
pub fn status_label_legacy_suffix(key: &str) -> Option<String> {
    Some(key.strip_prefix("status-labels:")?.replace(':', "-"))
}

/// Recovers the item and column from a stored cell draft's file name
/// (`cell-{actor}-{board}-{item}-{column}.json`).
///
/// Only the exact canonical identifiers written by [`draft_file_name`] are
/// accepted, so a foreign file in the same directory is ignored.
pub fn cell_draft_ids(file_name: &str, actor: Uuid, board: Uuid) -> Option<(Uuid, Uuid)> {
    let prefix = format!("cell-{actor}-{board}-");
    let suffix = file_name.strip_prefix(&prefix)?.strip_suffix(".json")?;
    let (item, column) = (suffix.get(..36)?, suffix.get(37..)?);
    if suffix.get(36..37) != Some("-") {
        return None;
    }
    let (Ok(item), Ok(column)) = (Uuid::parse_str(item), Uuid::parse_str(column)) else {
        return None;
    };
    if item.is_nil() || column.is_nil() || suffix != format!("{item}-{column}") {
        return None;
    }
    Some((item, column))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(prefix: &str, ids: &[Uuid]) -> String {
        let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
        format!("{prefix}:{}", ids.join(":"))
    }

    #[test]
    fn every_draft_key_family_maps_to_its_file_name() {
        let ids: Vec<Uuid> = (1..=5).map(Uuid::from_u128).collect();
        let three = [
            "status-labels",
            "map-view",
            "kanban-view",
            "calendar-view",
            "timeline-view",
            "gantt-view",
            "charts-view",
            "chart-widgets",
            "table-view",
            "form-draft",
            "form-response",
            "conversation",
            "item-files",
        ];
        for prefix in three {
            let key = key(prefix, &ids[..3]);
            let name = draft_file_name(&key).unwrap();
            assert_eq!(
                name,
                format!("{}-{}-{}-{}.json", prefix, ids[0], ids[1], ids[2])
            );
        }
        let four = ["cell", "extraction", "dont-miss", "column-files"];
        for prefix in four {
            let key = key(prefix, &ids[..4]);
            let name = draft_file_name(&key).unwrap();
            assert_eq!(
                name,
                format!(
                    "{}-{}-{}-{}-{}.json",
                    prefix, ids[0], ids[1], ids[2], ids[3]
                )
            );
        }
        let two = [
            "item-import",
            "item-entry",
            "automation",
            "workspace-chat",
            "bulk-status",
        ];
        for prefix in two {
            let key = key(prefix, &ids[..2]);
            let name = draft_file_name(&key).unwrap();
            assert_eq!(name, format!("{}-{}-{}.json", prefix, ids[0], ids[1]));
        }
        let one = ["profile-title", "personal", "sidekick-personal", "teams"];
        for prefix in one {
            let key = key(prefix, &ids[..1]);
            let name = draft_file_name(&key).unwrap();
            assert_eq!(name, format!("{}-{}.json", prefix, ids[0]));
        }
    }

    #[test]
    fn draft_keys_require_the_exact_identifier_count_and_canonical_uuids() {
        let ids: Vec<Uuid> = (1..=5).map(Uuid::from_u128).collect();
        assert_eq!(
            draft_file_name(&key("unknown", &ids[..2])),
            Err(InvalidDraftKey)
        );
        assert_eq!(
            draft_file_name(&key("cell", &ids[..3])),
            Err(InvalidDraftKey)
        );
        assert_eq!(
            draft_file_name(&key("cell", &ids[..5])),
            Err(InvalidDraftKey)
        );
        assert_eq!(
            draft_file_name(&key("map-view", &ids[..2])),
            Err(InvalidDraftKey)
        );
        assert_eq!(
            draft_file_name(&key("map-view", &ids[..4])),
            Err(InvalidDraftKey)
        );
        assert_eq!(
            draft_file_name(&key("item-entry", &ids[..1])),
            Err(InvalidDraftKey)
        );
        assert_eq!(
            draft_file_name(&key("item-entry", &ids[..3])),
            Err(InvalidDraftKey)
        );
        assert_eq!(
            draft_file_name(&key("profile-title", &[])),
            Err(InvalidDraftKey)
        );
        assert_eq!(
            draft_file_name(&key("profile-title", &ids[..2])),
            Err(InvalidDraftKey)
        );
        assert_eq!(draft_file_name("map-view:../draft"), Err(InvalidDraftKey));
        assert_eq!(draft_file_name("cell:../draft"), Err(InvalidDraftKey));
        assert_eq!(
            draft_file_name(&format!("map-view:{}:{}:{}", ids[0], ids[1], Uuid::nil())),
            Ok(format!(
                "map-view-{}-{}-{}.json",
                ids[0],
                ids[1],
                Uuid::nil()
            ))
        );
        assert_eq!(
            draft_file_name(&format!("profile-title:{}", Uuid::nil())),
            Err(InvalidDraftKey)
        );
        let actor = ids[0];
        assert_eq!(
            draft_file_name(&format!("teams:{}", actor.simple())),
            Err(InvalidDraftKey)
        );
        let hex_actor = Uuid::from_u128(0xabcdef);
        assert_eq!(
            draft_file_name(&format!("teams:{}", hex_actor.to_string().to_uppercase())),
            Err(InvalidDraftKey)
        );
        assert_eq!(
            draft_file_name(&format!("teams:{actor}")),
            Ok(format!("teams-{actor}.json"))
        );
        // Parts after the prefix still only require a parseable UUID, as before.
        assert_eq!(
            draft_file_name(&format!(
                "map-view:{}:{}:{}",
                actor.simple(),
                ids[1],
                ids[2]
            )),
            Ok(format!(
                "map-view-{}-{}-{}.json",
                actor.simple(),
                ids[1],
                ids[2]
            ))
        );
    }

    #[test]
    fn legacy_status_label_suffix_stays_on_the_status_label_family() {
        let suffix = format!(
            "{}:{}:{}",
            Uuid::from_u128(1),
            Uuid::from_u128(2),
            Uuid::from_u128(3)
        );
        assert_eq!(
            status_label_legacy_suffix(&format!("status-labels:{suffix}")),
            Some(suffix.replace(':', "-"))
        );
        assert_eq!(status_label_legacy_suffix(&format!("cell:{suffix}")), None);
        assert_eq!(
            status_label_legacy_suffix("status-labels:empty"),
            Some("empty".into())
        );
        assert_eq!(
            status_label_legacy_suffix("status-labels:"),
            Some(String::new())
        );
    }

    #[test]
    fn stored_cell_draft_file_names_return_their_exact_item_and_column() {
        let actor = Uuid::from_u128(11);
        let board = Uuid::from_u128(12);
        let item = Uuid::from_u128(13);
        let column = Uuid::from_u128(14);
        let name = format!("cell-{actor}-{board}-{item}-{column}.json");
        assert_eq!(cell_draft_ids(&name, actor, board), Some((item, column)));
        assert_eq!(cell_draft_ids(&name, Uuid::from_u128(99), board), None);
        assert_eq!(cell_draft_ids(&format!("{name}.bak"), actor, board), None);
        assert_eq!(
            cell_draft_ids(
                &format!("cell-{actor}-{board}-{item}-invalid.json"),
                actor,
                board
            ),
            None
        );
        assert_eq!(
            cell_draft_ids(
                &format!("cell-{actor}-{board}-{}-{column}.json", Uuid::nil()),
                actor,
                board
            ),
            None
        );
        assert_eq!(
            cell_draft_ids(
                &format!("cell-{actor}-{board}-{item}-{}.json", Uuid::nil()),
                actor,
                board
            ),
            None
        );
    }
}
