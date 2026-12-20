//! The account's template labels for a newly created Status column.
//!
//! A Status column keeps its own labels once created. This singleton only
//! supplies the initial names, colours and order when someone adds one.
use postgres::Transaction;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// One label in the account template.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusDefaultLabel {
    pub id: String,
    pub name: String,
    pub color: String,
}

impl StatusDefaultLabel {
    pub fn new(id: impl Into<String>, name: impl Into<String>, color: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            color: color.into(),
        }
    }
}

/// The accepted template and the revision a save replaces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusDefaults {
    pub revision: i64,
    pub labels: Vec<StatusDefaultLabel>,
}

#[derive(Debug)]
pub enum StatusDefaultsError {
    Conflict,
    Invalid,
}

pub fn read_status_defaults(db: &mut Transaction<'_>) -> Result<StatusDefaults, postgres::Error> {
    let row = db.query_one(
        "SELECT revision,labels FROM account_status_defaults WHERE id=1",
        &[],
    )?;
    let labels: String = row.get(1);
    Ok(StatusDefaults {
        revision: row.get(0),
        labels: serde_json::from_str(&labels).unwrap_or_default(),
    })
}

fn valid(labels: &[StatusDefaultLabel]) -> bool {
    if labels.is_empty() || labels.len() > 250 {
        return false;
    }
    let mut ids = HashSet::new();
    labels.iter().all(|label| {
        !label.id.is_empty()
            && label.id.len() <= 128
            && ids.insert(label.id.as_str())
            && !label.name.is_empty()
            && label.name.encode_utf16().count() <= 160
            && label.color.len() == 7
            && label.color.starts_with('#')
            && label.color[1..]
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
    })
}

pub fn save_status_defaults(
    db: &mut Transaction<'_>,
    expected_revision: i64,
    labels: &[StatusDefaultLabel],
) -> Result<StatusDefaults, StatusDefaultsError> {
    if !valid(labels) {
        return Err(StatusDefaultsError::Invalid);
    }
    let encoded = serde_json::to_string(labels).map_err(|_| StatusDefaultsError::Invalid)?;
    let row = db
        .query_opt(
            "UPDATE account_status_defaults
             SET revision=revision+1, labels=$2
             WHERE id=1 AND revision=$1
             RETURNING revision",
            &[&expected_revision, &encoded],
        )
        .map_err(|_| StatusDefaultsError::Invalid)?
        .ok_or(StatusDefaultsError::Conflict)?;
    Ok(StatusDefaults {
        revision: row.get(0),
        labels: labels.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_require_unique_ids_nonempty_names_and_hex_colours() {
        assert!(valid(&[
            StatusDefaultLabel::new("working", "Working on it", "#579bfc"),
            StatusDefaultLabel::new("done", "Done", "#00c875"),
        ]));
        assert!(!valid(&[]));
        assert!(!valid(&[StatusDefaultLabel::new(
            "", "Empty id", "#579bfc"
        )]));
        assert!(!valid(&[
            StatusDefaultLabel::new("same", "One", "#579bfc"),
            StatusDefaultLabel::new("same", "Two", "#00c875"),
        ]));
        assert!(!valid(&[StatusDefaultLabel::new("x", "", "#579bfc")]));
        assert!(!valid(&[StatusDefaultLabel::new("x", "Name", "#12345")]));
        assert!(!valid(&[StatusDefaultLabel::new("x", "Name", "579bfc0")]));
    }
}
