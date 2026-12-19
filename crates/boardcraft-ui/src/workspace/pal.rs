//! Shared My Pal settings. Provider secrets never enter the retained personal draft.
use super::*;
use boardcraft_client::{PalEdit, PalModel, PalPersonal, PalProvider, PalSettings};
use gpui_kit::{
    WeakEntity,
    component::{
        checkbox::Checkbox,
        input::{Textarea, TextareaState},
    },
};
use std::collections::BTreeMap;

pub(crate) struct Pal {
    owner: WeakEntity<Workspace>,
    session: Session,
    service: Rc<dyn WorkspaceTransport>,
    settings: Option<PalSettings>,
    draft: PalPersonal,
    storage: Option<ProfileTitleStorage>,
    storage_error: bool,
    name: Entity<InputState>,
    personality: Entity<TextareaState>,
    keys: BTreeMap<String, Entity<InputState>>,
    busy: bool,
    key_pending: bool,
    reload: bool,
    error: String,
    generation: u64,
}

impl Workspace {
    pub(super) fn sync_pal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.settings.section != SettingsSection::Pal {
            self.settings.pal = None;
            return;
        }
        if self.settings.pal.is_some() {
            return;
        }
        let owner = cx.weak_entity();
        let session = self.session.clone();
        let service = self.services.clone();
        self.settings.pal = Some(cx.new(|cx: &mut Context<Pal>| {
            let name = cx
                .new(|cx| InputState::new(w, cx).validate(|s, _| s.encode_utf16().count() <= 100));
            let personality = cx.new(|cx| TextareaState::new(w, cx).rows(5));
            cx.subscribe_in(&name, w, |s, i, e, _, cx| {
                if matches!(e, InputEvent::Change) {
                    s.draft.name = i.read(cx).value().to_string();
                    s.persist(cx);
                }
            })
            .detach();
            cx.subscribe_in(&personality, w, |s, i, e, w, cx| {
                if matches!(e, InputEvent::Change) {
                    let text = i.read(cx).value().to_string();
                    if text.encode_utf16().count() > 8000 {
                        i.update(cx, |i, cx| i.set_value(s.draft.personality.clone(), w, cx));
                        return;
                    }
                    s.draft.personality = text;
                    s.persist(cx);
                }
            })
            .detach();
            cx.observe_window_activation(w, |s, w, cx| {
                if !w.is_window_active() {
                    s.conceal(w, cx);
                }
            })
            .detach();
            let mut pal = Pal {
                owner,
                session,
                service,
                settings: None,
                draft: Default::default(),
                storage: None,
                storage_error: false,
                name,
                personality,
                keys: BTreeMap::new(),
                busy: false,
                key_pending: false,
                reload: false,
                error: String::new(),
                generation: 0,
            };
            pal.load(false, cx);
            pal
        }));
    }
}

fn provider(id: &str) -> &str {
    match id {
        "OPEN_AI" => "OpenAI",
        "DEEP_SEEK" => "DeepSeek",
        "ANTHROPIC" => "Anthropic",
        _ => id,
    }
}
fn level(value: Option<&str>) -> String {
    match value {
        None => "Default".into(),
        Some("xhigh") => "Extra high".into(),
        Some(v) => {
            let mut chars = v.chars();
            chars
                .next()
                .map(|c| format!("{}{}", c.to_uppercase(), chars.as_str()))
                .unwrap_or_default()
        }
    }
}
fn reasoning(model: &PalModel, current: Option<&String>) -> Option<String> {
    current
        .filter(|v| model.reasoning_levels.contains(v))
        .or_else(|| {
            model
                .default_reasoning
                .as_ref()
                .filter(|v| model.reasoning_levels.contains(v))
        })
        .cloned()
}
impl Pal {
    #[cfg(all(test, not(target_family = "wasm")))]
    pub(super) fn check_saved_and_concealed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        assert_eq!(self.draft.personality, "Explain your reasoning");
        assert_eq!(self.settings.as_ref().unwrap().personal, self.draft);
        assert_eq!(self.draft.revision, 1);
        self.keys["OPEN_AI"].update(cx, |i, cx| i.set_value("unsaved", w, cx));
        self.conceal(w, cx);
        assert!(self.keys["OPEN_AI"].read(cx).value().is_empty());
        assert_eq!(self.draft.personality, "Explain your reasoning");
    }

    fn conceal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.keys.clear();
        if self.key_pending {
            self.generation += 1;
            self.key_pending = false;
            self.busy = false;
            self.reload = true;
            self.error = concat!(
                "The request was interrupted. Reload provider settings before saving again. ",
                "Re-enter a key only if it is still needed."
            )
            .into();
        }
        self.key_fields(w, cx);
        cx.notify();
    }
    fn key_fields(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &self.settings else {
            return;
        };
        for row in settings.providers.iter().filter(|p| !p.uses_oauth) {
            if self.keys.contains_key(&row.provider) {
                continue;
            }
            let placeholder = if row.has_key {
                "Leave blank to keep the configured key"
            } else {
                "Enter your provider API key"
            };
            let input = cx.new(|cx| InputState::new(w, cx).masked(true).placeholder(placeholder));
            let id = row.provider.clone();
            cx.subscribe_in(&input, w, move |s, i, e, _, cx| {
                if s.keys.get(&id) != Some(&i) {
                    return;
                }
                if matches!(e, InputEvent::PressEnter { .. }) {
                    s.key_edit(&id, false, cx);
                }
                cx.notify();
            })
            .detach();
            self.keys.insert(row.provider.clone(), input);
        }
    }
    fn persist(&mut self, cx: &mut Context<Self>) {
        let Some(storage) = &mut self.storage else {
            return;
        };
        if storage.writing {
            return;
        }
        let wanted = if self
            .settings
            .as_ref()
            .is_some_and(|v| v.personal == self.draft)
        {
            None
        } else {
            serde_json::to_string(&self.draft).ok()
        };
        if wanted == storage.saved {
            return;
        }
        storage.writing = true;
        let key = storage.key.clone();
        let saved = storage.saved.clone();
        let session = self.session.clone();
        cx.spawn(async move |view, cx| {
            let ok = session.update_label_draft(key, saved, wanted.clone()).await == Ok(true);
            _ = view.update(cx, |s, cx| {
                let Some(storage) = &mut s.storage else {
                    return;
                };
                storage.writing = false;
                s.storage_error = !ok;
                if ok {
                    storage.saved = wanted;
                    s.persist(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn use_draft(&mut self, draft: PalPersonal, w: &mut Window, cx: &mut Context<Self>) {
        self.name
            .update(cx, |i, cx| i.set_value(draft.name.clone(), w, cx));
        self.personality
            .update(cx, |i, cx| i.set_value(draft.personality.clone(), w, cx));
        self.draft = draft;
        self.persist(cx);
        cx.notify();
    }
    fn load(&mut self, refresh_models: bool, cx: &mut Context<Self>) {
        self.request(PalEdit::Read { refresh_models }, cx)
    }
    fn request(&mut self, edit: PalEdit, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error.clear();
        self.generation += 1;
        let generation = self.generation;
        let personal = matches!(edit, PalEdit::Personal(_));
        self.key_pending = matches!(edit, PalEdit::Provider { .. } | PalEdit::Remove { .. });
        let initial = self.settings.is_none();
        let session = self.session.clone();
        let service = self.service.clone();
        cx.spawn(async move |view, cx| {
            let result = service.pal_settings(edit).await;
            let stored = if initial && let Ok(settings) = &result {
                let key = format!("sidekick-personal:{}", settings.personal.owner_id);
                let raw = session.read_label_draft(key.clone()).await;
                Some((key, raw))
            } else {
                None
            };
            _ = view.update_in(cx, |s, w, cx| {
                if s.generation != generation {
                    return;
                }
                s.busy = false;
                let key_change = std::mem::take(&mut s.key_pending);
                match result {
                    Ok(value) => {
                        if s.settings
                            .as_ref()
                            .is_some_and(|old| old.personal.owner_id != value.personal.owner_id)
                        {
                            s.error = "The active identity changed. Reopen your settings.".into();
                            s.conceal(w, cx);
                            return;
                        }
                        s.reload = false;
                        let clean = s
                            .settings
                            .as_ref()
                            .is_some_and(|old| old.personal == s.draft);
                        let mut draft = if initial || personal || clean {
                            value.personal.clone()
                        } else {
                            s.draft.clone()
                        };
                        if let Some((key, raw)) = stored {
                            s.storage_error = raw.is_err();
                            let saved = raw.ok().flatten();
                            if let Some(text) = &saved
                                && let Ok(d) = serde_json::from_str::<PalPersonal>(text)
                                && d.owner_id == value.personal.owner_id
                                && d.id == value.personal.id
                            {
                                draft = d;
                            }
                            s.storage = Some(ProfileTitleStorage {
                                key,
                                saved,
                                loading: false,
                                writing: false,
                            });
                        }
                        if let Some(m) = value
                            .models
                            .iter()
                            .find(|m| m.provider == draft.provider && m.id == draft.model)
                        {
                            draft.reasoning = reasoning(m, draft.reasoning.as_ref());
                        }
                        s.settings = Some(value);
                        s.key_fields(w, cx);
                        if initial || personal || clean {
                            s.use_draft(draft, w, cx);
                        } else {
                            s.draft = draft;
                            s.persist(cx);
                        }
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            _ = s
                                .owner
                                .update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                        }
                        s.error = settings_reason(&error).into();
                        if key_change {
                            s.reload = true;
                            s.keys.clear();
                            s.error.push_str(
                                " Reload settings before retrying. Key inputs have been cleared.",
                            );
                        }
                        s.key_fields(w, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn key_edit(&mut self, id: &str, remove: bool, cx: &mut Context<Self>) {
        if self.busy || self.reload {
            return;
        }
        let Some(row) = self.settings.as_ref().and_then(|s| {
            s.providers
                .iter()
                .find(|p| p.provider == id && !p.uses_oauth)
        }) else {
            return;
        };
        let provider = id.to_owned();
        let expected_revision = row.revision;
        let edit = if remove {
            PalEdit::Remove {
                provider,
                expected_revision,
            }
        } else {
            let Some(input) = self.keys.get(id) else {
                return;
            };
            let key = input.read(cx).value().to_string();
            if key.trim().is_empty() {
                return;
            }
            PalEdit::Provider {
                provider,
                expected_revision,
                model: row.model.clone(),
                api_key: Some(key),
            }
        };
        self.keys.remove(id);
        self.request(edit, cx);
    }
    fn confirm(&self, row: &PalProvider, w: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.weak_entity();
        let id = row.provider.clone();
        let revision = row.revision;
        w.open_dialog(cx, move |d, _, _| {
            let owner = owner.clone();
            let code = id.clone();
            d.title(format!("Remove the saved {} API key?", provider(&id)))
                .child("Model changes do not require removing it.")
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("pal-cancel")
                                .label("Cancel")
                                .on_click(|_, w, cx| w.close_dialog(cx)),
                        )
                        .child(
                            Button::new("pal-remove-confirm")
                                .label("Remove key")
                                .on_click(move |_, w, cx| {
                                    w.close_dialog(cx);
                                    _ = owner.update(cx, |s, cx| {
                                        if s.settings.as_ref().is_some_and(|v| {
                                            v.providers.iter().any(|p| {
                                                p.provider == code && p.revision == revision
                                            })
                                        }) {
                                            s.key_edit(&code, true, cx);
                                        }
                                    });
                                }),
                        ),
                )
        });
    }
}

fn stack() -> gpui_kit::Div {
    div().flex().flex_col().min_w_0().gap_2().w_full()
}
fn hint(text: impl Into<SharedString>, cx: &App) -> gpui_kit::Div {
    stack()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
fn card(cx: &App) -> gpui_kit::Div {
    stack()
        .p_4()
        .gap_3()
        .border_1()
        .border_color(cx.theme().border)
        .rounded_lg()
}
impl Render for Pal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mobile = self
            .owner
            .upgrade()
            .is_some_and(|v| v.read(cx).presentation.is_touch());
        let mut body = stack()
            .max_w(px(720.))
            .gap_4()
            .text_sm()
            .when(!mobile, |body| {
                body.child(
                    div()
                        .text_size(px(32.))
                        .line_height(px(40.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("My Pal"),
                )
            });
        let busy = self.busy;
        if let Some(v) = &self.settings {
            let draft = &self.draft;
            let conflict = v.personal.revision != draft.revision;
            let model = v
                .models
                .iter()
                .find(|m| m.id == draft.model && m.provider == draft.provider)
                .map(|m| m.name.as_str())
                .unwrap_or(if draft.model.is_empty() {
                    "Choose model"
                } else {
                    &draft.model
                });
            let mut form = card(cx)
                .child("Name")
                .child(
                    Input::new(&self.name)
                        .id("pal-name")
                        .accessibility_id("pal-name")
                        .w_full()
                        .aria_label("Name")
                        .disabled(busy),
                )
                .child("Personality / identity")
                .child(
                    Textarea::new(&self.personality)
                        .w_full()
                        .aria_label("Personality / identity")
                        .disabled(busy),
                )
                .child(
                    Button::new("pal-reset")
                        .accessibility_id("pal-reset")
                        .label("Reset to default")
                        .disabled(busy)
                        .on_click(cx.listener(|s, _, w, cx| {
                            if let Some(v) = &s.settings {
                                s.draft.personality = v.personal.default_personality.clone();
                                s.personality.update(cx, |i, cx| {
                                    i.set_value(s.draft.personality.clone(), w, cx)
                                });
                                s.persist(cx);
                            }
                        })),
                )
                .child(hint(
                    concat!(
                        "Used in private chat and Update replies. ",
                        "Boardcraft retains its shared base instructions."
                    ),
                    cx,
                ));
            form = form
                .child("Default provider, model and reasoning")
                .child(
                    Button::new("pal-model")
                        .accessibility_id("pal-model")
                        .accessibility_label("Choose model and reasoning")
                        .icon(gpui_kit::assets::IconName::ChevronDown)
                        .label(format!("{model}    {}", level(draft.reasoning.as_deref())))
                        .disabled(busy)
                        .on_click(cx.listener(|s, _, w, cx| s.picker(w, cx))),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Available tools"),
                );
            for tool in &v.available_tools {
                let id = tool.id.clone();
                form = form.child(
                    stack()
                        .gap_1()
                        .child(
                            Checkbox::new(SharedString::from(format!("pal-tool-{id}")))
                                .disabled(busy)
                                .checked(draft.tools.contains(&id))
                                .label(tool.name.clone())
                                .on_click(cx.listener(move |s, checked: &bool, _, cx| {
                                    s.draft.tools.retain(|key| key != &id);
                                    if *checked {
                                        s.draft.tools.push(id.clone())
                                    }
                                    s.persist(cx);
                                    cx.notify();
                                })),
                        )
                        .child(hint(tool.description.clone(), cx).pl_6()),
                );
            }
            let enabled = |value| if value { "enabled" } else { "disabled" };
            let mentions = format!(
                "Pal mentions: {}. Users mentioning other Pals: {}. Your own Pal remains available.",
                enabled(v.allow_sidekick_to_sidekick_mentions),
                enabled(v.allow_users_to_mention_other_sidekicks)
            );
            form = form.child(hint(mentions, cx));
            if self.storage_error {
                form =
                    form.child("This draft could not be retained. Keep settings open until saved.");
            }
            if conflict {
                form = form
                    .child("Settings changed elsewhere. Your draft is retained.")
                    .child(
                        Button::new("pal-current")
                            .label("Use current settings")
                            .disabled(busy)
                            .on_click(cx.listener(|s, _, w, cx| {
                                if let Some(v) = &s.settings {
                                    s.use_draft(v.personal.clone(), w, cx);
                                }
                            })),
                    );
            }
            body = body.child(
                form.child(
                    Button::new("pal-save")
                        .accessibility_id("pal-save")
                        .primary()
                        .disabled(busy || conflict)
                        .label(if busy && !self.key_pending {
                            "Saving…"
                        } else {
                            "Save My Pal"
                        })
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.draft.name = s.name.read(cx).value().to_string();
                            s.draft.personality = s.personality.read(cx).value().to_string();
                            s.request(PalEdit::Personal(s.draft.clone()), cx);
                        })),
                ),
            );
        }
        body = body.child(
            Button::new("pal-refresh")
                .accessibility_id("pal-refresh")
                .label("Refresh models")
                .disabled(busy)
                .on_click(cx.listener(|s, _, _, cx| s.load(true, cx))),
        );
        if !self.error.is_empty() {
            body = body
                .child(
                    div()
                        .text_color(cx.theme().danger)
                        .child(self.error.clone()),
                )
                .child(
                    Button::new("pal-reload")
                        .label("Reload provider settings")
                        .disabled(busy)
                        .on_click(cx.listener(|s, _, _, cx| s.load(false, cx))),
                );
        }
        let Some(v) = &self.settings else {
            return body.when(busy, |d| d.child("Loading provider settings…"));
        };
        for row in &v.providers {
            if let Some(error) = &row.models_error {
                body = body.child(
                    div()
                        .text_color(cx.theme().danger)
                        .child(format!("{}: {error}", provider(&row.provider))),
                );
            }
        }
        if let Some(notice) = &v.connection_notice {
            body = body.child(notice.clone())
        }
        for row in v.providers.iter().filter(|p| !p.uses_oauth) {
            let code = row.provider.clone();
            let label = provider(&code);
            let mut panel = card(cx)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(label.to_owned()),
                        )
                        .child(if row.has_key {
                            "Key configured"
                        } else {
                            "No key configured"
                        }),
                )
                .child(if row.has_key {
                    "Replace API key (optional)"
                } else {
                    "API key"
                });
            let input = self.keys.get(&code);
            if let Some(i) = input {
                panel = panel.child(
                    Input::new(i)
                        .id(SharedString::from(format!("pal-secret-{code}")))
                        .aria_label(format!("{label} API key"))
                        .w_full()
                        .disabled(busy),
                );
            }
            let save = code.clone();
            let mut actions = div().flex().flex_wrap().gap_2().child(
                Button::new(SharedString::from(format!("pal-key-{code}")))
                    .primary()
                    .label(if input.is_none() && busy {
                        "Saving…"
                    } else {
                        "Save API key"
                    })
                    .disabled(
                        busy || self.reload
                            || input.is_none_or(|i| i.read(cx).value().trim().is_empty()),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| s.key_edit(&save, false, cx))),
            );
            if row.has_key {
                let current = row.clone();
                actions = actions.child(
                    Button::new(SharedString::from(format!("pal-remove-{code}")))
                        .disabled(busy || self.reload)
                        .label("Remove key")
                        .on_click(cx.listener(move |s, _, w, cx| s.confirm(&current, w, cx))),
                );
            }
            let notice = concat!(
                "Only unsaved key input clears when you leave or background this screen. ",
                "The saved key stays configured."
            );
            body = body.child(panel.child(hint(notice, cx)).child(actions));
        }
        body
    }
}

struct ModelPicker {
    owner: WeakEntity<Pal>,
    search: Entity<InputState>,
}
impl Pal {
    fn picker(&self, w: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.weak_entity();
        let picker = cx.new(|cx: &mut Context<ModelPicker>| {
            let search =
                cx.new(|cx| InputState::new(w, cx).placeholder("Search models or providers"));
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
            ModelPicker { owner, search }
        });
        w.open_dialog(cx, move |d, _, _| {
            d.title("Choose model").child(picker.clone())
        });
    }
}
impl Render for ModelPicker {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return stack();
        };
        let Some(settings) = &owner.read(cx).settings else {
            return stack();
        };
        let draft = &owner.read(cx).draft;
        let term = self.search.read(cx).value().trim().to_lowercase();
        let mut body = stack().child(
            Input::new(&self.search)
                .aria_label("Search models or providers")
                .w_full(),
        );
        let selected = settings
            .models
            .iter()
            .find(|m| m.id == draft.model && m.provider == draft.provider);
        if let Some(m) = selected
            && !m.reasoning_levels.is_empty()
        {
            let levels = m.reasoning_levels.clone();
            let owner = self.owner.clone();
            let view = cx.weak_entity();
            body = body.child("Reasoning").child(
                Button::new("pal-reasoning")
                    .accessibility_label("Reasoning level")
                    .label(level(draft.reasoning.as_deref()))
                    .dropdown_menu(move |mut menu, _, _| {
                        for value in &levels {
                            let owner = owner.clone();
                            let view = view.clone();
                            let v = value.clone();
                            menu = menu.item(PopupMenuItem::new(level(Some(value))).on_click(
                                move |_, _, cx| {
                                    _ = owner.update(cx, |s, cx| {
                                        s.draft.reasoning = Some(v.clone());
                                        s.persist(cx);
                                        cx.notify();
                                    });
                                    _ = view.update(cx, |_, cx| cx.notify());
                                },
                            ));
                        }
                        menu
                    }),
            );
        }
        let fallback = PalModel {
            id: draft.model.clone(),
            name: draft.model.clone(),
            provider: draft.provider.clone(),
            capabilities: "Saved model · provider defaults".into(),
            ..Default::default()
        };
        let mut groups = vec![
            (
                "Selected",
                selected
                    .or_else(|| (!draft.model.is_empty()).then_some(&fallback))
                    .into_iter()
                    .collect::<Vec<_>>(),
            ),
            (
                "Recent",
                settings
                    .recent_models
                    .iter()
                    .filter_map(|r| {
                        settings.models.iter().find(|m| {
                            m.id == r.model && m.provider == r.provider && Some(*m) != selected
                        })
                    })
                    .collect(),
            ),
        ];
        for p in &settings.providers {
            groups.push((
                provider(&p.provider),
                settings
                    .models
                    .iter()
                    .filter(|m| m.provider == p.provider)
                    .collect(),
            ));
        }
        let mut list = stack()
            .id("pal-model-results")
            .max_h((w.viewport_size().height * 0.43).min(px(420.)))
            .overflow_y_scroll();
        let mut count = 0;
        for (title, models) in groups {
            let mut first = true;
            for model in models {
                let label = provider(&model.provider);
                if !format!("{} {} {label}", model.name, model.id)
                    .to_lowercase()
                    .contains(&term)
                {
                    continue;
                }
                if first {
                    list = list.child(
                        div()
                            .mt_2()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.to_owned()),
                    );
                    first = false;
                }
                count += 1;
                let has_key = settings
                    .providers
                    .iter()
                    .any(|p| p.provider == model.provider && p.has_key);
                let picked = model.provider == draft.provider && model.id == draft.model;
                let entry = model.clone();
                list = list.child(
                    stack()
                        .gap_1()
                        .flex_shrink_0()
                        .child(
                            Button::new(SharedString::from(format!("pal-choice-{count}")))
                                .label(format!("{}{}", model.name, if picked { "  ✓" } else { "" }))
                                .justify_start()
                                .disabled(!has_key || std::ptr::eq(model, &fallback))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    _ = view.owner.update(cx, |s, cx| {
                                        s.draft.provider = entry.provider.clone();
                                        s.draft.model = entry.id.clone();
                                        s.draft.reasoning = reasoning(
                                            &entry,
                                            if picked {
                                                s.draft.reasoning.as_ref()
                                            } else {
                                                None
                                            },
                                        );
                                        s.persist(cx);
                                        cx.notify();
                                    });
                                    cx.notify();
                                })),
                        )
                        .child(hint(format!("{label} · {}", model.id), cx))
                        .child(hint(
                            format!(
                                "{}{}",
                                model.capabilities,
                                if has_key { "" } else { " · API key needed" }
                            ),
                            cx,
                        )),
                );
            }
        }
        body.child(list.when(count == 0, |d| d.child("No models found.")))
            .child(
                Button::new("pal-done")
                    .label("Done")
                    .on_click(|_, w, cx| w.close_dialog(cx)),
            )
    }
}
