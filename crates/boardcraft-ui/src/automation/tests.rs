use super::*;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, Bounds, TestAppContext, WindowBounds, WindowOptions, size};
use std::cell::RefCell;

#[derive(Default)]
struct Responses {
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

impl AutomationTransport for Responses {
    fn catalog(&self, _: Uuid) -> AutomationFuture<AutomationCatalog> {
        Box::pin(async {
            Ok(AutomationCatalog {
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
        Box::pin(async move { Ok(if archived { vec![] } else { vec![rule()] }) })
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
        assert_eq!(w.find("automation-toggle-rule").label(), Some("Off"));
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
fn mobile_shared_wizard_retains_composer_and_conflict_draft(cx: &mut TestAppContext) {
    let (window, panel, responses) = visit(cx, AutomationLayout::Mobile);
    cx.update_window(window, |_, w, cx| {
        assert_eq!(w.find("automation-panel").bounds().size.width, px(390.));
        w.click("automation-edit-rule", cx);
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
        w.click("automation-edit-rule", cx);
        w.click("save-automation", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("automation-editor").is_some());
        assert!(panel.read(cx).wizard_error.contains("changed"));
        assert!(!panel.read(cx).wizard_saving);
    })
    .unwrap();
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
        window.click("automation-edit-rule", cx);
        window.click("add-automation-action", cx);
        window.within("popup-menu").click(0usize, cx);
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
