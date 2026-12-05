use super::*;
use boardcraft_mobile_edit_client::{FormulaScope, FormulaSettings};
use gpui_kit::{
    EntityInputHandler as _,
    base::StyledExt as _,
    component::{
        input::{Textarea, TextareaState},
        searchable_list::SearchableListItem,
        select::SelectEvent,
    },
};
use std::ops::Range;

pub(super) fn cell(
    column: &BoardColumn,
    item: Uuid,
    value: Option<&TypedCell>,
    cx: &App,
) -> AnyElement {
    let value = value.and_then(|cell| match &cell.value {
        CellValue::Formula(value) => Some(value),
        _ => None,
    });
    let text = value.and_then(|value| value.number_text.as_deref());
    let applicable = value.is_none_or(|value| value.applicable);
    let error = value.and_then(|value| value.error.as_deref()).or_else(|| {
        text.is_none()
            .then_some("Formula configuration is unavailable. Review Column settings.")
    });
    let (caption, description, tooltip, failed) = if !applicable {
        ("", "Not applicable", None, false)
    } else if let Some(error) = error {
        ("#ERROR", error, Some(error.to_owned()), true)
    } else {
        let text = text.unwrap_or_default();
        (
            text,
            text,
            column
                .formula
                .as_ref()
                .map(|settings| settings.expression.clone()),
            false,
        )
    };
    div()
        .id(key(format!("formula-cell-{}-{item}", column.id)))
        .role(Role::Cell)
        .aria_label(format!("{}: {description}", column.title))
        .test_support()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .justify_end()
        .px_2()
        .min_w_0()
        .overflow_hidden()
        .text_sm()
        .when(failed, |cell| {
            cell.justify_center().text_color(cx.theme().danger)
        })
        .child(div().truncate().child(caption.to_owned()))
        .when_some(tooltip, |cell, tooltip| {
            cell.tooltip(move |w, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
            })
        })
        .into_any_element()
}

const SCOPE_LABELS: [&str; 3] = ["All items", "Parent items", "Subitems"];
const MAX_EXPRESSION_LENGTH: usize = 2000;
const SYNTAX_HELP: &str = "Use numbers, {column-id}, + - * /, parentheses, SUM, MIN, MAX, ROUND(value, 0-28), and DAYS(date, date). DAYS accepts Date column references or TODAY() and returns the first calendar date minus the second; times are ignored. TODAY uses Australia/Brisbane. Empty dates show an error; empty numbers are zero. Numeric references accept Number and Formula columns. Formula filters, sorting and chart axes are unavailable.";

pub(super) fn scope_label(scope: &FormulaScope) -> &'static str {
    match scope {
        FormulaScope::AllItems => SCOPE_LABELS[0],
        FormulaScope::ParentItems => SCOPE_LABELS[1],
        FormulaScope::Subitems => SCOPE_LABELS[2],
    }
}

#[derive(Clone)]
struct Reference {
    id: Uuid,
    title: SharedString,
}

impl SearchableListItem for Reference {
    type Value = Uuid;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Uuid {
        &self.id
    }
}

pub(super) struct Draft {
    expression: Entity<TextareaState>,
    scope: Entity<SelectState<Vec<&'static str>>>,
    references: Entity<SelectState<Vec<Reference>>>,
    selection: Option<Range<usize>>,
    _insertion: Subscription,
    _length: Subscription,
    _selection: Subscription,
}

impl Draft {
    #[cfg(test)]
    pub(super) fn selected_range(&self, cx: &App) -> Range<usize> {
        self.expression.read(cx).selected_range()
    }

    pub(super) fn new(
        snapshot: &ColumnTable,
        w: &mut Window,
        cx: &mut Context<ColumnEditor>,
    ) -> Self {
        let expression = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(4, 4)
                .placeholder("ROUND({column-id} * 1.1, 2)")
        });
        let length = cx.subscribe_in(&expression, w, |_, expression, event, w, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            expression.update(cx, |input, cx| {
                let value = input.value();
                let n = value
                    .char_indices()
                    .scan(0, |length, (i, ch)| {
                        *length += ch.len_utf16();
                        Some((i, *length))
                    })
                    .find_map(|(i, length)| (length > MAX_EXPRESSION_LENGTH).then_some(i));
                if let Some(n) = n {
                    let range = input.selected_range();
                    input.set_value(&value[..n], w, cx);
                    input.set_selected_range(range.start.min(n)..range.end.min(n), cx);
                }
            });
        });
        let scope =
            cx.new(|cx| SelectState::new(SCOPE_LABELS.to_vec(), Some(IndexPath::new(0)), w, cx));
        let references = cx.new(|cx| SelectState::new(references(snapshot, None), None, w, cx));
        let selection = cx.observe_in(&expression, w, |editor, expression, w, cx| {
            let input = expression.read(cx);
            if input.focus_handle(cx).is_focused(w) {
                editor.formula.selection = Some(input.selected_range());
            }
        });
        let insertion = cx.subscribe_in(&references, w, |editor, select, event, w, cx| {
            let SelectEvent::Confirm(Some(id)) = event else {
                return;
            };
            select.update(cx, |select, cx| select.set_selected_index(None, w, cx));
            if editor.interaction_busy(cx) || editor.kind != ColumnKind::Formula {
                return;
            }
            let selection = editor.formula.selection.take();
            editor.formula.expression.update(cx, |input, cx| {
                if let Some(selection) = selection {
                    input.set_selected_range(selection, cx);
                }
                input.replace_text_in_range(None, &format!("{{{id}}}"), w, cx);
                input.focus(w, cx);
            });
        });
        Self {
            expression,
            scope,
            references,
            selection: None,
            _insertion: insertion,
            _length: length,
            _selection: selection,
        }
    }

    pub(super) fn prepare(
        &self,
        settings: Option<&FormulaSettings>,
        snapshot: &ColumnTable,
        column: Uuid,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.refresh_references(snapshot, column, w, cx);
        let scope = settings.map_or(SCOPE_LABELS[0], |settings| scope_label(&settings.scope));
        self.scope
            .update(cx, |select, cx| select.set_selected_value(&scope, w, cx));
        self.expression.update(cx, |input, cx| {
            input.set_value(
                settings.map_or("", |settings| settings.expression.as_str()),
                w,
                cx,
            );
        });
    }

    pub(super) fn refresh_references(
        &self,
        snapshot: &ColumnTable,
        column: Uuid,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.references.update(cx, |select, cx| {
            select.set_items(references(snapshot, Some(column)), w, cx)
        });
    }

    pub(super) fn settings(&self, cx: &App) -> Result<FormulaSettings, &'static str> {
        let expression = self.expression.read(cx).value().to_string();
        if expression.trim().is_empty() || expression.encode_utf16().count() > MAX_EXPRESSION_LENGTH
        {
            return Err("Enter a numeric formula of 1–2,000 characters.");
        }
        let scope = match self.scope.read(cx).selected_value().copied() {
            Some("Parent items") => FormulaScope::ParentItems,
            Some("Subitems") => FormulaScope::Subitems,
            _ => FormulaScope::AllItems,
        };
        Ok(FormulaSettings { expression, scope })
    }

    pub(super) fn render(&self, busy: bool, touch: bool, cx: &App) -> impl IntoElement {
        div().id("column-formula").role(Role::Group).aria_label("Formula")
            .flex().flex_col().gap_2().p_3().border_1().border_color(cx.theme().border).rounded(rems(0.5))
            .child(div().text_sm().font_semibold().child("Formula"))
            .child("Calculate for")
            .child(Select::new(&self.scope).id("column-formula-scope").w_full()
                .accessibility_label("Calculate for").disabled(busy).when(touch, |select| select.large()))
            .child("Expression")
            .child(Textarea::new(&self.expression).accessibility_id("column-formula-expression").w_full()
                .aria_label("Expression").disabled(busy))
            .child("Insert a column reference")
            .child(Select::new(&self.references).id("column-formula-reference").w_full()
                .accessibility_label("Insert a column reference").disabled(busy)
                .placeholder("Choose a Number, Formula or Date column").when(touch, |select| select.large()))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(SYNTAX_HELP))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Example: ROUND(DAYS(TODAY(), {date-id}), 0). Column IDs keep working after renames."))
    }
}

fn references(snapshot: &ColumnTable, editing: Option<Uuid>) -> Vec<Reference> {
    let mut references: Vec<_> = snapshot
        .columns
        .iter()
        .chain(&snapshot.hidden_columns)
        .filter(|column| Some(column.id) != editing)
        .filter_map(|column| {
            let kind = match column.kind {
                ColumnKind::Number => "number",
                ColumnKind::Formula => "formula",
                ColumnKind::Date => "Date: use inside DAYS",
                _ => return None,
            };
            Some((
                column.position,
                Reference {
                    id: column.id,
                    title: format!("{} ({kind})", column.title).into(),
                },
            ))
        })
        .collect();
    references.sort_by_key(|(position, _)| *position);
    references
        .into_iter()
        .map(|(_, reference)| reference)
        .collect()
}
