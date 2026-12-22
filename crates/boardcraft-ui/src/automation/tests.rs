use super::*;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, Bounds, TestAppContext, WindowBounds, WindowOptions, size};
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Responses {
    resolutions: RefCell<Vec<ResolveAutomationRule>>,
    enabled: RefCell<Vec<bool>>,
    saves: RefCell<Vec<SaveAutomationRule>>,
}

fn rule() -> AutomationRule {
    serde_json::from_value(serde_json::json!({
        "id":"rule", "name":"Welcome", "trigger":"an item is created", "conditions":[],
        "actions":["notify item creator"], "enabled":true,"revision":1,"disposition":"ready",
        "dependency_issue":null,"product_column_id":null,"assignee_ids":[],"source_recipes":[],
        "evidence":[],"decision":"","canonical_rule_id":null,"position":0,"archived":false,
        "created_by":"owner","created_at":null,
        "definition":{"trigger":{"kind":"item_created"},"actions":[{"kind":"notify",
            "recipient":"creator","title":"Hello","message":"Welcome aboard"}]}
    }))
    .unwrap()
}

fn button_rule(id: &str, column: Uuid) -> AutomationRule {
    let mut rule = rule();
    rule.id = id.into();
    rule.definition.as_mut().unwrap().trigger = AutomationTrigger {
        kind: AutomationTriggerKind::ButtonClicked,
        column_id: Some(column.to_string()),
        value: None,
        previous_value: None,
    };
    rule
}

impl AutomationTransport for Responses {
    fn resolve(&self, _: Uuid, input: ResolveAutomationRule) -> AutomationFuture<AutomationRule> {
        self.resolutions.borrow_mut().push(input);
        Box::pin(async { Err(EditError::Conflict) })
    }
    fn catalog(&self, _: Uuid) -> AutomationFuture<AutomationCatalog> {
        Box::pin(async {
            Ok(AutomationCatalog {
                automations: vec![],
                board_name: "Review".into(),
                columns: vec![],
                triggers: vec![AutomationTriggerKind::ItemCreated],
                actions: vec![AutomationActionKind::Notify],
                maximum_conditions: 8,
                maximum_actions: 8,
                maximum_rules: 250,
                people: vec![],
                items: vec![],
            })
        })
    }
    fn rules(&self, _: Uuid, archived: bool, _: i64) -> AutomationFuture<Vec<AutomationRule>> {
        let mut saved = rule();
        if !self.saves.borrow().is_empty() {
            saved.revision = 2;
        }
        Box::pin(async move { Ok(if archived { vec![] } else { vec![saved] }) })
    }
    fn history(&self, _: Uuid, _: Option<String>, _: i64) -> AutomationFuture<AutomationHistory> {
        Box::pin(async {
            Ok(AutomationHistory {
                runs: vec![],
                has_more: false,
            })
        })
    }
    fn save(&self, _: Uuid, input: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
        self.saves.borrow_mut().push(input);
        Box::pin(async { Err(EditError::Conflict) })
    }
    fn set_enabled(
        &self,
        _: Uuid,
        _: String,
        _: i64,
        enabled: bool,
    ) -> AutomationFuture<AutomationRule> {
        self.enabled.borrow_mut().push(enabled);
        Box::pin(async move {
            let mut rule = rule();
            rule.enabled = enabled;
            rule.revision += 1;
            Ok(rule)
        })
    }
    fn set_archived(
        &self,
        _: Uuid,
        _: String,
        _: i64,
        _: bool,
    ) -> AutomationFuture<AutomationRule> {
        Box::pin(async { Ok(rule()) })
    }
}

fn visit(
    cx: &mut TestAppContext,
    layout: AutomationLayout,
) -> (AnyWindowHandle, Entity<AutomationPanel>, Rc<Responses>) {
    cx.update(gpui_kit::init);
    let transport = Rc::new(Responses::default());
    let adapter = transport.clone();
    let (window, panel) = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    if layout == AutomationLayout::Mobile {
                        size(px(390.), px(820.))
                    } else {
                        size(px(1000.), px(800.))
                    },
                ))),
                ..Default::default()
            },
            cx,
            |w, cx| {
                cx.new(|cx| {
                    AutomationPanel::new(
                        adapter,
                        Uuid::from_u128(1),
                        "Review".into(),
                        true,
                        layout,
                        w,
                        cx,
                    )
                })
            },
        )
        .unwrap()
    });
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        panel.update(cx, |p, cx| p.focus_first(w, cx));
        w.render_frame(cx);
    })
    .unwrap();
    (window, panel, transport)
}

struct PagedButtonResponses {
    pages: Vec<Vec<AutomationRule>>,
    fail_next: Cell<bool>,
    calls: RefCell<Vec<i64>>,
}

impl PagedButtonResponses {
    fn new(pages: Vec<Vec<AutomationRule>>) -> Self {
        Self {
            pages,
            fail_next: Cell::new(false),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn fail_next(&self) {
        self.fail_next.set(true);
    }
}

impl AutomationTransport for PagedButtonResponses {
    fn catalog(&self, _: Uuid) -> AutomationFuture<AutomationCatalog> {
        Box::pin(async {
            Ok(AutomationCatalog {
                automations: vec![],
                board_name: "Review".into(),
                columns: vec![],
                triggers: vec![AutomationTriggerKind::ButtonClicked],
                actions: vec![],
                maximum_conditions: 8,
                maximum_actions: 8,
                maximum_rules: 250,
                people: vec![],
                items: vec![],
            })
        })
    }

    fn rules(&self, _: Uuid, _: bool, offset: i64) -> AutomationFuture<Vec<AutomationRule>> {
        self.calls.borrow_mut().push(offset);
        if self.fail_next.replace(false) {
            return Box::pin(async { Err(EditError::Transport) });
        }
        let page = self
            .pages
            .get((offset / 250) as usize)
            .cloned()
            .unwrap_or_default();
        Box::pin(async move { Ok(page) })
    }

    fn history(&self, _: Uuid, _: Option<String>, _: i64) -> AutomationFuture<AutomationHistory> {
        Box::pin(async {
            Ok(AutomationHistory {
                runs: vec![],
                has_more: false,
            })
        })
    }

    fn save(&self, _: Uuid, _: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
        Box::pin(async { Err(EditError::Conflict) })
    }

    fn set_enabled(&self, _: Uuid, _: String, _: i64, _: bool) -> AutomationFuture<AutomationRule> {
        Box::pin(async { Err(EditError::Transport) })
    }

    fn set_archived(
        &self,
        _: Uuid,
        _: String,
        _: i64,
        _: bool,
    ) -> AutomationFuture<AutomationRule> {
        Box::pin(async { Err(EditError::Transport) })
    }
}

fn visit_with_button_transport(
    cx: &mut TestAppContext,
    transport: Rc<PagedButtonResponses>,
) -> (AnyWindowHandle, Entity<AutomationPanel>) {
    cx.update(gpui_kit::init);
    let adapter: Rc<dyn AutomationTransport> = transport;
    cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(1000.), px(800.)),
                ))),
                ..Default::default()
            },
            cx,
            |w, cx| {
                cx.new(|cx| {
                    AutomationPanel::new(
                        adapter,
                        Uuid::from_u128(1),
                        "Review".into(),
                        true,
                        AutomationLayout::Desktop,
                        w,
                        cx,
                    )
                })
            },
        )
        .unwrap()
    })
}

#[test]
fn history_reads_saved_rule_descriptions_and_legacy_snapshots() {
    assert_eq!(
        snapshot_text(
            r#"{"rule":{"trigger":"When created"},"trigger":{"kind":"item_created"}}"#,
            "Trigger",
            "fallback"
        ),
        ["When created"]
    );
    for snapshot in [
        r#"{"actions":["Notify","Assign"]}"#,
        r#"{"Actions":["Notify","Assign"]}"#,
    ] {
        assert_eq!(
            snapshot_text(snapshot, "Actions", "fallback"),
            ["Notify", "Assign"]
        );
    }
    assert_eq!(
        snapshot_text("invalid", "Trigger", "fallback"),
        ["fallback"]
    );
}

#[gpui_kit::test]
fn review_decision_retains_text_after_revision_conflict(cx: &mut TestAppContext) {
    let (window, panel, responses) = visit(cx, AutomationLayout::Desktop);
    cx.update_window(window, |_, w, cx| {
        panel.update(cx, |panel, cx| {
            let mut pending = rule();
            pending.disposition = RuleDisposition::ReviewRequired;
            pending.enabled = false;
            pending.product_column_id = Some("product".into());
            pending.assignee_ids = vec!["person".into()];
            let catalog = panel.catalog.as_mut().unwrap();
            catalog.columns.push(
                serde_json::from_value(serde_json::json!({
                    "kind":"status", "id":"product", "name":"Product",
                    "choices":[{"value":"required","name":"Required"}]
                }))
                .unwrap(),
            );
            catalog.people.push(
                serde_json::from_value(serde_json::json!({
                    "id":"person","name":"Pal","can_assign":true,"can_mention":true,"team":false
                }))
                .unwrap(),
            );
            panel.prepare_resolution(&pending, w, cx);
            panel.accept_rule(pending);
            panel.resolutions["rule"].decision.update(cx, |input, cx| {
                input.set_value("  Follow the product status  ", w, cx);
            });
            cx.notify();
        });
        w.render_frame(cx);
        w.click("resolution-save-rule", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let sent = responses.resolutions.borrow();
    assert_eq!(sent[0].decision, "Follow the product status");
    assert_eq!(sent[0].expected_revision, 1);
    cx.update(|cx| {
        let draft = &panel.read(cx).resolutions["rule"];
        assert!(draft.error.contains("retained"));
        assert_eq!(draft.decision.read(cx).value().trim(), sent[0].decision);
    });
}

#[gpui_kit::test]
fn filtered_empty_history_returns_to_all_rules(cx: &mut TestAppContext) {
    let (window, panel, _) = visit(cx, AutomationLayout::Desktop);
    cx.update_window(window, |_, w, cx| {
        w.click("automation-details-rule", cx);
        w.click("automation-evidence-rule", cx);
        w.render_frame(cx);
        assert_eq!(
            w.find("automation-evidence-rule").label(),
            Some("Hide evidence")
        );
        w.click("automation-history-rule", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("history-rule-filter").label(), Some("Welcome"));
        w.click("automation-show-all-rules", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| assert!(panel.read(cx).history_rule.is_none()));
}

#[gpui_kit::test]
fn shared_manage_search_toggle_and_history_use_the_screen(cx: &mut TestAppContext) {
    let (window, panel, responses) = visit(cx, AutomationLayout::Desktop);
    cx.update_window(window, |_, w, cx| {
        w.click("automation-search", cx);
        w.input("missing", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("automation-toggle-rule").is_none());
        w.click("clear-automation-search", cx);
        w.click("automation-toggle-rule", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("automation-enabled-only", cx);
        w.render_frame(cx);
        assert!(w.try_find("automation-toggle-rule").is_none());
        w.click("clear-automation-search", cx);
        w.click("automation-compact", cx);
        w.render_frame(cx);
        assert!(w.find("automation-toggle-rule").visible());
        w.click("automation-tab-history", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("history-rule-filter").visible());
    })
    .unwrap();
    assert_eq!(*responses.enabled.borrow(), vec![false]);
    cx.update(|cx| assert_eq!(panel.read(cx).tab, Tab::History));
}

#[gpui_kit::test]
fn searchable_trigger_picker_reopens_unfiltered_and_accepts_keyboard_choice(
    cx: &mut TestAppContext,
) {
    let (window, panel, _) = visit(cx, AutomationLayout::Desktop);
    cx.update_window(window, |_, w, cx| {
        panel.update(cx, |panel, cx| {
            panel.catalog.as_mut().unwrap().triggers.extend([
                AutomationTriggerKind::ReplyPosted,
                AutomationTriggerKind::UpdatePosted,
            ]);
            cx.notify();
        });
        w.click("automation-sentence-rule", cx);
        w.click("automation-trigger-kind", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.input("POSTED", cx);
        w.render_frame(cx);
        assert!(w.try_find("automation-option-item_created").is_none());
        assert!(w.find("automation-option-reply_posted").visible());
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("automation-picker-search").is_none());
        w.click("automation-trigger-kind", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("automation-option-item_created").visible());
        w.press("down", cx);
        w.press("enter", cx);
        w.render_frame(cx);
        assert_eq!(
            panel.read(cx).active_draft().unwrap().trigger.kind,
            AutomationTriggerKind::ReplyPosted
        );
        assert!(w.try_find("automation-picker-search").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn plugin_choices_expand_into_editable_native_blocks(cx: &mut TestAppContext) {
    for layout in [AutomationLayout::Desktop, AutomationLayout::Mobile] {
        let (window, panel, _) = visit(cx, layout);
        cx.update_window(window, |_, w, cx| {
            panel.update(cx, |panel, cx| {
                let catalog = panel.catalog.as_mut().unwrap();
                catalog.automations = serde_json::from_value(serde_json::json!([
                    {"name":"jobs · Submitted", "trigger":{"kind":"update_posted"}},
                    {"name":"jobs · Unassigned", "condition":{"column_id":"Assigned","operator":"is_empty"}},
                    {"name":"jobs · Alert", "action":{"kind":"notify","recipient":"creator","title":"Review","message":"New update"}}
                ])).unwrap();
                cx.notify();
            });
            w.click("automation-sentence-rule", cx);
            w.click("automation-trigger-kind", cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("automation-option-plugin-0", cx);
            panel.update(cx, |panel, cx| {
                panel.add_condition(None, w, cx);
                let slot = panel.active_draft().unwrap().conditions[0].slot;
                panel.pick(Pick::ConditionColumn(slot), "plugin-1", w, cx);
                panel.pick(Pick::ActionKind(1), "plugin-2", w, cx);
                panel.catalog.as_mut().unwrap().automations.clear();
                let draft = panel.active_draft().unwrap();
                assert_eq!(draft.trigger.kind, AutomationTriggerKind::UpdatePosted);
                assert_eq!(
                    draft.conditions[0].condition.operator,
                    AutomationConditionOperator::IsEmpty
                );
                assert_eq!(draft.actions[0].action.title.as_deref(), Some("Review"));
                panel.pick(Pick::ConditionOperator(slot), "is_not_empty", w, cx);
                assert_eq!(
                    panel.active_draft().unwrap().conditions[0]
                        .condition
                        .operator,
                    AutomationConditionOperator::IsNotEmpty
                );
            });
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn team_picker_searches_beyond_visible_people(cx: &mut TestAppContext) {
    let (window, panel, _) = visit(cx, AutomationLayout::Desktop);
    cx.update_window(window, |_, w, cx| {
        w.click("automation-sentence-rule", cx);
        panel.update(cx, |panel, cx| {
            let catalog = panel.catalog.as_mut().unwrap();
            catalog.people = (0..50)
                .map(|index| boardcraft_client::AutomationPerson {
                    id: index.to_string(),
                    name: format!("Member {index}"),
                    can_assign: true,
                    can_mention: true,
                    team: false,
                })
                .collect();
            catalog.people.push(boardcraft_client::AutomationPerson {
                id: "team:sales".into(),
                name: "Sales".into(),
                can_assign: true,
                can_mention: true,
                team: true,
            });
            panel.pick(Pick::ActionRecipient(1), "people", w, cx);
        });
        w.render_frame(cx);
        w.click("action-people-1", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("automation-person-search", cx);
        w.input("sales", cx);
        w.render_frame(cx);
        assert!(w.try_find("automation-person-0").is_none());
        w.click("automation-person-team:sales", cx);
        w.render_frame(cx);
        assert!(w.try_find("remove-person-1-team:sales").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn assigned_notification_saves_the_selected_people_column(cx: &mut TestAppContext) {
    for layout in [AutomationLayout::Desktop, AutomationLayout::Mobile] {
        let (window, panel, responses) = visit(cx, layout);
        let id = Uuid::from_u128(81).to_string();
        cx.update_window(window, |_, w, cx| {
            w.click("automation-sentence-rule", cx);
            panel.update(cx, |panel, cx| {
                panel
                    .catalog
                    .as_mut()
                    .unwrap()
                    .columns
                    .push(boardcraft_client::AutomationColumn {
                        id: id.clone(),
                        name: "Reviewers".into(),
                        kind: "people".into(),
                        choices: vec![],
                    });
                panel.pick(Pick::ActionRecipient(1), "assigned", w, cx);
            });
            w.render_frame(cx);
            assert!(w.try_find("action-column-1").is_some());
            panel.update(cx, |panel, cx| {
                panel.pick(Pick::ActionColumn(1), &id, w, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find("action-column-1").label(), Some("Reviewers"));
            w.click("save-automation", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let saves = responses.saves.borrow();
        let action = &saves[0].definition.actions[0];
        assert_eq!(action.recipient(), AutomationRecipient::Assigned);
        assert_eq!(action.column_id.as_deref(), Some(id.as_str()));
    }
}

#[gpui_kit::test]
fn mobile_shared_wizard_retains_composer_and_conflict_draft(cx: &mut TestAppContext) {
    let (window, panel, responses) = visit(cx, AutomationLayout::Mobile);
    cx.update_window(window, |_, w, cx| {
        assert_eq!(w.find("automation-panel").bounds().size.width, px(390.));
        w.click("automation-sentence-rule", cx);
        assert_eq!(w.find("automation-editor").bounds().size.width, px(390.));
        w.click("action-message-1", cx);
        assert!(w.find("automation-composer").bounds().size.width <= px(390.));
        w.click("notification-title", cx);
        w.press("ctrl-a", cx);
        w.input("Retained subject", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.press("escape", cx);
        assert!(w.try_find("automation-composer").is_none());
        assert!(w.try_find("automation-editor").is_some());
        w.press("escape", cx);
        assert!(w.try_find("automation-editor").is_none());
        w.click("automation-sentence-rule", cx);
        w.click("save-automation", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("automation-editor").is_some());
        assert!(panel.read(cx).wizard_error.contains("changed"));
        assert!(!panel.read(cx).wizard_saving);
        w.click("review-latest-automation", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(panel.read(cx).active_draft().unwrap().expected_revision, 1);
        w.click("keep-automation-draft", cx);
        assert!(panel.read(cx).wizard_error.is_empty());
        w.click("save-automation", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(responses.saves.borrow()[1].expected_revision, 2);
    assert_eq!(
        responses.saves.borrow()[1].definition,
        responses.saves.borrow()[0].definition
    );
    assert_eq!(
        responses.saves.borrow()[0].definition.actions[0]
            .title
            .as_deref(),
        Some("Retained subject")
    );
}

#[gpui_kit::test]
fn adding_to_an_existing_rule_keeps_distinct_controls_and_removes_only_the_new_action(
    cx: &mut TestAppContext,
) {
    let (window, panel, _) = visit(cx, AutomationLayout::Desktop);
    cx.update_window(window, |_, window, cx| {
        window.click("automation-sentence-rule", cx);
        window.click("add-automation-action", cx);
        window.render_frame(cx);
        window.click("automation-option-notify", cx);
        let draft = panel.read(cx).active_draft().unwrap();
        assert_eq!(draft.actions.len(), 2);
        assert_eq!(draft.actions[0].slot, 1);
        assert_ne!(draft.actions[0].slot, draft.actions[1].slot);
        let added = draft.actions[1].slot;
        assert!(window.try_find(format!("action-remove-{added}")).is_some());
        window.click(format!("action-remove-{added}"), cx);
        let draft = panel.read(cx).active_draft().unwrap();
        assert_eq!(draft.actions.len(), 1);
        assert_eq!(draft.actions[0].slot, 1);
        assert_eq!(draft.actions[0].action.title.as_deref(), Some("Hello"));
        assert_eq!(
            draft.actions[0].action.message.as_deref(),
            Some("Welcome aboard")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn button_lookup_pages_before_seeding_and_opens_existing_rule(cx: &mut TestAppContext) {
    let column = Uuid::from_u128(88);
    let first_page = (0..250)
        .map(|index| {
            let mut rule = rule();
            rule.id = format!("filler-{index}");
            rule
        })
        .collect();
    let transport = Rc::new(PagedButtonResponses::new(vec![
        first_page,
        vec![button_rule("button-rule", column)],
    ]));
    let (window, panel) = visit_with_button_transport(cx, transport.clone());
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        panel.update(cx, |panel, cx| panel.open_button_draft(column, w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let panel = panel.read(cx);
        assert_eq!(transport.calls.borrow().as_slice(), &[0, 250]);
        assert_eq!(panel.draft_key.as_deref(), Some("button-rule"));
        assert_eq!(panel.active_draft().unwrap().id, "button-rule");
        assert_eq!(
            panel.active_draft().unwrap().trigger.kind,
            AutomationTriggerKind::ButtonClicked
        );
    });
}

#[gpui_kit::test]
fn button_lookup_failure_keeps_pending_request_and_retry_seeds_draft(cx: &mut TestAppContext) {
    let column = Uuid::from_u128(89);
    let transport = Rc::new(PagedButtonResponses::new(vec![vec![]]));
    let (window, panel) = visit_with_button_transport(cx, transport.clone());
    cx.run_until_parked();
    let failed = Rc::new(Cell::new(false));
    let failed_event = failed.clone();
    let _subscription = cx.update(|cx| {
        cx.subscribe(&panel, move |_, _: &AutomationButtonLookupFailed, _| {
            failed_event.set(true);
        })
    });
    transport.fail_next();
    cx.update_window(window, |_, w, cx| {
        panel.update(cx, |panel, cx| {
            panel.rules = None;
            panel.open_button_draft(column, w, cx);
            panel.load_rules(false, w, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let panel = panel.read(cx);
        assert!(failed.get());
        assert!(panel.pending_button_column.is_some());
        assert!(panel.rules_error.contains("result is unconfirmed"));
    });
    cx.update_window(window, |_, w, cx| {
        panel.update(cx, |panel, cx| panel.load_rules(false, w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let panel = panel.read(cx);
        let column_id = column.to_string();
        assert!(panel.pending_button_column.is_none());
        assert_eq!(
            panel.active_draft().unwrap().trigger.kind,
            AutomationTriggerKind::ButtonClicked
        );
        assert_eq!(
            panel.active_draft().unwrap().trigger.column_id.as_deref(),
            Some(column_id.as_str())
        );
    });
}

#[gpui_kit::test]
fn button_lookup_keeps_unrelated_new_draft(cx: &mut TestAppContext) {
    let column = Uuid::from_u128(90);
    let transport = Rc::new(PagedButtonResponses::new(vec![vec![]]));
    let (window, panel) = visit_with_button_transport(cx, transport);
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        panel.update(cx, |panel, cx| {
            panel.open_new_draft(w, cx);
            panel.open_button_draft(column, w, cx);
        });
    })
    .unwrap();
    cx.update(|cx| {
        let panel = panel.read(cx);
        assert!(panel.drafts.contains_key("new"));
        assert_eq!(
            panel.drafts["new"].trigger.kind,
            AutomationTriggerKind::ItemCreated
        );
        assert_eq!(
            panel.draft_key.as_deref(),
            Some("button-00000000-0000-0000-0000-00000000005a")
        );
        assert_eq!(
            panel.active_draft().unwrap().trigger.kind,
            AutomationTriggerKind::ButtonClicked
        );
    });
}

#[test]
fn clearing_status_is_distinct_from_any_transition() {
    assert_eq!(trigger_choice(ANY_TRIGGER_VALUE), None);
    assert_eq!(trigger_choice(""), Some(String::new()));
    let choices = vec![
        (ANY_TRIGGER_VALUE.into(), "Anything".into()),
        (String::new(), "Empty".into()),
    ];
    assert_eq!(choice_name(&choices, Some("")), "Empty");
    assert_eq!(choice_name(&choices, None), "Anything");
}

#[gpui_kit::test]
fn mobile_date_offset_is_readable_in_a_wrapped_sentence(cx: &mut TestAppContext) {
    let (window, panel, _) = visit(cx, AutomationLayout::Mobile);
    cx.simulate_window_resize(window, gpui_kit::size(px(390.), px(844.)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("automation-sentence-rule", cx);
        panel.update(cx, |panel, cx| {
            panel.pick(Pick::ActionKind(1), "set_date", w, cx);
        });
        w.render_frame(cx);
        let offset = w.find("action-days-1");
        assert_eq!(offset.value(), Some("0"));
        assert!(offset.bounds().size.width >= px(80.));
    })
    .unwrap();
}
