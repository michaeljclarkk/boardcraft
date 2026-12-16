use super::{BoardId, CellValue, ColumnError, ColumnKind, ColumnState, TypedCell};
use postgres::{GenericClient, types::ToSql};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub(super) mod decimal;
mod parser;

use decimal::Decimal;
use parser::{EMPTY_DATE, Expression, MAX_DEPENDENCIES};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FormulaScope {
    #[default]
    AllItems,
    ParentItems,
    Subitems,
}

impl FormulaScope {
    pub(super) const fn key(self) -> i16 {
        match self {
            Self::AllItems => 0,
            Self::ParentItems => 1,
            Self::Subitems => 2,
        }
    }

    pub(super) fn read(key: i16) -> Self {
        match key {
            1 => Self::ParentItems,
            2 => Self::Subitems,
            _ => Self::AllItems,
        }
    }

    fn applies(self, subitem: bool) -> bool {
        match self {
            Self::AllItems => true,
            Self::ParentItems => !subitem,
            Self::Subitems => subitem,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormulaSettings {
    pub expression: String,
    pub scope: FormulaScope,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormulaValue {
    pub number_text: Option<String>,
    pub error: Option<String>,
    pub applicable: bool,
}

struct Definition {
    id: Uuid,
    title: String,
    kind: ColumnKind,
    state: ColumnState,
    settings: FormulaSettings,
    expression: Result<Expression, String>,
}

impl Definition {
    fn new(
        id: Uuid,
        title: String,
        kind: ColumnKind,
        state: ColumnState,
        settings: FormulaSettings,
    ) -> Self {
        let expression = if kind == ColumnKind::Formula && state != ColumnState::Deleted {
            Expression::parse(&settings.expression)
        } else {
            Err("A referenced column is unavailable.".into())
        };
        Self {
            id,
            title,
            kind,
            state,
            settings,
            expression,
        }
    }
}

fn definitions(
    db: &mut impl GenericClient,
    board: BoardId,
) -> Result<HashMap<String, Definition>, ColumnError> {
    db.query(
        "SELECT id,title,kind,state,formula_expression,formula_scope FROM board_columns WHERE board_id=$1",
        &[&board.as_uuid()],
    )?
    .into_iter()
    .map(|row| {
        let id: Uuid = row.get(0);
        let kind = ColumnKind::read(row.get(2))?;
        let state = match row.get::<_, i16>(3) {
            0 => ColumnState::Active,
            1 => ColumnState::Hidden,
            2 => ColumnState::Deleted,
            _ => return Err(ColumnError::Invalid),
        };
        let settings = FormulaSettings {
            expression: row.get::<_, Option<String>>(4).unwrap_or_default(),
            scope: FormulaScope::read(row.get(5)),
        };
        Ok((id.to_string(), Definition::new(id, row.get(1), kind, state, settings)))
    })
    .collect()
}

pub(super) fn validate_settings(
    db: &mut impl GenericClient,
    board: BoardId,
    id: Uuid,
    title: &str,
    settings: &FormulaSettings,
) -> Result<(), ColumnError> {
    if settings.expression.contains('\0') {
        return Err(ColumnError::Formula(
            "The formula contains an unsupported character.".into(),
        ));
    }
    let mut columns = definitions(db, board)?;
    let key = id.to_string();
    columns.insert(
        key.clone(),
        Definition::new(
            id,
            title.to_owned(),
            ColumnKind::Formula,
            ColumnState::Active,
            settings.clone(),
        ),
    );
    validate(&key, &columns).map_err(ColumnError::Formula)
}

fn validate(id: &str, columns: &HashMap<String, Definition>) -> Result<(), String> {
    fn visit<'a>(
        id: &'a str,
        columns: &'a HashMap<String, Definition>,
        depth: usize,
        visiting: &mut HashSet<&'a str>,
        completed: &mut HashSet<&'a str>,
    ) -> Result<(), String> {
        if depth > MAX_DEPENDENCIES {
            return Err("Formula dependencies support up to 32 levels.".into());
        }
        if !visiting.insert(id) {
            return Err("This formula creates a circular column reference.".into());
        }
        let expression = columns[id].expression.as_ref().map_err(Clone::clone)?;
        for reference in &expression.references {
            let target = columns.get(reference);
            let Some(target) = target.filter(|target| target.state != ColumnState::Deleted) else {
                let name = target.map_or(reference.as_str(), |target| target.title.as_str());
                return Err(format!(
                    "Referenced column {name} is unavailable. Restore it or update the formula."
                ));
            };
            if expression.date_references.contains(reference) {
                if target.kind != ColumnKind::Date {
                    return Err(format!(
                        "DAYS references must use Date columns: {}.",
                        target.title
                    ));
                }
            } else {
                if !matches!(target.kind, ColumnKind::Number | ColumnKind::Formula) {
                    return Err(format!(
                        "Formula references must use Number or Formula columns: {}.",
                        target.title
                    ));
                }
                if target.kind == ColumnKind::Formula && !completed.contains(reference.as_str()) {
                    visit(reference, columns, depth + 1, visiting, completed)?;
                }
            }
        }
        visiting.remove(id);
        completed.insert(id);
        Ok(())
    }
    visit(id, columns, 0, &mut HashSet::new(), &mut HashSet::new())
}

pub(super) fn append_results(
    db: &mut impl GenericClient,
    board: BoardId,
    row_scope: &str,
    row_params: &[&(dyn ToSql + Sync)],
    cells: &mut Vec<TypedCell>,
) -> Result<(), ColumnError> {
    append_visible_results(db, board, row_scope, row_params, cells, None)
}

pub(super) fn append_visible_results(
    db: &mut impl GenericClient,
    board: BoardId,
    row_scope: &str,
    row_params: &[&(dyn ToSql + Sync)],
    cells: &mut Vec<TypedCell>,
    visible: Option<&[Uuid]>,
) -> Result<(), ColumnError> {
    let columns = definitions(db, board)?;
    let by_id: HashMap<_, _> = columns
        .iter()
        .map(|(key, column)| (column.id, key.as_str()))
        .collect();
    let mut formulas: Vec<_> = columns
        .iter()
        .filter(|(_, col)| {
            col.state == ColumnState::Active
                && col.kind == ColumnKind::Formula
                && visible.is_none_or(|ids| ids.contains(&col.id))
        })
        .collect();
    formulas.sort_unstable_by_key(|(_, column)| column.id);
    let invalid: HashMap<_, _> = formulas
        .iter()
        .filter_map(|(id, _)| {
            validate(id, &columns)
                .err()
                .map(|error| (id.as_str(), error))
        })
        .collect();
    let items = db.query(
        &format!(
            "SELECT i.id,i.revision,i.parent_item_id IS NOT NULL,
                 ((CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane')::date - DATE '0001-01-01')
             FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
             WHERE i.board_id=$1 AND {row_scope} ORDER BY g.position,g.id,i.position,i.id"
        ),
        row_params,
    )?;
    let mut inputs: HashMap<Uuid, ItemInputs<'_>> = HashMap::new();
    for cell in cells.iter() {
        let Some(&key) = by_id.get(&cell.column_id) else {
            continue;
        };
        match &cell.value {
            CellValue::Number(Some(value)) => {
                inputs.entry(cell.item_id).or_default().number(key, value);
            }
            CellValue::Date(Some(value)) => {
                inputs
                    .entry(cell.item_id)
                    .or_default()
                    .date(key, &value.date);
            }
            _ => {}
        }
    }
    fn include_inputs(
        key: &str,
        columns: &HashMap<String, Definition>,
        visited: &mut HashSet<Uuid>,
        needed: &mut Vec<Uuid>,
    ) {
        let Some(column) = columns.get(key) else {
            return;
        };
        if !visited.insert(column.id) {
            return;
        }
        if matches!(column.kind, ColumnKind::Number | ColumnKind::Date) {
            needed.push(column.id);
        } else if let Ok(expression) = &column.expression {
            for reference in &expression.references {
                include_inputs(reference, columns, visited, needed);
            }
        }
    }
    let mut needed = Vec::new();
    let mut visited = HashSet::new();
    for (key, _) in &formulas {
        if !invalid.contains_key(key.as_str()) {
            include_inputs(key, &columns, &mut visited, &mut needed);
        }
    }
    // Visible number/date inputs are already in the page. Read only the remaining
    // transitive inputs, including retained board-hidden columns, into the evaluator.
    needed.retain(|id| !cells.iter().any(|cell| cell.column_id == *id));
    if !needed.is_empty() {
        let mut input_params = row_params.to_vec();
        input_params.push(&needed);
        let dependency_parameter = input_params.len();
        for row in db.query(
            &format!(
                "SELECT v.column_id,i.id,v.number_value::text,to_char(v.date_value,'YYYY-MM-DD')
             FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
             JOIN item_cells v ON v.item_id=i.id JOIN board_columns c ON c.id=v.column_id
             WHERE i.board_id=$1 AND c.board_id=i.board_id AND c.state IN (0,1)
             AND c.id=ANY(${dependency_parameter}::uuid[]) AND {row_scope}"
            ),
            &input_params,
        )? {
            let column: Uuid = row.get(0);
            let Some(&key) = by_id.get(&column) else {
                continue;
            };
            let input = inputs.entry(row.get(1)).or_default();
            if let Some(number) = row.get::<_, Option<&str>>(2) {
                input.number(key, number);
            }
            if let Some(date) = row.get::<_, Option<&str>>(3) {
                input.date(key, date);
            }
        }
    }
    let mut results = Vec::new();
    for item in items {
        let id: Uuid = item.get(0);
        let revision = item.get(1);
        let subitem = item.get(2);
        let today = i64::from(item.get::<_, i32>(3));
        let item_inputs = inputs.remove(&id).unwrap_or_default();
        let mut evaluator = ItemEvaluation {
            columns: &columns,
            invalid: &invalid,
            inputs: item_inputs,
            subitem,
            today,
            values: HashMap::new(),
        };
        for (key, column) in &formulas {
            let applicable = column.settings.scope.applies(subitem);
            let (number_text, error) = if applicable {
                if let Some(source) = column
                    .expression
                    .as_ref()
                    .ok()
                    .and_then(|e| e.iso_date.as_deref())
                {
                    if let Some(error) = invalid.get(key.as_str()) {
                        (None, Some(error.clone()))
                    } else {
                        (evaluator.inputs.iso_dates.get(source).cloned(), None)
                    }
                } else {
                    match evaluator.value(key) {
                        Ok(number) => (Some(number.to_string()), None),
                        Err(error) => (None, Some(error)),
                    }
                }
            } else {
                (None, None)
            };
            results.push(TypedCell {
                column_id: column.id,
                item_id: id,
                revision,
                value: CellValue::Formula(FormulaValue {
                    number_text,
                    error,
                    applicable,
                }),
                stored_revision: None,
                created: false,
            });
        }
    }
    cells.extend(results);
    Ok(())
}

#[derive(Default)]
struct ItemInputs<'a> {
    numbers: HashMap<&'a str, Decimal>,
    dates: HashMap<&'a str, i64>,
    iso_dates: HashMap<&'a str, String>,
}

pub(crate) struct ChartFormulaValues {
    pub values: Vec<(Uuid, String)>,
    pub excluded: usize,
}

/// Chart metrics reuse the cell evaluator and bound only the target dependency closure.
pub(crate) fn chart_values(
    db: &mut impl GenericClient,
    board: BoardId,
    target: Uuid,
    ids: &[Uuid],
    today: i64,
) -> Result<ChartFormulaValues, ColumnError> {
    let columns = definitions(db, board)?;
    let target_key = target.to_string();
    if !columns.get(&target_key).is_some_and(|column| {
        column.state == ColumnState::Active && column.kind == ColumnKind::Formula
    }) {
        return Err(ColumnError::Formula(
            "The chart formula is unavailable.".into(),
        ));
    }
    validate(&target_key, &columns).map_err(|error| {
        ColumnError::Formula(format!("The chart formula is unavailable: {error}"))
    })?;
    fn include<'a>(
        id: &'a str,
        columns: &'a HashMap<String, Definition>,
        dependencies: &mut HashSet<&'a str>,
    ) {
        if !dependencies.insert(id) {
            return;
        }
        let column = &columns[id];
        if column.kind == ColumnKind::Formula {
            for reference in &column
                .expression
                .as_ref()
                .expect("validated formula")
                .references
            {
                include(reference, columns, dependencies);
            }
        }
    }
    let mut dependencies = HashSet::new();
    include(&target_key, &columns, &mut dependencies);
    if ids.len() > 10_000 {
        return Err(ColumnError::Formula("Formula charts support up to 10,000 matching items. Narrow the view or widget filters to calculate the complete result.".into()));
    }
    if ids.len().saturating_mul(dependencies.len()) > 250_000 {
        return Err(ColumnError::Formula("This formula chart exceeds 250,000 dependency evaluations. Narrow its filters to calculate the complete result.".into()));
    }
    let dependency_ids: Vec<Uuid> = dependencies.iter().map(|id| columns[*id].id).collect();
    let rows = db.query(
        "SELECT column_id,item_id,number_value::text,to_char(date_value,'YYYY-MM-DD')
         FROM item_cells WHERE board_id=$1 AND item_id=ANY($2) AND column_id=ANY($3) LIMIT 250001",
        &[&board.as_uuid(), &ids, &dependency_ids],
    )?;
    if rows.len() > 250_000 {
        return Err(ColumnError::Formula("This formula chart exceeds 250,000 input cells. Narrow its filters to calculate the complete result.".into()));
    }
    let by_id: HashMap<_, _> = columns
        .iter()
        .map(|(key, column)| (column.id, key.as_str()))
        .collect();
    let mut inputs: HashMap<Uuid, ItemInputs<'_>> = HashMap::new();
    for row in rows {
        let key = by_id[&row.get::<_, Uuid>(0)];
        let item = inputs.entry(row.get(1)).or_default();
        if let Some(number) = row.get::<_, Option<&str>>(2) {
            item.number(key, number);
        }
        if let Some(date) = row.get::<_, Option<&str>>(3) {
            item.date(key, date);
        }
    }
    let invalid = HashMap::new();
    let target_column = &columns[&target_key];
    let mut values = Vec::new();
    for row in db.query("SELECT id,parent_item_id IS NOT NULL FROM board_items WHERE board_id=$1 AND id=ANY($2) ORDER BY id", &[&board.as_uuid(),&ids])? {
        let id: Uuid = row.get(0);
        let subitem: bool = row.get(1);
        if !target_column.settings.scope.applies(subitem) { continue; }
        let mut evaluator = ItemEvaluation {
            columns: &columns, invalid: &invalid, inputs: inputs.remove(&id).unwrap_or_default(),
            subitem, today, values: HashMap::new(),
        };
        if let Ok(number) = evaluator.value(&target_key) { values.push((id,number.to_string())); }
    }
    Ok(ChartFormulaValues {
        excluded: ids.len() - values.len(),
        values,
    })
}

impl<'a> ItemInputs<'a> {
    fn number(&mut self, key: &'a str, value: &str) {
        if let Some(value) = Decimal::parse(value) {
            self.numbers.insert(key, value);
        }
    }

    fn date(&mut self, key: &'a str, value: &str) {
        if let Some(day) = calendar_day(value) {
            self.dates.insert(key, day);
            self.iso_dates.insert(key, value.to_owned());
        }
    }
}

struct ItemEvaluation<'a> {
    columns: &'a HashMap<String, Definition>,
    invalid: &'a HashMap<&'a str, String>,
    inputs: ItemInputs<'a>,
    subitem: bool,
    today: i64,
    values: HashMap<&'a str, Result<Decimal, String>>,
}

impl<'a> ItemEvaluation<'a> {
    fn value(&mut self, id: &'a str) -> Result<Decimal, String> {
        if let Some(value) = self.values.get(id) {
            return value.clone();
        }
        let value = self.evaluate(id);
        self.values.insert(id, value.clone());
        value
    }

    fn evaluate(&mut self, id: &'a str) -> Result<Decimal, String> {
        if let Some(error) = self.invalid.get(id) {
            return Err(error.clone());
        }
        let column = &self.columns[id];
        if column
            .expression
            .as_ref()
            .is_ok_and(|e| e.iso_date.is_some())
        {
            return Err("A formatted date is not a numeric value.".into());
        }
        if column.kind == ColumnKind::Number {
            return Ok(self
                .inputs
                .numbers
                .get(id)
                .copied()
                .unwrap_or(Decimal::ZERO));
        }
        if !column.settings.scope.applies(self.subitem) {
            return Err("A referenced formula does not apply to this item.".into());
        }
        let expression = column.expression.as_ref().map_err(Clone::clone)?;
        for reference in &expression.references {
            if expression.date_references.contains(reference) {
                if !self.inputs.dates.contains_key(reference.as_str()) {
                    return Err(EMPTY_DATE.into());
                }
            } else {
                self.value(reference)?;
            }
        }
        expression
            .evaluate(&self.values, &self.inputs.dates, self.today)
            .map_err(str::to_owned)
    }
}

fn calendar_day(date: &str) -> Option<i64> {
    let mut pieces = date.split('-');
    let year: i64 = pieces.next()?.parse().ok()?;
    let month: usize = pieces.next()?.parse().ok()?;
    let day: i64 = pieces.next()?.parse().ok()?;
    let previous_year = year - 1;
    let mut day_of_year =
        [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334].get(month.checked_sub(1)?)? + day
            - 1;
    if month > 2 && year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
        day_of_year += 1;
    }
    Some(
        previous_year * 365 + previous_year / 4 - previous_year / 100
            + previous_year / 400
            + day_of_year,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_matches_decimal_arithmetic_and_brisbane_calendar_days() {
        let dates = HashMap::from([("date", calendar_day("2026-11-25").unwrap())]);
        let today = calendar_day("2026-12-04").unwrap();
        let values = HashMap::from([("amount", Ok(Decimal::parse("12.5").unwrap()))]);
        for (expression, expected) in [
            ("1 + 2 * 3", "7"),
            ("(1 + 2) * 3", "9"),
            ("20 / 5 / 2", "2"),
            ("SUM(1, 2, -3)", "0"),
            ("MIN(4, 2, 3) + MAX(4, 2, 3)", "6"),
            ("ROUND(1.005, 2)", "1.01"),
            ("ROUND(-1.005, 2)", "-1.01"),
            ("SUM({amount}, {amount}) / 2", "12.5"),
            ("1 / 3", "0.3333333333333333333333333333"),
            ("1.00 / 2", "0.50"),
            ("1.00 / 2.0", "0.5"),
            ("0.0000000000000000000000000001 / 3", "0"),
            (
                "0.0000000000000000000000000001 * 0.1",
                "0.0000000000000000000000000000",
            ),
            (
                "0.0000000000000000000000000001 * 0.00000000000000000001",
                "0",
            ),
            ("MAX(1.0, 1.00)", "1.0"),
            ("MIN(1.0, 1.00)", "1.00"),
            ("ROUND(DAYS(TODAY(), {date}), 0)", "9"),
            ("DAYS({date}, TODAY())", "-9"),
            (
                "79228162514264337593543950335 + 0.4",
                "79228162514264337593543950335",
            ),
            (
                "79228162514264337593543950335 * 0.5",
                "39614081257132168796771975168",
            ),
        ] {
            let result = Expression::parse(expression)
                .unwrap()
                .evaluate(&values, &dates, today)
                .unwrap();
            assert_eq!(result.to_string(), expected, "{expression}");
        }
        assert_eq!(
            Expression::parse("1 / 0")
                .unwrap()
                .evaluate(&values, &dates, today)
                .unwrap_err(),
            "Division by zero."
        );
        assert_eq!(
            Expression::parse("79228162514264337593543950335 * 2")
                .unwrap()
                .evaluate(&values, &dates, today)
                .unwrap_err(),
            decimal::PRECISION
        );
    }

    #[test]
    fn formula_rejects_unsupported_syntax_cycles_and_unavailable_dependencies() {
        for expression in [
            "",
            "SUM()",
            "IF(1,2,3)",
            "1e20",
            "{missing",
            "ROUND(1,{places})",
            "ROUND(1,29)",
            "0.12345678901234567890123456789",
            "DAYS(1, TODAY())",
            "{date} + DAYS(TODAY(), {date})",
        ] {
            assert!(Expression::parse(expression).is_err(), "{expression}");
        }
        assert!(Expression::parse(&format!("{}1{}", "(".repeat(25), ")".repeat(25))).is_err());
        assert!(Expression::parse(&vec!["1"; 200].join("+")).is_err());
        let column = |expression: &str, kind, state| {
            Definition::new(
                Uuid::nil(),
                "Renamed column".into(),
                kind,
                state,
                FormulaSettings {
                    expression: expression.into(),
                    scope: FormulaScope::AllItems,
                },
            )
        };
        let mut columns = HashMap::from([
            (
                "first".into(),
                column("{second}", ColumnKind::Formula, ColumnState::Active),
            ),
            (
                "second".into(),
                column("{first}", ColumnKind::Formula, ColumnState::Active),
            ),
        ]);
        assert!(
            validate("first", &columns)
                .unwrap_err()
                .contains("circular")
        );
        columns.insert(
            "second".into(),
            column("", ColumnKind::Number, ColumnState::Deleted),
        );
        assert!(
            validate("first", &columns)
                .unwrap_err()
                .contains("Renamed column is unavailable")
        );
        columns.insert(
            "second".into(),
            column("", ColumnKind::Number, ColumnState::Hidden),
        );
        assert!(validate("first", &columns).is_ok());
    }
}
