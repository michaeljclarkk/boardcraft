use super::*;
use boardcraft_mobile_edit_client::{
    ChangeTimeSession, TimeSessionAction, TimeSessionOutcome, TimeTrackingValue, TrackedHistory,
    TrackedSession, UserPresentation,
};
use gpui_kit::{
    base::StyledExt as _,
    component::{
        date_picker::{DatePicker, DatePickerState, DateTime},
        time_field::{HourCycle, TimePrecision},
    },
};

const PAGE_SIZE: u32 = 50;
const BRISBANE_OFFSET_MINUTES: i32 = 600;
const INVALID_PERIOD: &str = "Choose a start and end in the past, in chronological order.";
type Slot = (Uuid, Uuid);

#[derive(Default)]
pub(super) struct Timers {
    pending: std::collections::HashSet<Slot>,
    start_requests: HashMap<Slot, Uuid>,
    errors: HashMap<Slot, String>,
    history: Option<Entity<History>>,
    tick: Option<Task<()>>,
}

fn timer_value(cell: &TypedCell) -> Option<&TimeTrackingValue> {
    match &cell.value {
        CellValue::TimeTracking(value) => Some(value),
        _ => None,
    }
}

pub(crate) fn timer_tick<T: 'static>(cx: &mut Context<T>) -> Task<()> {
    let executor = cx.background_executor().clone();
    cx.spawn(async move |view, cx| {
        loop {
            executor.timer(Duration::from_secs(1)).await;
            if view.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
}

pub(super) fn cell(
    table: &Table,
    column: &BoardColumn,
    item: Uuid,
    name: &str,
    cx: &mut Context<Table>,
) -> AnyElement {
    let slot = (column.id, item);
    let value = table.accepted_value(slot.0, slot.1).and_then(timer_value);
    let running = value.and_then(|value| value.running_id);
    let duration = value.map_or_else(
        || "00:00:00".into(),
        |value| crate::item_value::tracked_duration(value, crate::inbox::now_millis()),
    );
    let action = if running.is_some() { "Pause" } else { "Start" };
    let blocked = table.busy()
        || !table.read.is_editable()
        || table.columns.timers.pending.contains(&slot)
        || value.is_none();
    let error = table.columns.timers.errors.get(&slot);
    div()
        .id(key(format!("time-tracking-cell-{}-{item}", column.id)))
        .test_support()
        .w_full()
        .h_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .child(
            Button::new(key(format!("time-tracking-toggle-{}-{item}", column.id)))
                .ghost()
                .small()
                .px_1()
                .min_w(rems(1.625))
                .when(table.presentation.is_touch(), |button| {
                    button.min_h(rems(2.125))
                })
                .label(if running.is_some() { "Ⅱ" } else { "▶" })
                .accessibility_label(format!("{action} timer for {name}"))
                .disabled(blocked)
                .on_click(cx.listener(move |table, _, w, cx| table.toggle_timer(slot, w, cx))),
        )
        .child(
            Button::new(key(format!("time-tracking-history-{}-{item}", column.id)))
                .ghost()
                .small()
                .px_1()
                .min_w_0()
                .when(table.presentation.is_touch(), |button| {
                    button.min_h(rems(2.125))
                })
                .label(duration.clone())
                .accessibility_label(format!("Time tracking history for {name}, {duration}"))
                .on_click(cx.listener(move |table, _, w, cx| table.open_time_history(slot, w, cx))),
        )
        .when_some(error, |cell, error| {
            let message = error.clone();
            cell.child(
                div()
                    .id(key(format!("time-tracking-error-{}-{item}", column.id)))
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(message.clone())
                    .text_color(cx.theme().danger)
                    .truncate()
                    .child(message.clone())
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(message.clone()).build(w, cx)
                    }),
            )
        })
        .into_any_element()
}

impl Table {
    pub(in crate::groups) fn time_write_active(&self) -> bool {
        !self.columns.timers.pending.is_empty()
    }

    pub(super) fn sync_time_tick(&mut self, cx: &mut Context<Self>) {
        let running = self.columns.accepted.as_ref().is_some_and(|columns| {
            columns
                .cells
                .iter()
                .filter_map(timer_value)
                .any(|value| value.running_since.is_some())
        });
        if !running {
            self.columns.timers.tick = None;
        } else if self.columns.timers.tick.is_none() {
            self.columns.timers.tick = Some(timer_tick(cx));
        }
    }

    fn toggle_timer(&mut self, slot: Slot, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.read.is_editable() || self.columns.timers.pending.contains(&slot) {
            return;
        }
        let Some(value) = self.accepted_value(slot.0, slot.1).and_then(timer_value) else {
            return;
        };
        let (session_id, action) = match value.running_id {
            Some(session_id) => (session_id, TimeSessionAction::Stop),
            None => (
                *self
                    .columns
                    .timers
                    .start_requests
                    .entry(slot)
                    .or_insert_with(Uuid::new_v4),
                TimeSessionAction::Start,
            ),
        };
        self.change_timer(
            slot,
            ChangeTimeSession {
                session_id,
                action,
                expected_revision: 0,
                start: None,
                end: None,
            },
            w,
            cx,
        );
    }

    fn change_timer(
        &mut self,
        slot: Slot,
        input: ChangeTimeSession,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || !self.read.is_editable() || !self.columns.timers.pending.insert(slot) {
            return;
        }
        let (column, item) = slot;
        let action = input.action;
        let (binding, board) = (self.binding.clone(), self.board);
        let actor = self
            .columns
            .accepted
            .as_ref()
            .map(|columns| columns.actor_id);
        self.columns.timers.errors.remove(&slot);
        if let Some(history) = &self.columns.timers.history
            && history.read(cx).slot == slot
        {
            history.update(cx, |history, cx| {
                history.saving = true;
                history.error = None;
                history.focus.focus(w, cx);
                cx.notify();
            });
        }
        self.saves.retain(|request| !request.is_ready());
        self.saves.push(cx.spawn_in(w, async move |table, cx| {
            let result = binding
                .change_time_session(board, item, column, input)
                .await;
            let _ = table.update_in(cx, |table, w, cx| {
                table.columns.timers.pending.remove(&slot);
                if table
                    .columns
                    .accepted
                    .as_ref()
                    .map(|columns| columns.actor_id)
                    != actor
                {
                    return;
                }
                let error = match result {
                    Ok(TimeSessionOutcome::Accepted(saved)) => {
                        table.columns.timers.start_requests.remove(&slot);
                        table.accept_cell_save(saved, w, cx);
                        table.refresh_text_board(w, cx);
                        table.sync_time_tick(cx);
                        None
                    }
                    Ok(TimeSessionOutcome::Rejected(message)) => Some(message),
                    Err(error) => {
                        if error == EditError::SessionRejected {
                            cx.emit(AccessLost(error));
                        }
                        Some(crate::home::reason(&error).to_owned())
                    }
                };
                if let Some(history) = &table.columns.timers.history
                    && history.read(cx).slot == slot
                {
                    history.update(cx, |history, cx| {
                        history.saving = false;
                        history.error = error;
                        if history.error.is_none() {
                            history.draft = None;
                            if action == TimeSessionAction::Remove
                                && history
                                    .page
                                    .as_ref()
                                    .is_some_and(|page| page.sessions.len() == 1)
                            {
                                history.offset = history.offset.saturating_sub(PAGE_SIZE);
                            }
                            history.load(w, cx);
                        }
                        history.entry_focus().focus(w, cx);
                        cx.notify();
                    });
                } else if let Some(error) = error {
                    table.columns.timers.errors.insert(slot, error);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_time_history(&mut self, slot: Slot, w: &mut Window, cx: &mut Context<Self>) {
        if self.columns.timers.history.is_some()
            || self.recovery.is_some()
            || self.columns.editor.is_some()
        {
            return;
        }
        let Some(column) = self
            .column_definitions()
            .iter()
            .find(|column| column.id == slot.0 && column.kind == ColumnKind::TimeTracking)
        else {
            return;
        };
        let Some(item) = self.item_title(slot.1, cx) else {
            return;
        };
        let title = format!("{} · {item}", column.title);
        let owner = cx.weak_entity();
        let history = cx.new(|cx| History {
            owner: owner.clone(),
            binding: self.binding.clone(),
            board: self.board,
            slot,
            focus: cx.focus_handle(),
            add_focus: cx.focus_handle().tab_stop(true),
            touch: self.presentation.is_touch(),
            editable: self.read.is_editable() && !self.busy(),
            offset: 0,
            page: None,
            loading: false,
            generation: 0,
            saving: self.columns.timers.pending.contains(&slot),
            error: None,
            draft: None,
            request: None,
        });
        self.columns.timers.errors.remove(&slot);
        self.columns.timers.history = Some(history.clone());
        history.update(cx, |history, cx| history.load(w, cx));
        let initial_focus = std::cell::Cell::new(true);
        w.open_dialog(cx, move |shell, w, cx| {
            if initial_focus.replace(false) {
                let history = history.downgrade();
                w.defer(cx, move |w, cx| {
                    if let Some(active) = history.upgrade() {
                        let dialog = active.read(cx);
                        if dialog.owner.upgrade().is_some_and(|table| {
                            table.read(cx).columns.timers.history.as_ref() == Some(&active)
                        }) {
                            dialog.entry_focus().focus(w, cx);
                        }
                    }
                });
            }
            let saving = history.read(cx).saving;
            let owner = owner.clone();
            shell
                .title(title.clone())
                .centered()
                .width(w.rem_size() * 35.)
                .keyboard(!saving)
                .overlay_closable(!saving)
                .close_button(!saving)
                .child(history.clone())
                .on_close(move |_, _, cx| {
                    let _ = owner.update(cx, |table, cx| {
                        table.columns.timers.history = None;
                        cx.notify();
                    });
                })
        });
        cx.notify();
    }

    pub(crate) fn dismiss_time_history(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(history) = &self.columns.timers.history else {
            return false;
        };
        if !history.read(cx).saving {
            self.columns.timers.history = None;
            w.close_dialog(cx);
            cx.notify();
        }
        true
    }
}

struct Draft {
    id: Uuid,
    action: TimeSessionAction,
    revision: i64,
    start: Entity<DatePickerState>,
    end: Entity<DatePickerState>,
}

struct History {
    owner: WeakEntity<Table>,
    binding: session::Session,
    board: Uuid,
    slot: Slot,
    focus: FocusHandle,
    add_focus: FocusHandle,
    touch: bool,
    editable: bool,
    offset: u32,
    page: Option<TrackedHistory>,
    loading: bool,
    generation: u64,
    saving: bool,
    error: Option<String>,
    draft: Option<Draft>,
    request: Option<Task<()>>,
}

impl History {
    fn entry_focus(&self) -> FocusHandle {
        if self.editable && !self.saving && self.draft.is_none() {
            self.add_focus.clone()
        } else {
            self.focus.clone()
        }
    }

    fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.loading = true;
        self.page = None;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
        let (binding, board, (column, item), offset, generation) = (
            self.binding.clone(),
            self.board,
            self.slot,
            self.offset,
            self.generation,
        );
        self.request = Some(cx.spawn_in(w, async move |history, cx| {
            let result = binding
                .time_tracking_history(board, item, column, offset)
                .await;
            let _ = history.update(cx, |history, cx| {
                if history.generation != generation {
                    return;
                }
                history.loading = false;
                match result {
                    Ok(page) => history.page = Some(page),
                    Err(error) => history.error = Some(crate::home::reason(&error).into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn draft(&mut self, session: Option<&TrackedSession>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable || self.saving || self.draft.is_some() {
            return;
        }
        let (id, action, revision, start, end) = match session {
            Some(session) if session.ended_at.is_some() => (
                session.id,
                TimeSessionAction::Edit,
                session.revision,
                Some(session.started_at.as_str()),
                session.ended_at.as_deref(),
            ),
            Some(_) => return,
            None => (Uuid::new_v4(), TimeSessionAction::Add, 0, None, None),
        };
        let make = |initial: Option<&str>, w: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = DatePickerState::new(w, cx)
                    .date_format("%Y-%m-%d %H:%M:%S")
                    .time_precision(TimePrecision::Second)
                    .hour_cycle(HourCycle::H23);
                let local = initial
                    .and_then(crate::inbox::instant_millis)
                    .and_then(|value| {
                        local_time(
                            value,
                            self.binding.utc_offset_minutes_at(value).unwrap_or(0),
                        )
                    });
                state.set_date_time(
                    DateTime::Single(local.and_then(|value| value.parse().ok())),
                    w,
                    cx,
                );
                state
            })
        };
        self.draft = Some(Draft {
            id,
            action,
            revision,
            start: make(start, w, cx),
            end: make(end, w, cx),
        });
        self.focus.focus(w, cx);
        cx.notify();
    }

    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        if !self.editable || self.saving {
            return;
        }
        let read = |state: &Entity<DatePickerState>| {
            let local = state
                .read(cx)
                .date_time()
                .start()?
                .strftime("%Y-%m-%dT%H:%M:%S")
                .to_string();
            let wall_time = crate::inbox::instant_millis(&(local + "Z"))?;
            Some(wall_time_to_utc(wall_time, |at| {
                self.binding.utc_offset_minutes_at(at).unwrap_or(0)
            }))
        };
        let period = read(&draft.start)
            .zip(read(&draft.end))
            .filter(|(start, end)| start <= end && *end <= crate::inbox::now_millis())
            .and_then(|(start, end)| {
                Some((local_time(start, 0)? + "Z", local_time(end, 0)? + "Z"))
            });
        let Some((start, end)) = period else {
            self.error = Some(INVALID_PERIOD.into());
            cx.notify();
            return;
        };
        self.change(
            ChangeTimeSession {
                session_id: draft.id,
                action: draft.action,
                expected_revision: draft.revision,
                start: Some(start),
                end: Some(end),
            },
            w,
            cx,
        );
    }

    fn change(&mut self, input: ChangeTimeSession, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable || self.saving {
            return;
        }
        let slot = self.slot;
        let owner = self.owner.clone();
        // Invoke the board from outside this history entity update so it can
        // reflect the write's busy state back into the same dialog.
        w.defer(cx, move |w, cx| {
            let _ = owner.update(cx, |table, cx| table.change_timer(slot, input, w, cx));
        });
    }
}

fn local_time(instant: i64, offset: i32) -> Option<String> {
    let seconds = instant
        .div_euclid(1_000)
        .checked_add(i64::from(offset) * 60)?;
    let date = super::super::text_cell::civil_key(seconds.div_euclid(86_400))?;
    let clock = seconds.rem_euclid(86_400);
    Some(format!(
        "{date}T{:02}:{:02}:{:02}",
        clock / 3600,
        clock / 60 % 60,
        clock % 60
    ))
}

fn wall_time_to_utc(wall: i64, offset_at: impl Fn(i64) -> i32) -> i64 {
    let before = offset_at(wall.saturating_sub(86_400_000));
    let after = offset_at(wall.saturating_add(86_400_000));
    let candidate = |offset: i32| wall.saturating_sub(i64::from(offset) * 60_000);
    // Match datetime-local: the earlier instant in an overlap, the previous offset across a gap.
    [before, after]
        .into_iter()
        .filter_map(|offset| {
            let instant = candidate(offset);
            (offset_at(instant) == offset).then_some(instant)
        })
        .min()
        .unwrap_or_else(|| candidate(before))
}

fn present_timestamp(utc: &str, personal: &UserPresentation) -> String {
    crate::inbox::instant_millis(utc)
        .and_then(|value| local_time(value, BRISBANE_OFFSET_MINUTES))
        .and_then(|local| {
            crate::item_value::local_timestamp_caption(
                &local[..10],
                &local[11..16],
                personal,
                false,
            )
        })
        .unwrap_or_else(|| utc.to_owned())
}

impl Render for History {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let personal = self.binding.user_presentation();
        let disabled = self.saving || self.draft.is_some();
        let page = self.page.as_ref();
        div()
            .id("time-tracking-dialog")
            .test_support()
            .role(Role::Group)
            .aria_label("Time tracking history")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_3()
            .text_sm()
            .max_h((w.viewport_size().height - w.rem_size() * 9.).max(gpui_kit::px(120.)))
            .overflow_y_scrollbar()
            .when_some(self.error.clone(), |body, error| {
                body.child(
                    div()
                        .id("time-session-error")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .text_color(cx.theme().danger)
                        .child(error),
                )
            })
            .when(page.is_none(), |body| {
                body.child(
                    Button::new("time-session-retry")
                        .label(if self.loading {
                            "Loading sessions…"
                        } else {
                            "Retry"
                        })
                        .disabled(self.loading || self.saving)
                        .self_start()
                        .on_click(cx.listener(|history, _, w, cx| history.load(w, cx))),
                )
            })
            .when(page.is_some_and(|page| page.sessions.is_empty()), |body| {
                body.child(
                    div()
                        .id("time-sessions-empty")
                        .test_support()
                        .aria_label("No sessions recorded.")
                        .child("No sessions recorded."),
                )
            })
            .children(
                page.into_iter()
                    .flat_map(|page| page.sessions.iter())
                    .map(|session| {
                        let id = session.id;
                        let revision = session.revision;
                        let session_for_edit = session.clone();
                        let span = format!(
                            "{} – {}{}",
                            present_timestamp(&session.started_at, &personal),
                            session.ended_at.as_deref().map_or_else(
                                || "Running".into(),
                                |value| present_timestamp(value, &personal)
                            ),
                            if session.edited { " · Edited" } else { "" }
                        );
                        div()
                            .id(key(format!("tracked-session-{id}")))
                            .test_support()
                            .aria_label(format!("{}: {span}", session.actor_name))
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .py_2()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(div().font_semibold().child(session.actor_name.clone()))
                            .child(
                                div()
                                    .id(key(format!("tracked-session-time-{id}")))
                                    .test_support()
                                    .min_w_0()
                                    .max_w_full()
                                    .whitespace_normal()
                                    .child(span),
                            )
                            .when(self.editable && session.ended_at.is_some(), |row| {
                                row.child(
                                    Button::new(key(format!("time-session-edit-{id}")))
                                        .label("Edit")
                                        .disabled(disabled)
                                        .on_click(cx.listener(move |history, _, w, cx| {
                                            history.draft(Some(&session_for_edit), w, cx)
                                        })),
                                )
                                .child(
                                    Button::new(key(format!("time-session-remove-{id}")))
                                        .label("Remove")
                                        .disabled(disabled)
                                        .on_click(cx.listener(move |history, _, w, cx| {
                                            history.change(
                                                ChangeTimeSession {
                                                    session_id: id,
                                                    action: TimeSessionAction::Remove,
                                                    expected_revision: revision,
                                                    start: None,
                                                    end: None,
                                                },
                                                w,
                                                cx,
                                            )
                                        })),
                                )
                            })
                    }),
            )
            .when(
                self.offset > 0 || page.is_some_and(|page| page.has_more),
                |body| {
                    body.child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("time-session-previous")
                                    .label("Previous")
                                    .disabled(disabled || self.loading || self.offset == 0)
                                    .on_click(cx.listener(|history, _, w, cx| {
                                        history.offset = history.offset.saturating_sub(PAGE_SIZE);
                                        history.load(w, cx);
                                    })),
                            )
                            .child(
                                Button::new("time-session-next")
                                    .label("Next")
                                    .disabled(
                                        disabled
                                            || self.loading
                                            || !page.is_some_and(|page| page.has_more),
                                    )
                                    .on_click(cx.listener(|history, _, w, cx| {
                                        history.offset = history.offset.saturating_add(PAGE_SIZE);
                                        history.load(w, cx);
                                    })),
                            ),
                    )
                },
            )
            .when(self.editable && self.draft.is_none(), |body| {
                body.child(
                    Button::new("time-session-add")
                        .label("Add session manually")
                        .track_focus(&self.add_focus)
                        .self_start()
                        .disabled(self.saving)
                        .on_click(cx.listener(|history, _, w, cx| history.draft(None, w, cx))),
                )
            })
            .when_some(self.draft.as_ref(), |body, draft| {
                let fields = [
                    ("time-session-start", "Start (local time)", &draft.start),
                    ("time-session-end", "End (local time)", &draft.end),
                ];
                body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(fields.map(|(id, label, state)| {
                            div()
                                .id(id)
                                .test_support()
                                .role(Role::Group)
                                .aria_label(label)
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(label)
                                .child(
                                    DatePicker::new(state)
                                        .w_full()
                                        .placeholder("Select date and time")
                                        .disabled(self.saving)
                                        .when(self.touch, |picker| picker.large()),
                                )
                        }))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    Button::new("time-session-save")
                                        .label("Save session")
                                        .primary()
                                        .disabled(self.saving)
                                        .on_click(
                                            cx.listener(|history, _, w, cx| history.save(w, cx)),
                                        ),
                                )
                                .child(
                                    Button::new("time-session-cancel")
                                        .label("Cancel")
                                        .disabled(self.saving)
                                        .on_click(cx.listener(|history, _, w, cx| {
                                            history.draft = None;
                                            history.entry_focus().focus(w, cx);
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{TestAppContext, px, size, test::TestWindowExt};

    #[test]
    fn tracked_clock_uses_complete_elapsed_seconds_and_device_dst() {
        let started = "2026-10-07T10:00:00.250Z";
        let start = crate::inbox::instant_millis(started).unwrap();
        let timer = TimeTrackingValue {
            completed_seconds: 3_600,
            running_since: Some(started.into()),
            running_id: Some(Uuid::from_u128(1)),
        };
        assert_eq!(
            crate::item_value::tracked_duration(&timer, start - 1),
            "01:00:00"
        );
        assert_eq!(
            crate::item_value::tracked_duration(&timer, start + 999),
            "01:00:00"
        );
        assert_eq!(
            crate::item_value::tracked_duration(&timer, start + 1_000),
            "01:00:01"
        );

        let parse = |value| crate::inbox::instant_millis(value).unwrap();
        let gap = parse("2026-03-08T07:00:00Z");
        let after_gap = |value| if value < gap { -300 } else { -240 };
        assert_eq!(
            wall_time_to_utc(parse("2026-03-08T02:30:00Z"), after_gap),
            parse("2026-03-08T07:30:00Z")
        );
        let overlap = parse("2026-11-01T06:00:00Z");
        let after_overlap = |value| if value < overlap { -240 } else { -300 };
        assert_eq!(
            wall_time_to_utc(parse("2026-11-01T01:30:00Z"), after_overlap),
            parse("2026-11-01T05:30:00Z")
        );
    }

    #[gpui_kit::test]
    fn time_tracking_retries_start_pauses_and_saves_a_retained_manual_session(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let column = Uuid::from_u128(501);
        let item = Uuid::from_u128(59);
        let toggle = format!("time-tracking-toggle-{column}-{item}");
        let trigger = format!("time-tracking-history-{column}-{item}");
        let error = format!("time-tracking-error-{column}-{item}");
        let mut read = super::super::tests::snapshot(160);
        read.columns[1].kind = ColumnKind::TimeTracking;
        read.columns[1].title = "Time tracking".into();
        for cell in &mut read.cells {
            cell.value = CellValue::TimeTracking(TimeTrackingValue::default());
        }
        let started = "2026-11-30T00:00:00.250Z";
        let original = TrackedSession {
            id: Uuid::nil(),
            actor_id: read.actor_id,
            actor_name: "Board owner".into(),
            started_at: started.into(),
            ended_at: None,
            revision: 1,
            edited: false,
        };
        let completed = TrackedSession {
            ended_at: Some("2026-11-30T00:00:14.250Z".into()),
            revision: 2,
            ..original.clone()
        };
        let manual = TrackedSession {
            started_at: "2026-11-29T00:15:00Z".into(),
            ended_at: Some("2026-11-29T00:16:00Z".into()),
            edited: true,
            ..completed.clone()
        };
        let previously_completed = TrackedSession {
            id: Uuid::from_u128(701),
            ..completed.clone()
        };
        let history = |sessions| TrackedHistory {
            sessions,
            has_more: false,
        };
        let accepted = |revision, seconds, running: bool| {
            TimeSessionOutcome::Accepted(TypedCell {
                item_id: item,
                column_id: column,
                revision,
                value: CellValue::TimeTracking(TimeTrackingValue {
                    completed_seconds: seconds,
                    running_since: running.then(|| started.into()),
                    running_id: running.then_some(Uuid::nil()),
                }),
            })
        };
        let start = ChangeTimeSession {
            session_id: Uuid::nil(),
            action: TimeSessionAction::Start,
            expected_revision: 0,
            start: None,
            end: None,
        };
        let stop = ChangeTimeSession {
            action: TimeSessionAction::Stop,
            ..start.clone()
        };
        let add = ChangeTimeSession {
            action: TimeSessionAction::Add,
            start: Some(manual.started_at.clone()),
            end: manual.ended_at.clone(),
            ..start.clone()
        };
        let start_error = "The timer is already running. Refresh to see it.";
        let add_error = "That session ID is already used.";
        let binding = session::Session::with_time_tracking_for_tests(
            history(Vec::new()),
            vec![
                (
                    start.clone(),
                    TimeSessionOutcome::Rejected(start_error.into()),
                    history(Vec::new()),
                ),
                (start, accepted(2, 0, true), history(vec![original])),
                (
                    stop,
                    accepted(3, 14, false),
                    history(vec![completed.clone()]),
                ),
                (
                    add.clone(),
                    TimeSessionOutcome::Rejected(add_error.into()),
                    history(vec![previously_completed.clone()]),
                ),
                (
                    add,
                    accepted(4, 74, false),
                    history(vec![previously_completed, manual]),
                ),
            ],
        )
        .with_local_offset(|| Some(600));

        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding = binding;
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("time tracking", cx);
            w.click("choose-time-tracking-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Time tracking"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            w.click("column-cancel", cx);
            w.click("add-input-g-a", cx);
            w.input("Retained work", cx);
            assert_eq!(
                w.find(trigger.clone()).label(),
                Some("Time tracking history for Ink, 00:00:00")
            );
            assert_eq!(w.find(toggle.clone()).label(), Some("Start timer for Ink"));
            w.click(toggle.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(error.clone()).label(), Some(start_error));
            w.click(toggle.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(toggle.clone()).label(), Some("Pause timer for Ink"));
            assert!(w.try_find(error).is_none());
            assert!(table.read(cx).columns.timers.tick.is_some());
            w.click(trigger.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let history = table
                .read(cx)
                .columns
                .timers
                .history
                .as_ref()
                .unwrap()
                .read(cx);
            let running = &history.page.as_ref().unwrap().sessions[0];
            assert!(
                w.find(format!("tracked-session-{}", running.id))
                    .label()
                    .unwrap()
                    .ends_with(" – Running")
            );
            assert!(
                w.try_find(format!("time-session-edit-{}", running.id))
                    .is_none()
            );
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(table.read(cx).columns.timers.history.is_none());
            w.click(toggle, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(trigger.clone()).label(),
                Some("Time tracking history for Ink, 00:00:14")
            );
            assert!(table.read(cx).columns.timers.tick.is_none());
            w.click(trigger.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("time-session-add", cx);
            w.click("time-session-save", cx);
            assert_eq!(w.find("time-session-error").label(), Some(INVALID_PERIOD));
            assert_eq!(
                w.find("time-session-start").label(),
                Some("Start (local time)")
            );
            assert_eq!(w.find("time-session-end").label(), Some("End (local time)"));
            let history = table.read(cx).columns.timers.history.as_ref().unwrap();
            let draft = history.read(cx).draft.as_ref().unwrap();
            let (start, end) = (draft.start.clone(), draft.end.clone());
            start.update(cx, |state, cx| {
                state.set_date_time(DateTime::Single("2026-11-29T10:15:00".parse().ok()), w, cx)
            });
            end.update(cx, |state, cx| {
                state.set_date_time(DateTime::Single("2026-11-29T10:16:00".parse().ok()), w, cx)
            });
            w.click("time-session-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("time-session-error").label(), Some(add_error));
            let history = table
                .read(cx)
                .columns
                .timers
                .history
                .as_ref()
                .unwrap()
                .read(cx);
            assert_eq!(
                history
                    .draft
                    .as_ref()
                    .unwrap()
                    .start
                    .read(cx)
                    .date_time()
                    .format("%H:%M:%S")
                    .as_deref(),
                Some("10:15:00")
            );
            w.click("time-session-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.simulate_window_resize(window, size(px(280.), px(800.)));
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let history = table
                .read(cx)
                .columns
                .timers
                .history
                .as_ref()
                .unwrap()
                .read(cx);
            let sessions = &history.page.as_ref().unwrap().sessions;
            assert_eq!(sessions.len(), 2);
            assert!(history.draft.is_none());
            let edited = sessions.iter().find(|session| session.edited).unwrap().id;
            let row = w.find(format!("tracked-session-{edited}"));
            assert!(row.label().unwrap().ends_with(" · Edited"));
            let timestamps = w.find(format!("tracked-session-time-{edited}")).bounds();
            assert!(timestamps.size.height > px(22.));
            assert!(timestamps.right() <= row.bounds().right());
            for action in ["edit", "remove"] {
                assert!(
                    w.find(format!("time-session-{action}-{edited}"))
                        .bounds()
                        .right()
                        <= row.bounds().right()
                );
            }
            table.update(cx, |table, cx| assert!(table.dismiss_top(w, cx)));
        })
        .unwrap();
        cx.simulate_window_resize(window, size(px(1000.), px(800.)));
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(table.read(cx).columns.timers.history.is_none());
            assert_eq!(
                w.find(trigger.clone()).label(),
                Some("Time tracking history for Ink, 00:01:14")
            );
            assert_eq!(w.find("add-input-g-a").value(), Some("Retained work"));
            assert_eq!(table.read(cx).read.groups()[0].items()[0].revision, 4);
        })
        .unwrap();
    }
}
