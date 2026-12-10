//! The board Integrate surface: the reference's Create/Manage catalogue and the
//! saved per-board Aircall setup. Delivery to the provider belongs to the
//! integration service, so this surface saves and displays the board setup.
use super::*;
use boardcraft_mobile_edit_client::{BoardIntegration, ColumnKind, SaveBoardIntegration};
use gpui_kit::base::Selectable;

const NAME_LIMIT: usize = 160;

#[derive(Clone, Copy, PartialEq, Eq)]
enum IntegrationsTab {
    Create,
    Manage,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IntegrationCategory {
    Explore,
    Communication,
    Api,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ManageTab {
    Integrations,
    History,
}

struct IntegrationDraft {
    id: Uuid,
    revision: i64,
    kind: &'static str,
    group: Option<String>,
    phone: Option<Uuid>,
    reported_by: Option<Uuid>,
    message: Option<Uuid>,
    enabled: bool,
    has_token: bool,
}

pub(crate) struct BoardIntegrationsDialog {
    owner: WeakEntity<Workspace>,
    services: Rc<dyn WorkspaceTransport>,
    board: Uuid,
    board_name: String,
    pub(crate) touch: bool,
    groups: Vec<(String, String)>,
    columns: Vec<(Uuid, String, ColumnKind)>,
    tab: IntegrationsTab,
    category: IntegrationCategory,
    manage_tab: ManageTab,
    search: Entity<InputState>,
    name: Entity<InputState>,
    token: Entity<InputState>,
    integrations: Option<Vec<BoardIntegration>>,
    loading: bool,
    error: Option<EditError>,
    notice: Option<String>,
    draft: Option<IntegrationDraft>,
    pub(crate) saving: bool,
    _search_events: Subscription,
    _name_events: Subscription,
    _token_events: Subscription,
}

impl BoardIntegrationsDialog {
    pub(crate) fn new(
        owner: WeakEntity<Workspace>,
        services: Rc<dyn WorkspaceTransport>,
        entry: BoardRecord,
        groups: Vec<(String, String)>,
        columns: Vec<(Uuid, String, ColumnKind)>,
        touch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search integrations"));
        let name = cx.new(|cx| {
            InputState::new(w, cx).validate(|value, _| value.encode_utf16().count() <= NAME_LIMIT)
        });
        let token = cx.new(|cx| InputState::new(w, cx));
        let search_events = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let name_events = cx.subscribe(&name, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let token_events = cx.subscribe(&token, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let mut dialog = Self {
            owner,
            services,
            board: entry.id,
            board_name: entry.name,
            touch,
            groups,
            columns,
            tab: IntegrationsTab::Create,
            category: IntegrationCategory::Explore,
            manage_tab: ManageTab::Integrations,
            search,
            name,
            token,
            integrations: None,
            loading: true,
            error: None,
            notice: None,
            draft: None,
            saving: false,
            _search_events: search_events,
            _name_events: name_events,
            _token_events: token_events,
        };
        dialog.load(w, cx);
        dialog
    }

    /// Read the saved integrations once when the dialog opens.
    pub(crate) fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
        let board = self.board;
        self.loading = true;
        cx.spawn_in(w, async move |view, cx| {
            let result = services.integrations(board).await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.loading = false;
                match result {
                    Ok(rows) => view.integrations = Some(rows),
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            let owner = view.owner.clone();
                            let _ =
                                owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                        }
                        view.error = Some(error);
                    }
                }
                cx.notify();
                w.refresh();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn title(&self) -> String {
        format!("Integrate · {}", self.board_name)
    }

    fn close(&self, w: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let owner = self.owner.clone();
        let _ = owner.update(cx, |owner, cx| {
            if owner.board_integrations.as_ref() == Some(&entity) {
                owner.board_integrations = None;
                w.close_dialog(cx);
                cx.notify();
            }
        });
    }

    fn text_columns(&self) -> Vec<(String, String)> {
        self.columns
            .iter()
            .filter(|(_, _, kind)| *kind == ColumnKind::Text)
            .map(|(id, title, _)| (id.to_string(), title.clone()))
            .collect()
    }

    fn message_columns(&self) -> Vec<(String, String)> {
        self.columns
            .iter()
            .filter(|(_, _, kind)| matches!(kind, ColumnKind::Text | ColumnKind::LongText))
            .map(|(id, title, _)| (id.to_string(), title.clone()))
            .collect()
    }

    fn begin(
        &mut self,
        kind: &'static str,
        integration: Option<BoardIntegration>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = integration.as_ref().map_or_else(
            || {
                if kind == "sms" {
                    "Aircall · Log an SMS"
                } else {
                    "Aircall · Log a call"
                }
            },
            |entry| entry.name.as_str(),
        );
        let title = title.to_owned();
        self.name
            .update(cx, |input, cx| input.set_value(title, w, cx));
        self.token
            .update(cx, |input, cx| input.set_value(String::new(), w, cx));
        self.error = None;
        self.notice = None;
        self.draft = Some(match integration {
            Some(entry) => IntegrationDraft {
                id: entry.id,
                revision: entry.revision,
                kind: if entry.is_sms() { "sms" } else { "call" },
                group: Some(entry.group_id),
                phone: entry.phone_column_id,
                reported_by: entry.reported_by_column_id,
                message: entry.message_column_id,
                enabled: entry.enabled,
                has_token: entry.has_token,
            },
            None => IntegrationDraft {
                id: Uuid::new_v4(),
                revision: 0,
                kind,
                group: self.groups.first().map(|(id, _)| id.clone()),
                phone: None,
                reported_by: None,
                message: None,
                enabled: false,
                has_token: false,
            },
        });
        cx.notify();
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.draft = None;
        self.error = None;
        self.notice = Some("Draft discarded.".into());
        cx.notify();
    }

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        if self.saving {
            return;
        }
        let Some(group) = draft.group.clone() else {
            self.error = Some(EditError::InvalidDraft);
            cx.notify();
            return;
        };
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.error = Some(EditError::InvalidDraft);
            cx.notify();
            return;
        }
        let token = self.token.read(cx).value().trim().to_owned();
        let input = SaveBoardIntegration {
            id: draft.id,
            revision: draft.revision,
            name,
            kind: draft.kind.to_owned(),
            group_id: group,
            phone_column_id: draft.phone,
            reported_by_column_id: draft.reported_by,
            message_column_id: draft.message,
            enabled: draft.enabled,
            token: (!token.is_empty()).then_some(token),
        };
        let services = self.services.clone();
        let board = self.board;
        self.saving = true;
        self.error = None;
        cx.spawn_in(w, async move |view, cx| {
            let result = services.save_integration(board, input).await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.saving = false;
                match result {
                    Ok(accepted) => {
                        let rows = view.integrations.get_or_insert_with(Vec::new);
                        rows.retain(|row| row.id != accepted.id);
                        rows.insert(0, accepted);
                        view.draft = None;
                        view.tab = IntegrationsTab::Manage;
                        view.manage_tab = ManageTab::Integrations;
                        view.notice = None;
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            let owner = view.owner.clone();
                            let _ =
                                owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                        }
                        view.error = Some(error);
                    }
                }
                cx.notify();
                w.refresh();
            });
        })
        .detach();
        cx.notify();
    }

    /// Enable or pause through the same accepted-revision save the reference
    /// uses, so a concurrent setup change is a conflict rather than a copy.
    fn toggle(&mut self, entry: BoardIntegration, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let input = SaveBoardIntegration {
            id: entry.id,
            revision: entry.revision,
            name: entry.name.clone(),
            kind: entry.kind.clone(),
            group_id: entry.group_id.clone(),
            phone_column_id: entry.phone_column_id,
            reported_by_column_id: entry.reported_by_column_id,
            message_column_id: entry.message_column_id,
            enabled: !entry.enabled,
            token: None,
        };
        let services = self.services.clone();
        let board = self.board;
        self.saving = true;
        self.error = None;
        cx.spawn_in(w, async move |view, cx| {
            let result = services.save_integration(board, input).await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.saving = false;
                match result {
                    Ok(accepted) => {
                        if let Some(rows) = view.integrations.as_mut() {
                            if let Some(row) = rows.iter_mut().find(|row| row.id == accepted.id) {
                                *row = accepted;
                            }
                        }
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            let owner = view.owner.clone();
                            let _ =
                                owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                        }
                        view.error = Some(error);
                    }
                }
                cx.notify();
                w.refresh();
            });
        })
        .detach();
        cx.notify();
    }

    fn group_name(&self, id: &str) -> String {
        self.groups
            .iter()
            .find(|(group, _)| group == id)
            .map_or_else(|| "Unavailable group".to_owned(), |(_, name)| name.clone())
    }

    fn template_ids(&self) -> [(&'static str, &'static str, &'static str, &'static str); 2] {
        [
            (
                "call",
                "Aircall · Log a call",
                "When a call ends, log the call as an item in this board.",
                "calls phone communication webhook",
            ),
            (
                "sms",
                "Aircall · Log an SMS",
                "Log received and sent SMS in a board tab.",
                "text message sms communication webhook",
            ),
        ]
    }
}

impl Render for BoardIntegrationsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let secondary = theme.muted_foreground;
        let border = theme.border;
        let saving = self.saving;
        let query = self.search.read(cx).value().trim().to_lowercase();
        let count = self.integrations.as_ref().map_or(0, Vec::len);

        let mut body = div().flex().flex_col().gap_3().py_3().w_full();
        let tab_button = |id: &'static str, label: String, active: bool| {
            Button::new(id)
                .small()
                .label(label)
                .selected(active)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.draft = None;
                    view.tab = if id == "integrations-tab-manage" {
                        IntegrationsTab::Manage
                    } else {
                        IntegrationsTab::Create
                    };
                    cx.notify();
                }))
        };
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(tab_button(
                    "integrations-tab-create",
                    "Create".into(),
                    self.tab == IntegrationsTab::Create,
                ))
                .child(tab_button(
                    "integrations-tab-manage",
                    format!("Manage / {count}"),
                    self.tab == IntegrationsTab::Manage,
                ))
                .child(div().flex_1())
                .child(
                    Button::new("integrations-close")
                        .ghost()
                        .small()
                        .label("Close")
                        .disabled(saving)
                        .on_click(cx.listener(|view, _, w, cx| view.close(w, cx))),
                ),
        );
        body = body.children(error_notice(self.error.as_ref(), cx));
        body = body.children(
            self.notice
                .clone()
                .map(|notice| div().text_sm().text_color(secondary).child(notice)),
        );

        if let Some(draft) = &self.draft {
            body = body.child(self.render_editor(draft, cx));
        } else {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Search integrations"),
                    )
                    .child(
                        Input::new(&self.search)
                            .id("integrations-search")
                            .aria_label("Search integrations")
                            .h(px(38.)),
                    ),
            );
            body = match self.tab {
                IntegrationsTab::Create => body.child(self.render_catalogue(&query, cx)),
                IntegrationsTab::Manage => body.child(self.render_manage(&query, cx)),
            };
        }
        body.border_t_1().border_color(border).pt_3()
    }
}

impl BoardIntegrationsDialog {
    fn render_catalogue(&self, query: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let secondary = theme.muted_foreground;
        let border = theme.border;
        let loading = self.integrations.is_none() && self.loading;
        let templates = if self.category == IntegrationCategory::Api {
            Vec::new()
        } else {
            self.template_ids()
                .into_iter()
                .filter(|(_, title, _, keywords)| {
                    format!("{} {keywords}", title.to_lowercase()).contains(query)
                })
                .collect::<Vec<_>>()
        };
        let show_aircall = !templates.is_empty();
        let show_api = self.category != IntegrationCategory::Communication
            && "api custom apps graphql personal key access".contains(query);
        let results = templates.len() + usize::from(show_aircall) + 2 * usize::from(show_api);

        let category = |id: &'static str, label: &'static str, category: IntegrationCategory| {
            let active = self.category == category;
            Button::new(id)
                .ghost()
                .small()
                .justify_start()
                .w_full()
                .label(label)
                .selected(active)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.category = category;
                    cx.notify();
                }))
        };

        let mut content = div().flex().flex_col().gap_2();
        if templates.is_empty() && !show_api {
            content = content.child(
                div()
                    .text_sm()
                    .text_color(secondary)
                    .child("No matching integrations."),
            );
        }
        content = content.child(
            div()
                .id("integrations-results-count")
                .text_sm()
                .text_color(secondary)
                .child(format!("{results} results found")),
        );
        if show_aircall || show_api {
            content = content.child(div().font_weight(FontWeight::SEMIBOLD).child("Apps"));
            let mut apps = div().flex().flex_col().gap_2();
            if show_aircall {
                apps = apps.child(integration_app(
                    "Aircall",
                    "Calls and SMS",
                    "A",
                    border,
                    secondary,
                ));
            }
            if show_api {
                apps = apps.child(integration_app(
                    "API & custom apps",
                    "The reference app GraphQL",
                    "{ }",
                    border,
                    secondary,
                ));
            }
            content = content.child(apps);
        }
        for (kind, title, detail, _) in templates {
            let enabled = !loading && !self.saving;
            content = content.child(
                div()
                    .id(SharedString::from(format!("integration-template-{kind}")))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .border_1()
                    .border_color(border)
                    .rounded_md()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_sm().text_color(secondary).child(detail))
                    .child(
                        div().flex().justify_end().child(
                            Button::new(SharedString::from(format!("integration-use-{kind}")))
                                .outline()
                                .small()
                                .label("Use template")
                                .disabled(!enabled)
                                .accessibility_label(format!("Use template: {title}"))
                                .on_click(cx.listener(move |view, _, w, cx| {
                                    view.begin(kind, None, w, cx);
                                })),
                        ),
                    ),
            );
        }
        if show_api {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .border_1()
                    .border_color(border)
                    .rounded_md()
                    .child(
                        div().child("Connect a custom app using the reference app's existing GraphQL API."),
                    )
                    .child(div().text_sm().text_color(secondary).child(
                        "For clients that control the URL, Authorization header and GraphQL \
                         request. No provider connector is implied.",
                    ))
                    .child(
                        div().flex().justify_end().child(
                            Button::new("integration-api-access")
                                .outline()
                                .small()
                                .label("Set up API access")
                                .disabled(true),
                        ),
                    ),
            );
        }
        div()
            .flex()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w(px(170.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Categories"))
                    .child(category(
                        "integration-category-all",
                        "Explore",
                        IntegrationCategory::Explore,
                    ))
                    .child(category(
                        "integration-category-communication",
                        "Communication",
                        IntegrationCategory::Communication,
                    ))
                    .child(category(
                        "integration-category-api",
                        "API & custom apps",
                        IntegrationCategory::Api,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .min_w_0()
                    .flex_1()
                    .child(content),
            )
    }

    fn render_editor(&self, draft: &IntegrationDraft, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let secondary = theme.muted_foreground;
        let border = theme.border;
        let saving = self.saving;
        let sms = draft.kind == "sms";
        let group = draft
            .group
            .as_ref()
            .map(|id| self.group_name(id))
            .unwrap_or_else(|| "Choose a group".into());
        let phone = draft.phone.map_or_else(
            || "None".to_owned(),
            |id| {
                self.columns
                    .iter()
                    .find(|(column, _, _)| *column == id)
                    .map_or_else(
                        || "Unavailable column".to_owned(),
                        |(_, title, _)| title.clone(),
                    )
            },
        );
        let reporter = draft.reported_by.map_or_else(
            || "None".to_owned(),
            |id| {
                self.columns
                    .iter()
                    .find(|(column, _, _)| *column == id)
                    .map_or_else(
                        || "Unavailable column".to_owned(),
                        |(_, title, _)| title.clone(),
                    )
            },
        );
        let message = draft.message.map_or_else(
            || "Choose a column".to_owned(),
            |id| {
                self.columns
                    .iter()
                    .find(|(column, _, _)| *column == id)
                    .map_or_else(
                        || "Unavailable column".to_owned(),
                        |(_, title, _)| title.clone(),
                    )
            },
        );
        let text_columns = self.text_columns();
        let mut phone_choices = vec![("none".to_owned(), "None".to_owned())];
        phone_choices.extend(text_columns.iter().cloned());
        let mut reporter_choices = vec![("none".to_owned(), "None".to_owned())];
        reporter_choices.extend(text_columns.iter().cloned());
        let message_choices = self.message_columns();

        let mut fields = div().flex().flex_col().gap_3();
        fields = fields.child(field(
            "Name",
            Input::new(&self.name)
                .id("integration-name")
                .aria_label("Name")
                .h(px(38.))
                .disabled(saving),
        ));
        fields = fields.child(field(
            "Group",
            choice_button(
                cx.weak_entity(),
                "integration-group",
                "Group",
                group,
                self.groups.clone(),
                saving,
                |view, value, _, cx| {
                    if let Some(draft) = view.draft.as_mut() {
                        draft.group = Some(value);
                    }
                    cx.notify();
                },
            ),
        ));
        if sms {
            fields = fields.child(field(
                "Message body column",
                choice_button(
                    cx.weak_entity(),
                    "integration-message-column",
                    "Message body column",
                    message,
                    message_choices,
                    saving,
                    |view, value, _, cx| {
                        if let Some(draft) = view.draft.as_mut() {
                            draft.message = Uuid::parse_str(&value).ok();
                        }
                        cx.notify();
                    },
                ),
            ));
        } else {
            fields = fields.child(field(
                "Phone column",
                choice_button(
                    cx.weak_entity(),
                    "integration-phone-column",
                    "Phone column",
                    phone,
                    phone_choices,
                    saving,
                    |view, value, _, cx| {
                        if let Some(draft) = view.draft.as_mut() {
                            draft.phone = Uuid::parse_str(&value).ok();
                        }
                        cx.notify();
                    },
                ),
            ));
            fields = fields.child(field(
                "Reported by column",
                choice_button(
                    cx.weak_entity(),
                    "integration-reported-by",
                    "Reported by column",
                    reporter,
                    reporter_choices,
                    saving,
                    |view, value, _, cx| {
                        if let Some(draft) = view.draft.as_mut() {
                            draft.reported_by = Uuid::parse_str(&value).ok();
                        }
                        cx.notify();
                    },
                ),
            ));
        }
        fields = fields.child(field(
            "Aircall webhook token",
            Input::new(&self.token)
                .id("integration-token")
                .aria_label("Aircall webhook token")
                .h(px(38.))
                .disabled(saving),
        ));
        fields = fields.child(
            div()
                .text_sm()
                .text_color(secondary)
                .child(if draft.has_token {
                    "A token is stored; leave the field blank to keep it."
                } else {
                    "Required before the integration can be enabled."
                }),
        );
        let enabled = draft.enabled;
        let weak = cx.weak_entity();
        fields = fields.child(
            Checkbox::new("integration-enabled")
                .label("Enabled")
                .checked(enabled)
                .on_click(move |checked, _, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if let Some(draft) = view.draft.as_mut() {
                            draft.enabled = *checked;
                        }
                        cx.notify();
                    });
                }),
        );
        fields = fields.child(div().text_sm().text_color(secondary).child(
            "Ready to receive describes the saved configuration, not a verified Aircall \
             connection. Pausing affects new events only.",
        ));
        let can_save = !saving && draft.group.is_some() && (!sms || draft.message.is_some());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("integration-back")
                            .ghost()
                            .small()
                            .label("Back")
                            .disabled(saving)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.draft = None;
                                cx.notify();
                            })),
                    )
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(if sms {
                        "Aircall · Log an SMS"
                    } else {
                        "Aircall · Log a call"
                    })),
            )
            .child(fields)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("integration-discard")
                            .outline()
                            .small()
                            .label("Discard")
                            .disabled(saving)
                            .on_click(cx.listener(|view, _, _, cx| view.discard(cx))),
                    )
                    .child(
                        Button::new("integration-save")
                            .primary()
                            .small()
                            .label(if saving {
                                "Saving…"
                            } else {
                                "Save integration"
                            })
                            .disabled(!can_save)
                            .on_click(cx.listener(|view, _, w, cx| view.submit(w, cx))),
                    )
                    .border_t_1()
                    .border_color(border)
                    .pt_3(),
            )
    }

    fn render_manage(&self, query: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let secondary = theme.muted_foreground;
        let border = theme.border;
        let saving = self.saving;
        let manage_tab = |id: &'static str, label: &'static str, tab: ManageTab| {
            Button::new(id)
                .small()
                .label(label)
                .selected(self.manage_tab == tab)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.manage_tab = tab;
                    cx.notify();
                }))
        };
        let mut content = div().flex().flex_col().gap_2().child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Manage your board integrations"),
        );
        content = content.child(
            div()
                .flex()
                .gap_2()
                .child(manage_tab(
                    "integration-manage-tab-integrations",
                    "Integrations",
                    ManageTab::Integrations,
                ))
                .child(manage_tab(
                    "integration-manage-tab-history",
                    "Run history",
                    ManageTab::History,
                )),
        );
        if self.manage_tab == ManageTab::History {
            content = content.child(div().text_sm().text_color(secondary).child(
                "Run history needs the Aircall delivery service. This build saves the board \
                 setup only; no calls or messages have been received or logged.",
            ));
            return content;
        }
        let rows = self
            .integrations
            .as_ref()
            .map(|rows| {
                rows.iter()
                    .filter(|row| format!("aircall {}", row.name.to_lowercase()).contains(query))
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if self.integrations.is_none() && self.loading {
            content = content.child(
                div()
                    .text_sm()
                    .text_color(secondary)
                    .child("Loading integrations…"),
            );
        } else if let Some(all) = self.integrations.as_ref() {
            if all.is_empty() {
                content = content.child(
                    div()
                        .text_sm()
                        .text_color(secondary)
                        .child("No integrations yet. Choose a template in Create to get started."),
                );
            } else if rows.is_empty() {
                content = content.child(
                    div()
                        .text_sm()
                        .text_color(secondary)
                        .child("No matching integrations."),
                );
            }
        }
        for entry in rows {
            let state = if entry.enabled && entry.has_token {
                "Ready to receive"
            } else {
                "Paused"
            };
            let detail = if entry.is_sms() {
                format!("Log SMS in {}.", self.group_name(&entry.group_id))
            } else {
                format!(
                    "When a call ends, create an item in {}.",
                    self.group_name(&entry.group_id)
                )
            };
            let toggle_label = if entry.enabled { "Pause" } else { "Enable" };
            let toggle_entry = entry.clone();
            content = content.child(
                div()
                    .flex()
                    .justify_between()
                    .gap_3()
                    .p_3()
                    .border_1()
                    .border_color(border)
                    .rounded_md()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(entry.name.clone()),
                            )
                            .child(div().text_sm().child(detail))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .text_sm()
                                    .text_color(secondary)
                                    .child("Aircall")
                                    .child(format!("{state} · Revision {}", entry.revision)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .gap_2()
                            .child(
                                Button::new(SharedString::from(format!(
                                    "integration-edit-{}",
                                    entry.id
                                )))
                                .outline()
                                .small()
                                .label("Edit setup")
                                .disabled(saving)
                                .on_click(cx.listener({
                                    let entry = entry.clone();
                                    move |view, _, w, cx| {
                                        view.begin("call", Some(entry.clone()), w, cx)
                                    }
                                })),
                            )
                            .child(
                                Button::new(SharedString::from(format!(
                                    "integration-toggle-{}",
                                    entry.id
                                )))
                                .outline()
                                .small()
                                .label(toggle_label)
                                .accessibility_label(format!("{toggle_label} {}", entry.name))
                                .disabled(saving || (!entry.enabled && !entry.has_token))
                                .on_click(cx.listener(
                                    move |view, _, w, cx| view.toggle(toggle_entry.clone(), w, cx),
                                )),
                            ),
                    ),
            );
        }
        content.child(div().text_sm().text_color(secondary).child(
            "Ready to receive describes the saved configuration, not a verified Aircall \
             connection. Completed in Run history confirms an item was created.",
        ))
    }
}

fn integration_app(
    title: &'static str,
    detail: &'static str,
    mark: &'static str,
    border: gpui_kit::Hsla,
    secondary: gpui_kit::Hsla,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_3()
        .p_3()
        .border_1()
        .border_color(border)
        .rounded_md()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(34.))
                .h(px(34.))
                .rounded_md()
                .border_1()
                .border_color(border)
                .child(mark),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_sm().text_color(secondary).child(detail)),
        )
}
