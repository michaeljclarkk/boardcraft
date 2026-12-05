//! The column editor owns the Status selections and exact weight drafts.
use super::{columns::ColumnEditor, *};
use crate::item_value::progress_decimal as percent;
use boardcraft_mobile_edit_client::{
    ColumnKind, ColumnTable, ProgressTrackingSettings, ProgressWeight,
};
use gpui_kit::{
    AnyElement,
    base::{Progress, ProgressIndicator, ProgressTrack},
    rems,
};

const INVALID_WEIGHTS: &str = "Select distinct active Status columns on this board and weights totaling 100%, with up to two decimal places.";

pub(super) const fn rounded_percent(basis_points: u16) -> u16 {
    (basis_points + 50) / 100
}

pub(super) fn bar(
    id: SharedString,
    label: String,
    basis_points: u16,
    cx: &App,
) -> impl IntoElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .child(
            Progress::new(id)
                .value(f32::from(basis_points) / 100.)
                .accessibility_label(label)
                .relative()
                .min_w_0()
                .flex_1()
                .h(rems(0.625))
                .rounded_full()
                .overflow_hidden()
                .child(
                    ProgressTrack::new()
                        .absolute()
                        .size_full()
                        .bg(cx.theme().border),
                )
                .child(
                    ProgressIndicator::new()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(gpui_kit::relative(f32::from(basis_points) / 10_000.))
                        .bg(cx.theme().success),
                ),
        )
        .child(format!("{}%", rounded_percent(basis_points)))
}

fn weight(raw: &str) -> Option<u16> {
    let (whole, decimal) = raw.split_once('.').unwrap_or((raw, ""));
    if raw == "."
        || decimal.len() > 2
        || !raw
            .bytes()
            .all(|byte| byte == b'.' || byte.is_ascii_digit())
    {
        return None;
    }
    let whole = if whole.is_empty() {
        0
    } else {
        whole.parse::<u16>().ok()?
    };
    let decimal = if decimal.is_empty() {
        0
    } else {
        decimal.parse::<u16>().ok()? * if decimal.len() == 1 { 10 } else { 1 }
    };
    let points = whole.checked_mul(100)?.checked_add(decimal)?;
    (points <= 10_000).then_some(points)
}

fn distribute(ids: Vec<String>) -> Vec<ProgressWeight> {
    let count = ids.len();
    ids.into_iter()
        .enumerate()
        .map(|(index, column_id)| ProgressWeight {
            column_id,
            basis_points: (10_000 / count + usize::from(index < 10_000 % count)) as u16,
        })
        .collect()
}

struct Source {
    id: String,
    weight: Entity<InputState>,
    _input: Subscription,
}

#[derive(Default)]
pub(super) struct ProgressDraft {
    sources: Vec<Source>,
}

impl ProgressDraft {
    fn replace(
        &mut self,
        sources: Vec<ProgressWeight>,
        w: &mut Window,
        cx: &mut Context<ColumnEditor>,
    ) {
        self.sources = sources
            .into_iter()
            .map(|source| {
                let weight = cx.new(|cx| {
                    InputState::new(w, cx).default_value(percent(u32::from(source.basis_points)))
                });
                let subscription =
                    cx.subscribe_in(&weight, w, |editor, _, event: &InputEvent, w, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            editor.save(w, cx);
                            cx.stop_propagation();
                        }
                        cx.notify();
                    });
                Source {
                    id: source.column_id,
                    weight,
                    _input: subscription,
                }
            })
            .collect();
        cx.notify();
    }

    pub(super) fn prepare(
        &mut self,
        saved: Option<&ProgressTrackingSettings>,
        read: &ColumnTable,
        w: &mut Window,
        cx: &mut Context<ColumnEditor>,
    ) {
        let sources = saved
            .map(|settings| settings.sources.clone())
            .unwrap_or_else(|| {
                distribute(
                    read.columns
                        .iter()
                        .filter(|column| column.kind == ColumnKind::Status)
                        .map(|column| column.id.to_string())
                        .collect(),
                )
            });
        self.replace(sources, w, cx);
    }

    fn ids(&self) -> Vec<String> {
        self.sources
            .iter()
            .map(|source| source.id.clone())
            .collect()
    }

    fn weights(&self, cx: &App) -> Option<Vec<ProgressWeight>> {
        self.sources
            .iter()
            .map(|source| {
                Some(ProgressWeight {
                    column_id: source.id.clone(),
                    basis_points: weight(&source.weight.read(cx).value())?,
                })
            })
            .collect()
    }

    pub(super) fn settings(
        &self,
        read: &ColumnTable,
        cx: &App,
    ) -> Result<ProgressTrackingSettings, &'static str> {
        let sources = self.weights(cx).ok_or(INVALID_WEIGHTS)?;
        if !sources.is_empty()
            && (total(&sources) != 10_000
                || sources.iter().any(|source| {
                    !read.columns.iter().any(|column| {
                        column.kind == ColumnKind::Status
                            && column.id.to_string() == source.column_id
                    })
                }))
        {
            return Err(INVALID_WEIGHTS);
        }
        Ok(ProgressTrackingSettings { sources })
    }

    pub(super) fn render(
        &self,
        read: &ColumnTable,
        disabled: bool,
        touch: bool,
        cx: &mut Context<ColumnEditor>,
    ) -> AnyElement {
        let mut statuses = read
            .columns
            .iter()
            .map(|column| (column, true))
            .chain(
                read.hidden_columns
                    .iter()
                    .filter(|column| {
                        self.sources
                            .iter()
                            .any(|source| column.id.to_string() == source.id)
                    })
                    .map(|column| (column, false)),
            )
            .filter(|(column, _)| column.kind == ColumnKind::Status)
            .map(|(column, available)| (column.id.to_string(), column.title.clone(), available))
            .collect::<Vec<_>>();
        for source in &self.sources {
            if !statuses.iter().any(|(id, _, _)| *id == source.id) {
                statuses.push((source.id.clone(), "Status column".into(), false));
            }
        }
        let total_caption = self.weights(cx).map_or_else(
            || "— of 100%".into(),
            |weights| format!("{}% of 100%", percent(total(&weights))),
        );
        div()
            .id("progress-tracking-settings")
            .role(Role::Group)
            .aria_label("Track Status columns")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_sm()
            .border_1()
            .border_color(cx.theme().border)
            .p_3()
            .child("Track Status columns")
            .when(statuses.is_empty(), |body| {
                body.child("Add a Status column to track progress.")
            })
            .children(statuses.into_iter().map(|(id, name, available)| {
                let source = self.sources.iter().find(|source| source.id == id);
                let title = if available {
                    name.clone()
                } else {
                    format!("{name} (unavailable)")
                };
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        Checkbox::new(key(format!("progress-source-{id}")))
                            .label(title)
                            .checked(source.is_some())
                            .disabled(disabled)
                            .min_w_0()
                            .when(touch, |checkbox| checkbox.min_h(rems(2.75)))
                            .on_change(cx.listener(move |editor, checked, w, cx| {
                                if editor.interaction_busy(cx) {
                                    return;
                                }
                                let Some(progress) = &mut editor.progress else {
                                    return;
                                };
                                let mut ids = progress.ids();
                                ids.retain(|current| current != &id);
                                if *checked {
                                    ids.push(id.clone());
                                }
                                progress.replace(distribute(ids), w, cx);
                            })),
                    )
                    .children(source.map(|source| {
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .flex_shrink_0()
                            .child(
                                Input::new(&source.weight)
                                    .id(key(format!("progress-weight-{}", source.id)))
                                    .aria_label(format!("{name} weight"))
                                    .w(rems(4.75))
                                    .disabled(disabled),
                            )
                            .child("%")
                    }))
            }))
            .when(!self.sources.is_empty(), |body| {
                body.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            Button::new("progress-equal-weights")
                                .label("Distribute weight equally")
                                .disabled(disabled)
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    if editor.interaction_busy(cx) {
                                        return;
                                    }
                                    if let Some(progress) = &mut editor.progress {
                                        progress.replace(distribute(progress.ids()), w, cx);
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id("progress-weight-total")
                                .role(Role::Status)
                                .aria_label(total_caption.clone())
                                .test_support()
                                .child(total_caption),
                        ),
                )
            })
            .into_any_element()
    }
}

fn total(sources: &[ProgressWeight]) -> u32 {
    sources
        .iter()
        .map(|weight| u32::from(weight.basis_points))
        .sum()
}
