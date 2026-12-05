use super::*;
use boardcraft_mobile_edit_client::{
    MirrorBoardChoice, MirrorNumbers, MirrorSettings, MirrorTarget,
};
use gpui_kit::component::checkbox::Checkbox;

const INVALID: &str = "Choose a Connect boards column and one accessible Text, Number, Date or Status column of the same type on each selected board.";

struct TargetField {
    board: MirrorBoardChoice,
    select: Entity<SelectState<Vec<Choice<Option<Uuid>>>>>,
    _event: Subscription,
}

pub(in crate::groups::columns) struct Draft {
    settings: Option<MirrorSettings>,
    connection: Entity<SelectState<Vec<Choice<Uuid>>>>,
    numbers: Entity<SelectState<Vec<Choice<MirrorNumbers>>>>,
    fields: Vec<TargetField>,
    loading: bool,
    error: Option<EditError>,
    request: Option<Task<()>>,
    _events: [Subscription; 2],
}

impl Draft {
    pub(in crate::groups::columns) fn new(
        settings: Option<MirrorSettings>,
        snapshot: &ColumnTable,
        w: &mut Window,
        cx: &mut Context<ColumnEditor>,
    ) -> Self {
        let connection = cx.new(|cx| {
            let choices = connections(snapshot);
            let selected = settings.as_ref().and_then(|settings| {
                choices
                    .iter()
                    .position(|choice| choice.value == settings.connection_column_id)
            });
            SelectState::new(choices, selected.map(IndexPath::new), w, cx)
        });
        let numbers = cx.new(|cx| {
            let choices = [
                Choice::new(MirrorNumbers::Average, "Average"),
                Choice::new(MirrorNumbers::Maximum, "Maximum"),
                Choice::new(MirrorNumbers::Minimum, "Minimum"),
                Choice::new(MirrorNumbers::Sum, "Sum"),
            ]
            .to_vec();
            let mode = settings
                .as_ref()
                .map_or(MirrorNumbers::Sum, |settings| settings.numbers.clone());
            let index = choices
                .iter()
                .position(|choice| choice.value == mode)
                .map(IndexPath::new);
            SelectState::new(choices, index, w, cx)
        });
        let choose_connection = cx.subscribe_in(&connection, w, |editor, _, event, w, cx| {
            if editor.interaction_busy(cx) || editor.kind != ColumnKind::Mirror {
                return;
            }
            let SelectEvent::Confirm(Some(connection_column_id)) = event else {
                return;
            };
            let Some(draft) = &mut editor.mirror else {
                return;
            };
            if draft
                .settings
                .as_ref()
                .is_some_and(|settings| settings.connection_column_id == *connection_column_id)
            {
                return;
            }
            draft.settings = Some(MirrorSettings {
                connection_column_id: *connection_column_id,
                targets: Vec::new(),
                numbers: MirrorNumbers::Sum,
                done_only: false,
            });
            draft.numbers.update(cx, |select, cx| {
                select.set_selected_value(&MirrorNumbers::Sum, w, cx)
            });
            draft.load(editor.binding.clone(), editor.board, w, cx);
        });
        let choose_numbers = cx.subscribe_in(&numbers, w, |editor, _, event, _, cx| {
            if editor.interaction_busy(cx) || editor.kind != ColumnKind::Mirror {
                return;
            }
            if let SelectEvent::Confirm(Some(numbers)) = event
                && let Some(settings) = editor
                    .mirror
                    .as_mut()
                    .and_then(|draft| draft.settings.as_mut())
            {
                settings.numbers = numbers.clone();
                cx.notify();
            }
        });
        Self {
            settings,
            connection,
            numbers,
            fields: Vec::new(),
            loading: false,
            error: None,
            request: None,
            _events: [choose_connection, choose_numbers],
        }
    }

    pub(in crate::groups::columns) fn refresh_connections(
        &mut self,
        snapshot: &ColumnTable,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.connection.update(cx, |select, cx| {
            select.set_items(connections(snapshot), w, cx)
        });
    }

    pub(in crate::groups::columns) fn load(
        &mut self,
        binding: session::Session,
        board: Uuid,
        w: &mut Window,
        cx: &mut Context<ColumnEditor>,
    ) {
        let Some(connection) = self
            .settings
            .as_ref()
            .map(|settings| settings.connection_column_id)
        else {
            return;
        };
        self.fields.clear();
        self.loading = true;
        self.error = None;
        self.request = Some(cx.spawn_in(w, async move |editor, cx| {
            let result = binding.mirror_choices(board, connection).await;
            let _ = editor.update_in(cx, |editor, w, cx| {
                let Some(draft) = &mut editor.mirror else {
                    return;
                };
                if draft
                    .settings
                    .as_ref()
                    .is_none_or(|settings| settings.connection_column_id != connection)
                {
                    return;
                }
                draft.loading = false;
                match result {
                    Ok(boards) => draft.accept(boards, w, cx),
                    Err(error) => draft.error = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn accept(
        &mut self,
        boards: Vec<MirrorBoardChoice>,
        w: &mut Window,
        cx: &mut Context<ColumnEditor>,
    ) {
        self.fields = boards
            .into_iter()
            .map(|board| {
                let id = board.id;
                let select = cx.new(|cx| SelectState::new(Vec::new(), None, w, cx));
                let event = cx.subscribe_in(&select, w, move |editor, _, event, w, cx| {
                    if editor.interaction_busy(cx) || editor.kind != ColumnKind::Mirror {
                        return;
                    }
                    let SelectEvent::Confirm(Some(field)) = event else {
                        return;
                    };
                    let Some(draft) = &mut editor.mirror else {
                        return;
                    };
                    let Some(settings) = &mut draft.settings else {
                        return;
                    };
                    settings.targets.retain(|target| target.board_id != id);
                    if let Some(column_id) = *field {
                        settings.targets.push(MirrorTarget {
                            board_id: id,
                            column_id,
                        });
                    }
                    draft.sync_fields(w, cx);
                    cx.notify();
                });
                TargetField {
                    board,
                    select,
                    _event: event,
                }
            })
            .collect();
        self.sync_fields(w, cx);
    }

    fn kind_of(&self, target: &MirrorTarget) -> Option<ColumnKind> {
        self.fields
            .iter()
            .find(|field| field.board.id == target.board_id)?
            .board
            .columns
            .iter()
            .find(|column| column.id == target.column_id)
            .map(|column| column.kind)
    }

    fn sync_fields(&self, w: &mut Window, cx: &mut App) {
        let Some(settings) = &self.settings else {
            return;
        };
        for field in &self.fields {
            let kind = settings
                .targets
                .iter()
                .find(|target| target.board_id != field.board.id)
                .and_then(|target| self.kind_of(target));
            let selected = settings
                .targets
                .iter()
                .find(|target| target.board_id == field.board.id)
                .map(|target| target.column_id);
            let options = std::iter::once(Choice::new(None, "Choose a field"))
                .chain(
                    field
                        .board
                        .columns
                        .iter()
                        .filter(|column| kind.is_none_or(|kind| kind == column.kind))
                        .map(|column| Choice::new(Some(column.id), column.name.clone())),
                )
                .collect();
            field.select.update(cx, |select, cx| {
                select.set_items(options, w, cx);
                select.set_selected_value(&selected, w, cx);
            });
        }
    }

    pub(in crate::groups::columns) fn retained(&self) -> Option<&MirrorSettings> {
        self.settings.as_ref()
    }

    pub(in crate::groups::columns) fn settings(
        &self,
    ) -> Result<Option<MirrorSettings>, &'static str> {
        let Some(settings) = &self.settings else {
            return Ok(None);
        };
        let kind = settings
            .targets
            .first()
            .and_then(|target| self.kind_of(target));
        if kind.is_none()
            || settings
                .targets
                .iter()
                .any(|target| self.kind_of(target) != kind)
        {
            return Err(INVALID);
        }
        Ok(Some(settings.clone()))
    }

    pub(in crate::groups::columns) fn render(
        &self,
        has_connections: bool,
        busy: bool,
        touch: bool,
        cx: &mut Context<ColumnEditor>,
    ) -> impl IntoElement {
        let kind = self
            .settings
            .as_ref()
            .and_then(|settings| settings.targets.first())
            .and_then(|target| self.kind_of(target));
        div()
            .id("column-mirror")
            .role(Role::Group)
            .aria_label("Mirror connected values")
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(rems(0.5))
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Mirror connected values"),
            )
            .child("Connect boards column")
            .child(
                Select::new(&self.connection)
                    .id("column-mirror-connection")
                    .w_full()
                    .accessibility_label("Connect boards column")
                    .placeholder("Choose a connection")
                    .disabled(busy || !has_connections)
                    .when(touch, |select| select.large()),
            )
            .when(!has_connections, |body| {
                body.child("Add a Connect boards column to choose a field to mirror.")
            })
            .when(self.loading, |body| {
                body.child(
                    div()
                        .id("mirror-choices-loading")
                        .role(Role::Status)
                        .child("Loading linked fields…"),
                )
            })
            .children(self.fields.iter().map(|field| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(field.board.name.clone())
                    .child(
                        Select::new(&field.select)
                            .id(key(format!("column-mirror-field-{}", field.board.id)))
                            .w_full()
                            .accessibility_label(field.board.name.clone())
                            .placeholder("Choose a field")
                            .disabled(busy)
                            .when(touch, |select| select.large()),
                    )
            }))
            .when(kind == Some(ColumnKind::Number), |body| {
                body.child("Combine numbers").child(
                    Select::new(&self.numbers)
                        .id("column-mirror-numbers")
                        .w_full()
                        .accessibility_label("Combine numbers")
                        .disabled(busy)
                        .when(touch, |select| select.large()),
                )
            })
            .when(kind == Some(ColumnKind::Status), |body| {
                body.child(
                    Checkbox::new("column-mirror-done-only")
                        .label("Show what's done")
                        .checked(
                            self.settings
                                .as_ref()
                                .is_some_and(|settings| settings.done_only),
                        )
                        .disabled(busy)
                        .on_change(cx.listener(|editor, checked, _, cx| {
                            if editor.interaction_busy(cx) {
                                return;
                            }
                            if let Some(settings) = editor
                                .mirror
                                .as_mut()
                                .and_then(|draft| draft.settings.as_mut())
                            {
                                settings.done_only = *checked;
                                cx.notify();
                            }
                        })),
                )
            })
            .when_some(self.error.as_ref(), |body, error| {
                let message = crate::home::reason(error);
                body.child(
                    div()
                        .id("mirror-choices-error")
                        .role(Role::Alert)
                        .child(message),
                )
                .child(
                    Button::new("mirror-choices-retry")
                        .label("Retry")
                        .self_start()
                        .disabled(busy)
                        .on_click(cx.listener(|editor, _, w, cx| {
                            if let Some(draft) = &mut editor.mirror {
                                draft.load(editor.binding.clone(), editor.board, w, cx);
                            }
                        })),
                )
            })
    }
}

fn connections(snapshot: &ColumnTable) -> Vec<Choice<Uuid>> {
    let mut definitions = snapshot
        .columns
        .iter()
        .chain(&snapshot.hidden_columns)
        .filter(|column| column.kind == ColumnKind::ConnectBoards)
        .collect::<Vec<_>>();
    definitions.sort_by_key(|column| column.position);
    definitions
        .into_iter()
        .map(|column| Choice::new(column.id, column.title.clone()))
        .collect()
}

pub(in crate::groups::columns) fn has_connections(snapshot: &ColumnTable) -> bool {
    snapshot
        .columns
        .iter()
        .chain(&snapshot.hidden_columns)
        .any(|column| column.kind == ColumnKind::ConnectBoards)
}
