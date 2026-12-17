use super::*;
use crate::session::Session;
use std::collections::BTreeMap;

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    recipes: BTreeMap<String, Draft>,
    decisions: BTreeMap<String, (String, String, String)>,
}

impl Saved {
    fn decode(raw: Option<&str>) -> Option<Self> {
        let Some(raw) = raw else {
            return Some(Self::default());
        };
        let saved: Self = serde_json::from_str(raw).ok()?;
        for (key, draft) in &saved.recipes {
            let valid_id = draft
                .id
                .strip_prefix("custom-")
                .and_then(|id| Uuid::parse_str(id).ok())
                .is_some_and(|id| !id.is_nil());
            let valid_key = if draft.expected_revision > 0 {
                key == &draft.id
            } else {
                draft.expected_revision == 0
                    && (key == "new"
                        || key
                            .strip_prefix("duplicate-custom-")
                            .is_some_and(|id| Uuid::parse_str(id).is_ok())
                        || key
                            .strip_prefix("button-")
                            .is_some_and(|id| Uuid::parse_str(id).is_ok()))
            };
            if !valid_id || !valid_key || draft.maximum_slot() == u64::MAX {
                return None;
            }
        }
        Some(saved)
    }
}

pub(super) struct Storage {
    binding: Session,
    key: String,
    raw: Option<String>,
    pub(super) loading: bool,
    writing: bool,
    pub(super) problem: &'static str,
    corrupt: bool,
    pub(super) decisions: BTreeMap<String, (String, String, String)>,
}

impl AutomationPanel {
    pub(crate) fn recover_drafts(
        &mut self,
        binding: Session,
        actor: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.owner || actor.is_nil() {
            return;
        }
        let key = format!("automation:{actor}:{}", self.board);
        self.storage = Some(Storage {
            binding: binding.clone(),
            key: key.clone(),
            raw: None,
            loading: true,
            writing: false,
            problem: "",
            corrupt: false,
            decisions: BTreeMap::new(),
        });
        self.requests.push(cx.spawn_in(w, async move |panel, cx| {
            let loaded = binding.read_cell_draft(key).await;
            let _ = panel.update_in(cx, |panel, w, cx| {
                let Some(storage) = panel.storage.as_mut() else {
                    return;
                };
                storage.loading = false;
                match loaded {
                    Ok(raw) => {
                        storage.raw = raw;
                        if let Some(saved) = Saved::decode(storage.raw.as_deref()) {
                            panel.drafts = saved.recipes.into_iter().collect();
                            storage.decisions = saved.decisions;
                            for (id, (column, person, text)) in &storage.decisions {
                                if let Some(draft) = panel.resolutions.get_mut(id) {
                                    draft.column = column.clone();
                                    draft.assignee = person.clone();
                                    draft.decision.update(cx, |input, cx| {
                                        input.set_value(text.clone(), w, cx)
                                    });
                                }
                            }
                        } else {
                            storage.corrupt = true;
                            storage.problem =
                                "Saved automation drafts could not be read. They have been kept.";
                        }
                    }
                    Err(()) => {
                        storage.problem =
                            "Saved drafts could not be loaded. Reopen Automations to retry."
                    }
                }
                panel.try_open_button_draft(w, cx);
                cx.notify();
            });
        }));
    }

    pub(super) fn persist_drafts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(storage) = self.storage.as_mut() else {
            return;
        };
        if storage.loading || storage.writing || !storage.problem.is_empty() {
            return;
        }
        for (id, draft) in &self.resolutions {
            let value = (
                draft.column.clone(),
                draft.assignee.clone(),
                draft.decision.read(cx).value().to_string(),
            );
            if value.0.is_empty() && value.1.is_empty() && value.2.is_empty() {
                storage.decisions.remove(id);
            } else {
                storage.decisions.insert(id.clone(), value);
            }
        }
        let saved = Saved {
            recipes: self
                .drafts
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            decisions: storage.decisions.clone(),
        };
        let wanted = if saved.recipes.is_empty() && saved.decisions.is_empty() {
            None
        } else {
            let Ok(text) = serde_json::to_string(&saved) else {
                return;
            };
            Some(text)
        };
        if wanted == storage.raw {
            return;
        }
        self.write_drafts(wanted, w, cx);
    }

    fn write_drafts(&mut self, wanted: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(storage) = self.storage.as_mut() else {
            return;
        };
        if storage.writing {
            return;
        }
        storage.writing = true;
        let binding = storage.binding.clone();
        let key = storage.key.clone();
        let before = storage.raw.clone();
        cx.spawn_in(w, async move |panel, cx| {
            let result = binding.update_cell_draft(key, before, wanted.clone()).await;
            let _ = panel.update(cx, |panel, cx| {
                let Some(storage) = panel.storage.as_mut() else { return };
                storage.writing = false;
                match result {
                    Ok(true) => {
                        storage.raw = wanted;
                        storage.problem = "";
                        storage.corrupt = false;
                    }
                    Ok(false) => {
                        storage.problem = "Saved drafts changed in another window. Reopen Automations before retrying.";
                        storage.corrupt = false;
                    }
                    Err(()) => {
                        storage.problem = "Your draft could not be stored. Keep this editor open until you save.";
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn draft_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let storage = self.storage.as_ref()?;
        if storage.problem.is_empty() {
            return None;
        }
        Some(
            div()
                .p_2()
                .text_color(cx.theme().danger)
                .child(storage.problem)
                .when(storage.corrupt, |row| {
                    row.child(
                        Button::new("discard-broken-automation-drafts")
                            .label("Discard unreadable drafts")
                            .disabled(storage.writing)
                            .on_click(
                                cx.listener(|panel, _, w, cx| panel.write_drafts(None, w, cx)),
                            ),
                    )
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_recipe_round_trip_preserves_identity_and_rejects_damaged_data() {
        let mut saved = Saved::default();
        let draft = Draft::blank(&mut 0);
        let id = draft.id.clone();
        saved.recipes.insert("new".into(), draft);
        saved.decisions.insert(
            "pending".into(),
            ("product".into(), "person".into(), "My decision".into()),
        );
        let text = serde_json::to_string(&saved).unwrap();
        let recovered = Saved::decode(Some(&text)).unwrap();
        assert_eq!(recovered.recipes["new"].id, id);
        assert_eq!(recovered.decisions["pending"].2, "My decision");
        assert!(Saved::decode(Some("not JSON")).is_none());
        assert!(Saved::decode(Some(&text.replace(&id, "wrong id"))).is_none());
    }
}
