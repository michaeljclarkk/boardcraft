//! Typed column snapshots and scalar cell writes shared by native and browser clients.
use crate::EditError;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Text,
    Status,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardColumn {
    pub id: Uuid,
    pub title: String,
    pub kind: ColumnKind,
    pub position: i64,
    pub width: i64,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum CellValue {
    Text(Option<String>),
    Status(Option<String>),
}

impl<'de> Deserialize<'de> for CellValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            kind: ColumnKind,
            #[serde(deserialize_with = "Deserialize::deserialize")]
            value: Option<String>,
        }
        let value = Wire::deserialize(deserializer)?;
        Ok(match value.kind {
            ColumnKind::Text => Self::Text(value.value),
            ColumnKind::Status => Self::Status(value.value),
        })
    }
}

impl CellValue {
    pub fn kind(&self) -> ColumnKind {
        match self {
            Self::Text(_) => ColumnKind::Text,
            Self::Status(_) => ColumnKind::Status,
        }
    }
    pub fn content(&self) -> Option<&str> {
        match self {
            Self::Text(value) | Self::Status(value) => value.as_deref(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypedCell {
    pub column_id: Uuid,
    pub item_id: Uuid,
    pub revision: i64,
    pub value: CellValue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnTable {
    pub actor_id: Uuid,
    pub board_revision: i64,
    pub can_manage: bool,
    pub columns: Vec<BoardColumn>,
    pub cells: Vec<TypedCell>,
}

impl ColumnTable {
    pub fn checked(self) -> Result<Self, EditError> {
        let mut columns = HashMap::new();
        let mut cells = HashSet::new();
        if self.actor_id.is_nil()
            || self.board_revision < 1
            || self.columns.iter().any(|column| {
                column.id.is_nil()
                    || column.revision < 1
                    || !(48..=800).contains(&column.width)
                    || columns.insert(column.id, column.kind).is_some()
            })
            || self.cells.iter().any(|cell| {
                cell.item_id.is_nil()
                    || cell.revision < 1
                    || columns.get(&cell.column_id) != Some(&cell.value.kind())
                    || !cells.insert((cell.column_id, cell.item_id))
            })
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateColumn {
    pub id: Uuid,
    pub board_revision: i64,
    #[serde(default)]
    pub column_revision: i64,
    pub title: String,
    pub kind: ColumnKind,
    pub position: i64,
    pub width: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellEdit {
    pub revision: i64,
    pub value: CellValue,
}

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn read_columns(&self, board: Uuid) -> Result<ColumnTable, EditError> {
        let table: ColumnTable = crate::decode(
            self.authorize(
                self.http
                    .get(format!("{}/navigation/columns/{board}", self.origin())),
            )
            .call(),
        )?;
        table.checked()
    }
    /// Submit once. The returned snapshot includes the accepted column identity.
    pub fn create_column(
        &self,
        board: Uuid,
        input: &CreateColumn,
    ) -> Result<ColumnTable, EditError> {
        let table: ColumnTable = crate::decode(
            self.authorize(
                self.http
                    .post(format!("{}/navigation/columns/{board}", self.origin())),
            )
            .send_json(input),
        )?;
        let table = table.checked()?;
        if !table.columns.iter().any(|column| column.id == input.id) {
            return Err(EditError::Transport);
        }
        Ok(table)
    }
    /// The accepted value includes automatic effects; uncertain replies require a read.
    pub fn save_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: &CellEdit,
    ) -> Result<TypedCell, EditError> {
        let cell: TypedCell = crate::decode(
            self.authorize(self.http.put(format!(
                "{}/navigation/columns/{board}/{column}/{item}",
                self.origin()
            )))
            .send_json(edit),
        )?;
        if cell.column_id != column
            || cell.item_id != item
            || cell.revision < 1
            || cell.revision < edit.revision
            || cell.value.kind() != edit.value.kind()
        {
            return Err(EditError::Transport);
        }
        Ok(cell)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};
    #[test]
    fn typed_clear_requires_an_explicit_value_and_keeps_exact_text() {
        for kind in ["text", "status"] {
            let clear = json!({"revision":1,"value":{"kind":kind,"value":null}});
            let edit: CellEdit = from_value(clear.clone()).unwrap();
            assert_eq!(to_value(edit).unwrap(), clear);
            assert!(from_value::<CellEdit>(json!({"revision":1,"value":{"kind":kind}})).is_err());
        }
        let text = json!({"kind":"text","value":"  exact\n😀  "});
        assert_eq!(
            to_value(from_value::<CellValue>(text.clone()).unwrap()).unwrap(),
            text
        );
        assert!(from_value::<CellValue>(json!({"kind":"text","value":null,"extra":true})).is_err());
    }

    #[test]
    fn column_creation_defaults_to_replay_and_positive_revision_updates_definition() {
        let value = json!({"id":Uuid::from_u128(1),"board_revision":2,"title":"Notes","kind":"text","position":1,"width":160});
        let mut input: CreateColumn = from_value(value).unwrap();
        assert_eq!(input.column_revision, 0);
        input.column_revision = 3;
        assert_eq!(to_value(input).unwrap()["column_revision"], 3);
    }
}
