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
    Number,
    Checkbox,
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
    Number(Option<String>),
    Checkbox(Option<bool>),
}

impl<'de> Deserialize<'de> for CellValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            kind: ColumnKind,
            #[serde(deserialize_with = "Deserialize::deserialize")]
            value: serde_json::Value,
        }
        let value = Wire::deserialize(deserializer)?;
        match value.kind {
            ColumnKind::Text => serde_json::from_value(value.value).map(Self::Text),
            ColumnKind::Status => serde_json::from_value(value.value).map(Self::Status),
            ColumnKind::Number => serde_json::from_value(value.value).map(Self::Number),
            ColumnKind::Checkbox => serde_json::from_value(value.value).map(Self::Checkbox),
        }
        .map_err(serde::de::Error::custom)
    }
}

impl CellValue {
    pub fn kind(&self) -> ColumnKind {
        match self {
            Self::Text(_) => ColumnKind::Text,
            Self::Status(_) => ColumnKind::Status,
            Self::Number(_) => ColumnKind::Number,
            Self::Checkbox(_) => ColumnKind::Checkbox,
        }
    }
    pub fn content(&self) -> Option<&str> {
        match self {
            Self::Text(value) | Self::Status(value) | Self::Number(value) => value.as_deref(),
            Self::Checkbox(value) => value.map(|checked| if checked { "true" } else { "false" }),
        }
    }
}

/// Sum accepted plain decimal strings without rounding or a fixed aggregate limit.
/// The result retains the greatest fractional scale, including when it is zero.
pub fn sum_number_texts<'a>(values: impl IntoIterator<Item = &'a str>) -> String {
    let mut total = vec![0u8]; // Least significant digit first.
    let mut negative = false;
    let mut scale = 0;
    for value in values {
        let (value_negative, value) = value
            .strip_prefix('-')
            .map_or((false, value), |value| (true, value));
        let value_scale = value.split_once('.').map_or(0, |(_, part)| part.len());
        let mut digits: Vec<_> = value
            .bytes()
            .rev()
            .filter(|byte| *byte != b'.')
            .map(|byte| byte - b'0')
            .collect();
        if value_scale > scale {
            total.splice(0..0, std::iter::repeat_n(0, value_scale - scale));
            scale = value_scale;
        } else {
            digits.splice(0..0, std::iter::repeat_n(0, scale - value_scale));
        }
        while digits.len() > 1 && digits.last() == Some(&0) {
            digits.pop();
        }
        while total.len() > 1 && total.last() == Some(&0) {
            total.pop();
        }
        if negative == value_negative {
            let length = total.len().max(digits.len());
            total.resize(length, 0);
            let mut carry = 0;
            for (index, digit) in total.iter_mut().enumerate() {
                let sum = *digit + digits.get(index).copied().unwrap_or(0) + carry;
                *digit = sum % 10;
                carry = sum / 10;
            }
            if carry > 0 {
                total.push(carry);
            }
        } else {
            if total
                .len()
                .cmp(&digits.len())
                .then_with(|| total.iter().rev().cmp(digits.iter().rev()))
                == std::cmp::Ordering::Less
            {
                std::mem::swap(&mut total, &mut digits);
                negative = value_negative;
            }
            let mut borrow = 0i8;
            for (index, digit) in total.iter_mut().enumerate() {
                let difference =
                    *digit as i8 - digits.get(index).copied().unwrap_or(0) as i8 - borrow;
                *digit = difference.rem_euclid(10) as u8;
                borrow = i8::from(difference < 0);
            }
        }
        while total.len() > 1 && total.last() == Some(&0) {
            total.pop();
        }
        if total == [0] {
            negative = false;
        }
    }
    total.resize(total.len().max(scale + 1), 0);
    let mut result: String = total
        .iter()
        .rev()
        .map(|digit| char::from(b'0' + digit))
        .collect();
    if scale > 0 {
        result.insert(result.len() - scale, '.');
    }
    if negative {
        result.insert(0, '-');
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypedCell {
    pub column_id: Uuid,
    pub item_id: Uuid,
    pub revision: i64,
    pub value: CellValue,
}

impl TypedCell {
    pub fn checked(self) -> Result<Self, EditError> {
        if self.is_valid() {
            Ok(self)
        } else {
            Err(EditError::Transport)
        }
    }

    fn is_valid(&self) -> bool {
        !self.column_id.is_nil()
            && !self.item_id.is_nil()
            && self.revision > 0
            && match &self.value {
                CellValue::Number(Some(value)) => valid_number_text(value),
                _ => true,
            }
    }
}

fn valid_number_text(value: &str) -> bool {
    let negative = value.starts_with('-');
    let unsigned = value.strip_prefix('-').unwrap_or(value);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || whole.len() > 29
        || (whole.len() > 1 && whole.starts_with('0'))
        || fraction.len() > 28
        || unsigned.ends_with('.')
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return false;
    }
    whole
        .bytes()
        .chain(fraction.bytes())
        .try_fold(0u128, |coefficient, byte| {
            coefficient
                .checked_mul(10)?
                .checked_add((byte - b'0') as u128)
        })
        .is_some_and(|coefficient| {
            coefficient <= 79_228_162_514_264_337_593_543_950_335 && (!negative || coefficient != 0)
        })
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
                !cell.is_valid()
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
        let mut response = self
            .authorize(self.http.put(format!(
                "{}/navigation/columns/{board}/{column}/{item}",
                self.origin()
            )))
            .config()
            .http_status_as_error(false)
            .build()
            .send_json(edit)
            .map_err(crate::request_error)?;
        let status = response.status().as_u16();
        if status == 422 {
            return Err(read_validation_error(response.body_mut()));
        }
        if (400..600).contains(&status) {
            return Err(crate::request_error(ureq::Error::StatusCode(status)));
        }
        let cell: TypedCell = crate::decode(Ok(response))?;
        let cell = cell.checked()?;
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

#[cfg(not(target_family = "wasm"))]
fn read_validation_error(body: &mut ureq::Body) -> EditError {
    let body = body
        .with_config()
        .limit(128)
        .read_to_string()
        .unwrap_or_default();
    EditError::from_validation_body(&body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn native_validation_read_accepts_exact_limit_and_rejects_an_extra_byte() {
        let frame = r#"{"code":"number_inexact"}"#;
        let exact = format!("{frame}{}", " ".repeat(128 - frame.len()));
        assert_eq!(
            read_validation_error(&mut ureq::Body::builder().data(exact.clone())),
            EditError::NumberInexact
        );
        assert_eq!(
            read_validation_error(&mut ureq::Body::builder().data(format!("{exact} "))),
            EditError::InvalidDraft
        );
    }

    #[test]
    fn only_exact_bounded_validation_frames_receive_number_feedback() {
        assert_eq!(
            EditError::from_validation_body(r#"{"code":"number_format"}"#),
            EditError::NumberFormat
        );
        assert_eq!(
            EditError::from_validation_body(" { \"code\": \"number_inexact\" } "),
            EditError::NumberInexact
        );
        for body in [
            "",
            "null",
            "[]",
            "{}",
            "not json",
            r#"{"code":"unknown"}"#,
            r#"{"code":422}"#,
            r#"{"code":"number_format","message":"ignored"}"#,
            r#"{"code":"number_format","code":"number_inexact"}"#,
        ] {
            assert_eq!(
                EditError::from_validation_body(body),
                EditError::InvalidDraft,
                "{body}"
            );
        }
        let oversized = format!("{}{}", " ".repeat(128), r#"{"code":"number_inexact"}"#);
        assert_eq!(
            EditError::from_validation_body(&oversized),
            EditError::InvalidDraft
        );
    }
    #[test]
    fn typed_clear_requires_an_explicit_value_and_keeps_exact_text() {
        for kind in ["text", "status", "number", "checkbox"] {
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
    fn checkbox_payload_preserves_false_and_null_and_rejects_coercion_or_mixed_fields() {
        for value in [Some(true), Some(false), None] {
            let wire = json!({"kind":"checkbox","value":value});
            let cell: CellValue = from_value(wire.clone()).unwrap();
            assert_eq!(cell, CellValue::Checkbox(value));
            assert_eq!(cell.kind(), ColumnKind::Checkbox);
            assert_eq!(
                cell.content(),
                value.map(|value| if value { "true" } else { "false" })
            );
            assert_eq!(to_value(cell).unwrap(), wire);
        }
        for value in [
            json!("false"),
            json!(0),
            json!(1),
            json!([]),
            json!({"checked":false}),
        ] {
            assert!(from_value::<CellValue>(json!({"kind":"checkbox","value":value})).is_err());
        }
        for wire in [
            json!({"kind":"checkbox"}),
            json!({"kind":"checkbox","value":false,"text":"mixed"}),
            json!({"kind":"checkbox","value":false,"checked":true}),
            json!({"kind":"unknown","value":false}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        for kind in ["text", "status", "number"] {
            assert!(from_value::<CellValue>(json!({"kind":kind,"value":false})).is_err());
        }
        assert!(
            from_value::<CellEdit>(
                json!({"revision":1,"value":{"kind":"checkbox","value":false},"checked":true})
            )
            .is_err()
        );
    }

    #[test]
    fn number_payload_keeps_exact_digits_and_uses_typed_strings() {
        for value in ["9007199254740993", "-0.1234567890123456789012345678"] {
            let wire = json!({"kind":"number","value":value});
            let number: CellValue = from_value(wire.clone()).unwrap();
            assert_eq!(number.kind(), ColumnKind::Number);
            assert_eq!(number.content(), Some(value));
            assert_eq!(to_value(number).unwrap(), wire);
        }
        assert!(from_value::<CellValue>(json!({"kind":"number","value":1.5})).is_err());
    }

    #[test]
    fn number_snapshots_and_acknowledgements_reject_malformed_accepted_values() {
        let cell = TypedCell {
            column_id: Uuid::from_u128(1),
            item_id: Uuid::from_u128(2),
            revision: 1,
            value: CellValue::Number(Some("0.1234567890123456789012345678".into())),
        };
        let table = |cell: TypedCell| ColumnTable {
            actor_id: Uuid::from_u128(3),
            board_revision: 1,
            can_manage: false,
            columns: vec![BoardColumn {
                id: cell.column_id,
                title: "Numbers".into(),
                kind: ColumnKind::Number,
                position: 1,
                width: 160,
                revision: 1,
            }],
            cells: vec![cell],
        };
        assert!(cell.clone().checked().is_ok());
        assert!(table(cell.clone()).checked().is_ok());
        for value in [
            "",
            "+1",
            " 1",
            "1e3",
            "NaN",
            "1.2.3",
            ".1",
            "1.",
            "01",
            "-0.00",
            "79228162514264337593543950336",
            "0.00000000000000000000000000001",
        ] {
            let invalid = TypedCell {
                value: CellValue::Number(Some(value.into())),
                ..cell.clone()
            };
            assert_eq!(
                invalid.clone().checked(),
                Err(EditError::Transport),
                "{value}"
            );
            assert_eq!(
                table(invalid).checked(),
                Err(EditError::Transport),
                "{value}"
            );
        }
        for value in [
            None,
            Some("0.00"),
            Some("-9007199254740993"),
            Some("79228162514264337593543950335"),
        ] {
            assert!(
                TypedCell {
                    value: CellValue::Number(value.map(str::to_owned)),
                    ..cell.clone()
                }
                .checked()
                .is_ok()
            );
        }
    }

    #[test]
    fn number_totals_keep_scale_and_exact_digits_beyond_database_capacity() {
        assert_eq!(sum_number_texts([]), "0");
        for (values, expected) in [
            (vec!["9007199254740993", "0.1", "0.2"], "9007199254740993.3"),
            (
                vec![
                    "0.0000000000000000000000000001",
                    "0.0000000000000000000000000002",
                ],
                "0.0000000000000000000000000003",
            ),
            (vec!["1.200", "-1.2"], "0.000"),
            (vec!["-9.50", "2", "-0.005"], "-7.505"),
            (vec!["-10", "25.00", "-14.99"], "0.01"),
            (
                vec![
                    "79228162514264337593543950335",
                    "79228162514264337593543950335",
                ],
                "158456325028528675187087900670",
            ),
            (vec!["-0.00", "0"], "0.00"),
            (vec!["1", "-0.01", "-0.99", "2.0000"], "2.0000"),
        ] {
            assert_eq!(sum_number_texts(values), expected);
        }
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
