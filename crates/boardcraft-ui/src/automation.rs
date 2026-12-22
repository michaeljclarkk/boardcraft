//! One Automations screen for Windows, browser and Android.
//! The shared editor owns draft recovery and presentation. Shell transports provide storage and network I/O.
mod drafts;
use boardcraft_client::{
    AutomationAction, AutomationActionGroup, AutomationActionKind, AutomationCatalog,
    AutomationCondition, AutomationConditionMode, AutomationConditionOperator, AutomationDateBasis,
    AutomationDefinition, AutomationHistory, AutomationOutcome, AutomationRecipient,
    AutomationRule, AutomationRun, AutomationTrigger, AutomationTriggerKind, EditError,
    ResolveAutomationRule, RuleDisposition, SaveAutomationRule,
    plugins::automation::AutomationExtension,
};
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ListSizingBehavior, ParentElement, Pixels,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Task, TestSupportExt,
    Window,
    assets::IconName,
    base::{Disableable, ElementExt as _, Selectable},
    component::{
        ActiveTheme, Sizable, Size, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        popover::Popover,
        v_virtual_list,
    },
    div,
    prelude::FluentBuilder,
    px, size,
};
use std::{collections::HashMap, future::Future, pin::Pin, rc::Rc};
use uuid::Uuid;

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
pub use native::NativeAutomationTransport;

/// An owned request; native and browser shells supply their own execution.
pub type AutomationFuture<T> = Pin<Box<dyn Future<Output = Result<T, EditError>> + 'static>>;

/// I/O boundary for the shared screen. All draft and response state stays here.
pub trait AutomationTransport {
    fn catalog(&self, board: Uuid) -> AutomationFuture<AutomationCatalog>;
    fn rules(
        &self,
        board: Uuid,
        archived: bool,
        offset: i64,
    ) -> AutomationFuture<Vec<AutomationRule>>;
    fn history(
        &self,
        board: Uuid,
        rule: Option<String>,
        offset: i64,
    ) -> AutomationFuture<AutomationHistory>;
    fn save(&self, board: Uuid, input: SaveAutomationRule) -> AutomationFuture<AutomationRule>;
    fn resolve(
        &self,
        _board: Uuid,
        _input: ResolveAutomationRule,
    ) -> AutomationFuture<AutomationRule> {
        Box::pin(async { Err(EditError::InvalidDraft) })
    }
    fn set_enabled(
        &self,
        board: Uuid,
        id: String,
        revision: i64,
        enabled: bool,
    ) -> AutomationFuture<AutomationRule>;
    fn set_archived(
        &self,
        board: Uuid,
        id: String,
        revision: i64,
        archived: bool,
    ) -> AutomationFuture<AutomationRule>;
}

pub use crate::UiPresentation as AutomationLayout;

/// The shell must leave this board and restore sign-in after session rejection.
pub struct AutomationSessionRejected;
impl EventEmitter<AutomationSessionRejected> for AutomationPanel {}

/// The application caps a rule page at 250 rows and a run page at 50.
const RULE_PAGE: usize = 250;
/// `client-policy.json` automation limits used by the application editor.
const MAXIMUM_OFFSET_DAYS: i32 = 3650;
const MAXIMUM_ACTION_GROUPS: usize = 8;

/// The modal asked to close; the board keeps the visit and returns focus.
pub struct AutomationClosed;
/// A run's item button was pressed; the board selects that item.
pub struct AutomationItemOpened(pub String);
/// The Button automation lookup completed and the shared composer is ready.
pub struct AutomationButtonLookupReady;
/// The Button automation lookup failed before the composer could open.
pub struct AutomationButtonLookupFailed(pub String);

impl EventEmitter<AutomationClosed> for AutomationPanel {}
impl EventEmitter<AutomationItemOpened> for AutomationPanel {}
impl EventEmitter<AutomationButtonLookupReady> for AutomationPanel {}
impl EventEmitter<AutomationButtonLookupFailed> for AutomationPanel {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Manage,
    History,
}

#[derive(Clone, Copy)]
enum AutomationManageRow {
    Header,
    Rule(usize),
    LoadMore,
}

impl AutomationManageRow {
    fn code(self) -> u64 {
        match self {
            AutomationManageRow::Header => u64::MAX - 1,
            AutomationManageRow::Rule(index) => index as u64,
            AutomationManageRow::LoadMore => u64::MAX,
        }
    }

    fn fallback(self) -> f32 {
        match self {
            AutomationManageRow::Header => 48.,
            AutomationManageRow::Rule(_) => 900.,
            AutomationManageRow::LoadMore => 32.,
        }
    }
}

#[derive(Clone, Copy)]
enum AutomationHistoryRow {
    Run(usize),
    LoadMore,
}

impl AutomationHistoryRow {
    fn code(self) -> u64 {
        match self {
            AutomationHistoryRow::Run(index) => index as u64,
            AutomationHistoryRow::LoadMore => u64::MAX,
        }
    }

    fn fallback(self) -> f32 {
        match self {
            AutomationHistoryRow::Run(_) => 140.,
            AutomationHistoryRow::LoadMore => 32.,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    TriggerKind,
    TriggerColumn,
    TriggerPrevious,
    TriggerValue,
    ConditionColumn(u64),
    ConditionOperator(u64),
    ConditionValue(u64),
    ActionKind(u64),
    ActionColumn(u64),
    ActionValue(u64),
    ActionBasis(u64),
    ActionRecipient(u64),
    ActionPerson(u64),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftCondition {
    slot: u64,
    condition: AutomationCondition,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftAction {
    slot: u64,
    action: AutomationAction,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftGroup {
    slot: u64,
    mode: AutomationConditionMode,
    conditions: Vec<DraftCondition>,
    actions: Vec<DraftAction>,
}

/// The saved editor state includes unsaved field choices and the stable create identity.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    id: String,
    expected_revision: i64,
    name: String,
    enabled: bool,
    trigger: AutomationTrigger,
    trigger_chosen: bool,
    conditions_mode: AutomationConditionMode,
    conditions: Vec<DraftCondition>,
    actions: Vec<DraftAction>,
    groups: Vec<DraftGroup>,
}

impl Draft {
    fn maximum_slot(&self) -> u64 {
        self.conditions
            .iter()
            .map(|condition| condition.slot)
            .chain(self.actions.iter().map(|action| action.slot))
            .chain(self.groups.iter().flat_map(|group| {
                std::iter::once(group.slot)
                    .chain(group.conditions.iter().map(|condition| condition.slot))
                    .chain(group.actions.iter().map(|action| action.slot))
            }))
            .max()
            .unwrap_or(0)
    }

    fn blank(slots: &mut u64) -> Self {
        let id = format!("custom-{}", Uuid::new_v4().simple());
        let _ = slots;
        Self {
            id,
            expected_revision: 0,
            name: "New automation".into(),
            enabled: true,
            trigger: AutomationTrigger {
                kind: AutomationTriggerKind::ItemCreated,
                column_id: None,
                value: None,
                previous_value: None,
            },
            trigger_chosen: false,
            conditions_mode: AutomationConditionMode::All,
            conditions: Vec::new(),
            actions: Vec::new(),
            groups: Vec::new(),
        }
    }

    fn from_rule(rule: &AutomationRule) -> Self {
        let definition = rule.definition.clone().unwrap_or(AutomationDefinition {
            trigger: AutomationTrigger {
                kind: AutomationTriggerKind::ItemCreated,
                column_id: None,
                value: None,
                previous_value: None,
            },
            conditions: Vec::new(),
            actions: Vec::new(),
            conditions_mode: AutomationConditionMode::All,
            action_groups: Vec::new(),
        });
        let mut next = 0;
        Self {
            id: rule.id.clone(),
            expected_revision: rule.revision,
            name: rule.name.clone(),
            enabled: rule.enabled,
            trigger: definition.trigger,
            trigger_chosen: true,
            conditions_mode: definition.conditions_mode,
            conditions: definition
                .conditions
                .into_iter()
                .map(|condition| {
                    next += 1;
                    DraftCondition {
                        slot: next,
                        condition,
                    }
                })
                .collect(),
            actions: definition
                .actions
                .into_iter()
                .map(|action| {
                    next += 1;
                    DraftAction { slot: next, action }
                })
                .collect(),
            groups: definition
                .action_groups
                .into_iter()
                .map(|group| {
                    next += 1;
                    DraftGroup {
                        slot: next,
                        mode: group.mode,
                        conditions: group
                            .conditions
                            .into_iter()
                            .map(|condition| {
                                next += 1;
                                DraftCondition {
                                    slot: next,
                                    condition,
                                }
                            })
                            .collect(),
                        actions: group
                            .actions
                            .into_iter()
                            .map(|action| {
                                next += 1;
                                DraftAction { slot: next, action }
                            })
                            .collect(),
                    }
                })
                .collect(),
        }
    }

    fn definition(&self) -> AutomationDefinition {
        AutomationDefinition {
            trigger: self.trigger.clone(),
            conditions: self
                .conditions
                .iter()
                .map(|condition| condition.condition.clone())
                .collect(),
            actions: self
                .actions
                .iter()
                .map(|action| action.action.clone())
                .collect(),
            conditions_mode: self.conditions_mode,
            action_groups: self
                .groups
                .iter()
                .map(|group| AutomationActionGroup {
                    conditions: group
                        .conditions
                        .iter()
                        .map(|condition| condition.condition.clone())
                        .collect(),
                    actions: group
                        .actions
                        .iter()
                        .map(|action| action.action.clone())
                        .collect(),
                    mode: group.mode,
                })
                .collect(),
        }
    }

    fn total_actions(&self) -> usize {
        self.actions.len()
            + self
                .groups
                .iter()
                .map(|group| group.actions.len())
                .sum::<usize>()
    }

    fn total_conditions(&self) -> usize {
        self.conditions.len()
            + self
                .groups
                .iter()
                .map(|group| group.conditions.len())
                .sum::<usize>()
    }

    fn action(&self, slot: u64) -> Option<&DraftAction> {
        self.actions
            .iter()
            .find(|action| action.slot == slot)
            .or_else(|| {
                self.groups
                    .iter()
                    .flat_map(|group| &group.actions)
                    .find(|action| action.slot == slot)
            })
    }

    fn action_mut(&mut self, slot: u64) -> Option<&mut DraftAction> {
        self.actions
            .iter_mut()
            .find(|action| action.slot == slot)
            .or_else(|| {
                self.groups
                    .iter_mut()
                    .flat_map(|group| &mut group.actions)
                    .find(|action| action.slot == slot)
            })
    }

    fn condition_mut(&mut self, slot: u64) -> Option<&mut DraftCondition> {
        self.conditions
            .iter_mut()
            .find(|condition| condition.slot == slot)
            .or_else(|| {
                self.groups
                    .iter_mut()
                    .flat_map(|group| &mut group.conditions)
                    .find(|condition| condition.slot == slot)
            })
    }
}

fn blank_action(kind: AutomationActionKind) -> AutomationAction {
    AutomationAction {
        kind,
        column_id: (kind == AutomationActionKind::AssignCreator).then(|| "Entered".into()),
        value: None,
        person_ids: Vec::new(),
        days: 0,
        recipient: Some(AutomationRecipient::People),
        title: None,
        message: None,
        date_basis: Some(AutomationDateBasis::Today),
    }
}

fn ui_key(value: impl std::fmt::Display) -> SharedString {
    value.to_string().into()
}

fn trigger_phrase(kind: AutomationTriggerKind) -> &'static str {
    match kind {
        AutomationTriggerKind::ItemCreated => "an item is created",
        AutomationTriggerKind::ButtonClicked => "a button is clicked",
        AutomationTriggerKind::ColumnChanged => "a column changes",
        AutomationTriggerKind::PersonAssigned => "a person is assigned",
        AutomationTriggerKind::PersonMentioned => "a person is mentioned",
        AutomationTriggerKind::UpdatePosted => "an update is posted",
        AutomationTriggerKind::ReplyPosted => "a reply is posted",
        AutomationTriggerKind::ReactionAdded => "a reaction is added",
    }
}

fn action_phrase(kind: AutomationActionKind) -> &'static str {
    match kind {
        AutomationActionKind::AssignPeople => "add assignee",
        AutomationActionKind::AssignCreator => "assign item creator",
        AutomationActionKind::SetDate => "set date",
        AutomationActionKind::PushDate => "push date",
        AutomationActionKind::MoveToGroup => "move item to group",
        AutomationActionKind::ChangeStatus => "change status",
        AutomationActionKind::Notify => "notify someone",
        AutomationActionKind::ReplacePeople => "replace assignees",
        AutomationActionKind::ClearPeople => "clear assignees",
    }
}

fn operator_phrase(operator: AutomationConditionOperator) -> &'static str {
    match operator {
        AutomationConditionOperator::Is => "is",
        AutomationConditionOperator::IsNot => "is not",
        AutomationConditionOperator::IsEmpty => "is empty",
        AutomationConditionOperator::IsNotEmpty => "is not empty",
    }
}

fn mode_phrase(mode: AutomationConditionMode) -> &'static str {
    match mode {
        AutomationConditionMode::All => "all conditions match (AND)",
        AutomationConditionMode::Any => "any condition matches (OR)",
    }
}

fn disposition_phrase(disposition: RuleDisposition) -> &'static str {
    match disposition {
        RuleDisposition::Ready => "Ready",
        RuleDisposition::ReviewRequired => "Review required",
        RuleDisposition::Obsolete => "Obsolete",
    }
}

fn outcome_phrase(outcome: AutomationOutcome) -> &'static str {
    match outcome {
        AutomationOutcome::Succeeded => "Succeeded",
        AutomationOutcome::SkippedDisabled => "Skipped disabled",
        AutomationOutcome::ConditionNotMet => "Condition not met",
    }
}

fn failure(error: &EditError) -> String {
    match error {
        EditError::Conflict => "Automations changed elsewhere. Reload the latest before retrying.",
        EditError::InvalidDraft => "The automation was rejected. Correct the draft and retry.",
        EditError::PermissionDenied => "No permission to change automations on this board.",
        EditError::Missing => "This automation is unavailable. Reload the rules.",
        EditError::SessionRejected => "Session ended. Sign in again.",
        EditError::AccessUnavailable | EditError::HostFault => {
            "The host refused the request. Try again or reload the rules."
        }
        _ => "The result is unconfirmed. Reload the latest before retrying.",
    }
    .to_owned()
}

fn rule_sentence(rule: &AutomationRule) -> String {
    let trigger = if rule.trigger.starts_with("When ") {
        rule.trigger.clone()
    } else {
        let mut text = rule.trigger.chars();
        let first = text
            .next()
            .map(|c| c.to_lowercase().collect::<String>())
            .unwrap_or_default();
        format!("When {first}{}", text.as_str())
    };
    let conditions = if rule.conditions.is_empty() {
        String::new()
    } else {
        format!(", and only if {}", rule.conditions.join(" and "))
    };
    format!(
        "{trigger}{conditions}, then {}",
        rule.actions.join(", then ")
    )
}

fn person_name(catalog: Option<&AutomationCatalog>, id: &str) -> String {
    catalog
        .and_then(|catalog| catalog.people.iter().find(|person| person.id == id))
        .map_or_else(|| id.to_owned(), |person| person.name.clone())
}

fn item_name(catalog: Option<&AutomationCatalog>, id: &str) -> String {
    catalog
        .and_then(|catalog| catalog.items.iter().find(|item| item.id == id))
        .map_or_else(
            || format!("Item {}", id.get(..8).unwrap_or(id)),
            |item| item.name.clone(),
        )
}

fn snapshot_text(snapshot: &str, field: &str, fallback: &str) -> Vec<String> {
    let parsed = serde_json::from_str::<serde_json::Value>(snapshot).ok();
    if let Some(serde_json::Value::Object(record)) = parsed
        && let Some(value) = record.get(field).or_else(|| match field {
            "Trigger" => record
                .get("rule")
                .and_then(|rule| rule.get("trigger"))
                .or_else(|| record.get("trigger")),
            "Actions" => record.get("actions"),
            _ => None,
        })
    {
        match value {
            serde_json::Value::String(text) => return vec![text.clone()],
            serde_json::Value::Array(entries) => {
                let text: Vec<String> = entries
                    .iter()
                    .filter_map(|entry| entry.as_str().map(str::to_owned))
                    .collect();
                if !text.is_empty() {
                    return text;
                }
            }
            _ => {}
        }
    }
    vec![fallback.to_owned()]
}

fn group_choices(catalog: Option<&AutomationCatalog>) -> Vec<(String, String)> {
    catalog
        .and_then(|catalog| catalog.columns.iter().find(|column| column.kind == "group"))
        .map(|column| {
            column
                .choices
                .iter()
                .map(|choice| (choice.value.clone(), choice.name.clone()))
                .collect()
        })
        .unwrap_or_default()
}

struct ResolutionDraft {
    column: String,
    assignee: String,
    decision: Entity<TextareaState>,
    error: String,
    _changes: Subscription,
}

pub struct AutomationPanel {
    transport: Rc<dyn AutomationTransport>,
    layout: AutomationLayout,
    board: Uuid,
    board_name: SharedString,
    owner: bool,
    tab: Tab,
    focus: FocusHandle,
    search: Entity<InputState>,
    search_query: String,
    picker_open: Option<SharedString>,
    picker_trigger: Option<SharedString>,
    picker_focus: FocusHandle,
    picker_search: Entity<InputState>,
    picker_cursor: usize,
    picker_scroll: gpui_kit::ScrollHandle,
    rules_scroll: VirtualListScrollHandle,
    rules_row_heights: Rc<std::cell::RefCell<HashMap<(u64, u64), f32>>>,
    history_scroll: VirtualListScrollHandle,
    history_row_heights: Rc<std::cell::RefCell<HashMap<(u64, u64), f32>>>,
    rules: Option<Vec<AutomationRule>>,
    rules_archived: bool,
    enabled_only: bool,
    compact: bool,
    rules_loading: bool,
    rules_has_more: bool,
    rules_error: String,
    rules_generation: u64,
    rule_busy: Option<String>,
    resolutions: HashMap<String, ResolutionDraft>,
    recipe_open: HashMap<String, bool>,
    evidence_open: HashMap<String, bool>,
    catalog: Option<AutomationCatalog>,
    catalog_loading: bool,
    catalog_error: String,
    history: Vec<AutomationRun>,
    history_rule: Option<String>,
    history_loading: bool,
    history_has_more: bool,
    history_error: String,
    history_generation: u64,
    run_details_open: HashMap<String, bool>,
    storage: Option<drafts::Storage>,
    drafts: HashMap<String, Draft>,
    draft_key: Option<String>,
    wizard_open: bool,
    pending_button_column: Option<Uuid>,
    wizard_error: String,
    wizard_saving: bool,
    latest: Option<AutomationRule>,
    notification_slot: Option<u64>,
    name_input: Entity<InputState>,
    notification_title: Entity<InputState>,
    notification_message: Entity<TextareaState>,
    trigger_previous: Entity<InputState>,
    trigger_value: Entity<InputState>,
    condition_inputs: HashMap<u64, Entity<InputState>>,
    action_inputs: HashMap<u64, Entity<InputState>>,
    next_slot: u64,
    requests: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl AutomationPanel {
    pub fn new(
        transport: Rc<dyn AutomationTransport>,
        board: Uuid,
        board_name: String,
        owner: bool,
        layout: AutomationLayout,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search rules"));
        let name_input = cx.new(|cx| InputState::new(w, cx).placeholder("New automation"));
        let notification_title = cx.new(|cx| InputState::new(w, cx).placeholder("Subject line"));
        let notification_message = cx.new(|cx| TextareaState::new(w, cx));
        let trigger_previous = cx.new(|cx| InputState::new(w, cx).placeholder("Anything"));
        let trigger_value = cx.new(|cx| InputState::new(w, cx).placeholder("Anything"));
        let mut subscriptions = Vec::new();
        let picker_search = cx.new(|cx| InputState::new(w, cx).placeholder("Search"));
        subscriptions.push(cx.subscribe_in(
            &picker_search,
            w,
            |panel: &mut Self, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    panel.picker_cursor = 0;
                    panel.picker_scroll.set_offset(Default::default());
                    cx.notify();
                }
            },
        ));
        subscriptions.push(
            cx.subscribe_in(&search, w, |panel: &mut Self, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    panel.search_query = panel.search.read(cx).value().to_string();
                    cx.notify();
                }
            }),
        );
        subscriptions.push(
            cx.subscribe_in(&name_input, w, |panel: &mut Self, _, event, _, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(key) = panel.draft_key.clone()
                    && let Some(draft) = panel.drafts.get_mut(&key)
                {
                    draft.name = panel.name_input.read(cx).value().to_string();
                    cx.notify();
                }
            }),
        );
        subscriptions.push(cx.subscribe_in(
            &trigger_previous,
            w,
            |panel: &mut Self, _, event, _, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(key) = panel.draft_key.clone()
                    && let Some(draft) = panel.drafts.get_mut(&key)
                {
                    let value = panel.trigger_previous.read(cx).value().to_string();
                    draft.trigger.previous_value = (!value.is_empty()).then_some(value);
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &trigger_value,
            w,
            |panel: &mut Self, _, event, _, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(key) = panel.draft_key.clone()
                    && let Some(draft) = panel.drafts.get_mut(&key)
                {
                    let value = panel.trigger_value.read(cx).value().to_string();
                    draft.trigger.value = (!value.is_empty()).then_some(value);
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &notification_title,
            w,
            |panel: &mut Self, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    panel.notification_changed(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &notification_message,
            w,
            |panel: &mut Self, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    panel.notification_changed(cx);
                }
            },
        ));
        let mut panel = Self {
            transport,
            layout,
            board,
            board_name: board_name.into(),
            owner,
            tab: Tab::Manage,
            focus: cx.focus_handle(),
            search,
            search_query: String::new(),
            picker_open: None,
            picker_trigger: None,
            picker_focus: cx.focus_handle(),
            picker_search,
            picker_cursor: 0,
            picker_scroll: gpui_kit::ScrollHandle::new(),
            rules_scroll: VirtualListScrollHandle::new(),
            rules_row_heights: Rc::new(std::cell::RefCell::new(HashMap::new())),
            history_scroll: VirtualListScrollHandle::new(),
            history_row_heights: Rc::new(std::cell::RefCell::new(HashMap::new())),
            rules: None,
            rules_archived: false,
            enabled_only: false,
            compact: false,
            rules_loading: true,
            rules_has_more: false,
            rules_error: String::new(),
            rules_generation: 0,
            rule_busy: None,
            resolutions: HashMap::new(),
            recipe_open: HashMap::new(),
            evidence_open: HashMap::new(),
            catalog: None,
            catalog_loading: false,
            catalog_error: String::new(),
            history: Vec::new(),
            history_rule: None,
            history_loading: false,
            history_has_more: false,
            history_error: String::new(),
            history_generation: 0,
            run_details_open: HashMap::new(),
            storage: None,
            drafts: HashMap::new(),
            draft_key: None,
            wizard_open: false,
            pending_button_column: None,
            wizard_error: String::new(),
            wizard_saving: false,
            latest: None,
            notification_slot: None,
            name_input,
            notification_title,
            notification_message,
            trigger_previous,
            trigger_value,
            condition_inputs: HashMap::new(),
            action_inputs: HashMap::new(),
            next_slot: 0,
            requests: Vec::new(),
            _subscriptions: subscriptions,
        };
        panel.load_rules(false, w, cx);
        panel.load_catalog(w, cx);
        panel
    }

    pub fn focus_first(&mut self, w: &mut Window, cx: &mut App) {
        self.focus.focus(w, cx);
    }

    /// Open the existing ButtonClicked rule for a column, or seed the shared
    /// composer with that trigger when the column has no rule yet.
    pub fn open_button_draft(&mut self, column: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        self.pending_button_column = Some(column);
        self.try_open_button_draft(w, cx);
    }

    fn try_open_button_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.storage.as_ref().is_some_and(|storage| storage.loading) {
            return;
        }
        let Some(column) = self.pending_button_column else {
            return;
        };
        let column_id = column.to_string();
        let existing = self.rules.as_ref().and_then(|rules| {
            rules
                .iter()
                .find(|rule| {
                    rule.definition.as_ref().is_some_and(|definition| {
                        definition.trigger.kind == AutomationTriggerKind::ButtonClicked
                            && definition.trigger.column_id.as_deref() == Some(column_id.as_str())
                    })
                })
                .cloned()
        });
        if self.rules.is_none() {
            return;
        }
        if self.rules_loading {
            return;
        }
        if self.rules_has_more {
            self.load_rules(true, w, cx);
            return;
        }
        self.pending_button_column = None;
        if let Some(rule) = existing {
            self.open_rule_draft(&rule, w, cx);
            cx.emit(AutomationButtonLookupReady);
            return;
        }
        let key = format!("button-{column_id}");
        if !self.drafts.contains_key(&key) {
            let draft = Draft::blank(&mut self.next_slot);
            self.drafts.insert(key.clone(), draft);
        }
        if let Some(draft) = self.drafts.get_mut(&key) {
            draft.trigger_chosen = true;
            draft.trigger = AutomationTrigger {
                kind: AutomationTriggerKind::ButtonClicked,
                column_id: Some(column_id),
                value: None,
                previous_value: None,
            };
        }
        self.show_draft(key, w, cx);
        cx.emit(AutomationButtonLookupReady);
    }

    fn active_draft(&self) -> Option<&Draft> {
        self.draft_key.as_ref().and_then(|key| self.drafts.get(key))
    }

    fn active_draft_mut(&mut self) -> Option<&mut Draft> {
        let key = self.draft_key.clone()?;
        self.drafts.get_mut(&key)
    }

    fn slot(&mut self) -> u64 {
        self.next_slot += 1;
        self.next_slot
    }

    fn load_rules(&mut self, more: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.rules_generation += 1;
        let generation = self.rules_generation;
        let offset = if more {
            self.rules.as_ref().map_or(0, Vec::len) as i64
        } else {
            0
        };
        self.rules_loading = true;
        self.rules_error.clear();
        let (transport, board, archived) =
            (self.transport.clone(), self.board, self.rules_archived);
        self.requests.push(cx.spawn_in(w, async move |panel, cx| {
            let result = transport.rules(board, archived, offset).await;
            let _ = panel.update_in(cx, |panel, w, cx| {
                if panel.rules_generation != generation {
                    return;
                }
                panel.rules_loading = false;
                match result {
                    Ok(mut rules) => {
                        for rule in &rules {
                            panel.prepare_resolution(rule, w, cx);
                        }
                        panel.rules_has_more = rules.len() == RULE_PAGE;
                        if more {
                            if let Some(current) = &mut panel.rules {
                                current.append(&mut rules);
                            }
                            panel.try_open_button_draft(w, cx);
                        } else {
                            panel.rules = Some(rules);
                            panel.try_open_button_draft(w, cx);
                        }
                    }
                    Err(error) => {
                        let message = panel.request_error(&error, cx);
                        panel.rules_error = message.clone();
                        if panel.pending_button_column.is_some() {
                            cx.emit(AutomationButtonLookupFailed(message));
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load_catalog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.catalog_loading {
            return;
        }
        self.catalog_loading = true;
        self.catalog_error.clear();
        let (transport, board) = (self.transport.clone(), self.board);
        self.requests.push(cx.spawn_in(w, async move |panel, cx| {
            let result = transport.catalog(board).await;
            let _ = panel.update(cx, |panel, cx| {
                panel.catalog_loading = false;
                match result {
                    Ok(catalog) => panel.catalog = Some(catalog),
                    Err(error) => panel.catalog_error = panel.request_error(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load_history(&mut self, more: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.history_generation += 1;
        let generation = self.history_generation;
        let offset = if more { self.history.len() as i64 } else { 0 };
        self.history_loading = true;
        self.history_error.clear();
        let (transport, board, rule) = (
            self.transport.clone(),
            self.board,
            self.history_rule.clone(),
        );
        self.requests.push(cx.spawn_in(w, async move |panel, cx| {
            let result = transport.history(board, rule, offset).await;
            let _ = panel.update(cx, |panel, cx| {
                if panel.history_generation != generation {
                    return;
                }
                panel.history_loading = false;
                match result {
                    Ok(page) => {
                        panel.history_has_more = page.has_more;
                        if more {
                            panel.history.extend(page.runs);
                        } else {
                            panel.history = page.runs;
                        }
                    }
                    Err(error) => panel.history_error = panel.request_error(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_rule(&mut self, rule: AutomationRule, w: &mut Window, cx: &mut Context<Self>) {
        if self.rule_busy.is_some() || !self.owner {
            return;
        }
        self.rule_busy = Some(rule.id.clone());
        self.rules_error.clear();
        let (transport, board) = (self.transport.clone(), self.board);
        let enabled = !rule.enabled;
        self.requests.push(cx.spawn_in(w, async move |panel, cx| {
            let result = transport
                .set_enabled(board, rule.id, rule.revision, enabled)
                .await;
            let _ = panel.update(cx, |panel, cx| {
                panel.rule_busy = None;
                match result {
                    Ok(accepted) => panel.accept_rule(accepted),
                    Err(error) => panel.rules_error = panel.request_error(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn accept_rule(&mut self, accepted: AutomationRule) {
        if let Some(rules) = &mut self.rules
            && let Some(existing) = rules.iter_mut().find(|rule| rule.id == accepted.id)
        {
            *existing = accepted;
        }
    }

    fn set_archived(&mut self, rule: AutomationRule, w: &mut Window, cx: &mut Context<Self>) {
        if self.rule_busy.is_some() || !self.owner {
            return;
        }
        self.rule_busy = Some(rule.id.clone());
        self.rules_error.clear();
        let (transport, board) = (self.transport.clone(), self.board);
        let archived = !rule.archived;
        self.requests.push(cx.spawn_in(w, async move |panel, cx| {
            let result = transport
                .set_archived(board, rule.id, rule.revision, archived)
                .await;
            let _ = panel.update_in(cx, |panel, w, cx| {
                panel.rule_busy = None;
                match result {
                    Ok(_) => panel.load_rules(false, w, cx),
                    Err(error) => panel.rules_error = panel.request_error(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn open_history(
        &mut self,
        rule: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab = Tab::History;
        self.history_rule = rule;
        self.history.clear();
        self.history_has_more = false;
        self.load_history(false, w, cx);
        cx.notify();
    }

    fn choose_history_rule(
        &mut self,
        rule: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history_rule = rule;
        self.history.clear();
        self.history_has_more = false;
        self.load_history(false, w, cx);
    }

    fn pick(&mut self, pick: Pick, value: &str, w: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::TriggerKind => {
                let trigger =
                    if let Some(trigger) = self.extension(value).and_then(|e| e.trigger.clone()) {
                        trigger
                    } else if let Ok(kind) =
                        serde_json::from_value(serde_json::Value::String(value.to_owned()))
                    {
                        AutomationTrigger {
                            kind,
                            column_id: None,
                            value: None,
                            previous_value: None,
                        }
                    } else {
                        return;
                    };
                if let Some(draft) = self.active_draft_mut() {
                    draft.trigger_chosen = true;
                    draft.trigger = trigger.clone();
                    self.trigger_previous.update(cx, |input, cx| {
                        input.set_value(trigger.previous_value.unwrap_or_default(), w, cx);
                    });
                    self.trigger_value.update(cx, |input, cx| {
                        input.set_value(trigger.value.unwrap_or_default(), w, cx);
                    });
                }
            }
            Pick::TriggerColumn => {
                if let Some(draft) = self.active_draft_mut() {
                    draft.trigger.column_id = Some(value.to_owned());
                    draft.trigger.value = None;
                    draft.trigger.previous_value = None;
                }
                self.trigger_previous.update(cx, |input, cx| {
                    input.set_value("", w, cx);
                });
                self.trigger_value.update(cx, |input, cx| {
                    input.set_value("", w, cx);
                });
            }
            Pick::TriggerPrevious => {
                if let Some(draft) = self.active_draft_mut() {
                    draft.trigger.previous_value = trigger_choice(value);
                }
            }
            Pick::TriggerValue => {
                if let Some(draft) = self.active_draft_mut() {
                    draft.trigger.value = trigger_choice(value);
                }
            }
            Pick::ConditionColumn(slot) => {
                let preset = self.extension(value).and_then(|e| e.condition.clone());
                if let Some(draft) = self.active_draft_mut()
                    && let Some(condition) = draft.condition_mut(slot)
                {
                    condition.condition = preset.unwrap_or_else(|| AutomationCondition {
                        column_id: value.to_owned(),
                        operator: condition.condition.operator,
                        value: None,
                    });
                    let text = condition.condition.value.clone().unwrap_or_default();
                    if let Some(input) = self.condition_inputs.get(&slot) {
                        input.update(cx, |input, cx| input.set_value(text, w, cx));
                    }
                }
            }
            Pick::ConditionOperator(slot) => {
                let Ok(operator) = serde_json::from_value::<AutomationConditionOperator>(
                    serde_json::Value::String(value.to_owned()),
                ) else {
                    return;
                };
                if let Some(draft) = self.active_draft_mut()
                    && let Some(condition) = draft.condition_mut(slot)
                {
                    condition.condition.operator = operator;
                    if !matches!(
                        operator,
                        AutomationConditionOperator::Is | AutomationConditionOperator::IsNot
                    ) {
                        condition.condition.value = None;
                    }
                }
            }
            Pick::ConditionValue(slot) => {
                if let Some(draft) = self.active_draft_mut()
                    && let Some(condition) = draft.condition_mut(slot)
                {
                    condition.condition.value = value_choice(value);
                }
            }
            Pick::ActionKind(slot) => {
                let Some(selected) = self.action_choice(value) else {
                    return;
                };
                let days = selected.days;
                if let Some(draft) = self.active_draft_mut()
                    && let Some(action) = draft.action_mut(slot)
                {
                    action.action = selected;
                }
                if let Some(input) = self.action_inputs.get(&slot) {
                    input.update(cx, |input, cx| input.set_value(days.to_string(), w, cx));
                }
            }
            Pick::ActionColumn(slot) => {
                if let Some(draft) = self.active_draft_mut()
                    && let Some(action) = draft.action_mut(slot)
                {
                    action.action.column_id = Some(value.to_owned());
                    action.action.value = None;
                }
            }
            Pick::ActionValue(slot) => {
                if let Some(draft) = self.active_draft_mut()
                    && let Some(action) = draft.action_mut(slot)
                {
                    action.action.value = value_choice(value);
                }
            }
            Pick::ActionBasis(slot) => {
                let Ok(basis) = serde_json::from_value::<AutomationDateBasis>(
                    serde_json::Value::String(value.to_owned()),
                ) else {
                    return;
                };
                if let Some(draft) = self.active_draft_mut()
                    && let Some(action) = draft.action_mut(slot)
                {
                    action.action.date_basis = Some(basis);
                }
            }
            Pick::ActionRecipient(slot) => {
                let Ok(recipient) = serde_json::from_value::<AutomationRecipient>(
                    serde_json::Value::String(value.to_owned()),
                ) else {
                    return;
                };
                if let Some(draft) = self.active_draft_mut()
                    && let Some(action) = draft.action_mut(slot)
                {
                    action.action.recipient = Some(recipient);
                    if recipient != AutomationRecipient::Assigned {
                        action.action.column_id = None;
                    }
                }
            }
            Pick::ActionPerson(slot) => {
                if let Some(draft) = self.active_draft_mut()
                    && let Some(action) = draft.action_mut(slot)
                    && !action.action.person_ids.iter().any(|id| id == value)
                {
                    action.action.person_ids.push(value.to_owned());
                }
            }
        }
        cx.notify();
    }

    fn ensure_days_input(&mut self, slot: u64, days: i32, w: &mut Window, cx: &mut Context<Self>) {
        if self.action_inputs.contains_key(&slot) {
            return;
        }
        let input = cx.new(|cx| InputState::new(w, cx).default_value(days.to_string()));
        let events = cx.subscribe_in(&input, w, move |panel: &mut Self, _, event, _, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(days) = panel
                    .action_inputs
                    .get(&slot)
                    .and_then(|input| input.read(cx).value().parse::<i32>().ok())
                && let Some(draft) = panel.active_draft_mut()
                && let Some(action) = draft.action_mut(slot)
            {
                action.action.days = days.clamp(-MAXIMUM_OFFSET_DAYS, MAXIMUM_OFFSET_DAYS);
                cx.notify();
            }
        });
        self.action_inputs.insert(slot, input);
        self._subscriptions.push(events);
    }

    fn notification_changed(&mut self, cx: &mut Context<Self>) {
        let Some(slot) = self.notification_slot else {
            return;
        };
        let title = self.notification_title.read(cx).value().to_string();
        let message = self.notification_message.read(cx).value().to_string();
        if let Some(draft) = self.active_draft_mut()
            && let Some(action) = draft.action_mut(slot)
        {
            action.action.title = (!title.is_empty()).then_some(title);
            action.action.message = (!message.is_empty()).then_some(message);
        }
        cx.notify();
    }

    fn open_notification(&mut self, slot: u64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.active_draft().and_then(|draft| draft.action(slot)) else {
            return;
        };
        let title = action.action.title.clone().unwrap_or_default();
        let message = action.action.message.clone().unwrap_or_default();
        self.notification_title.update(cx, |input, cx| {
            input.set_value(title, w, cx);
        });
        self.notification_message.update(cx, |input, cx| {
            input.set_value(message, w, cx);
        });
        self.notification_slot = Some(slot);
        self.notification_title
            .update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }

    fn append_token(&mut self, token: &str, w: &mut Window, cx: &mut Context<Self>) {
        let mut message = self.notification_message.read(cx).value().to_string();
        message.push_str(token);
        self.notification_message
            .update(cx, |input, cx| input.set_value(message, w, cx));
        // Programmatic edits do not emit InputEvent::Change.
        self.notification_changed(cx);
    }
}

// ---------------------------------------------------------------------------
// Shared labels and choices
// ---------------------------------------------------------------------------

fn value_choice(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

fn wire<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn all_columns(catalog: Option<&AutomationCatalog>) -> Vec<(String, String)> {
    catalog
        .map(|catalog| {
            catalog
                .columns
                .iter()
                .map(|column| (column.id.clone(), column.name.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn named_columns(catalog: Option<&AutomationCatalog>, kind: &str) -> Vec<(String, String)> {
    catalog
        .map(|catalog| {
            catalog
                .columns
                .iter()
                .filter(|column| column.kind == kind)
                .map(|column| (column.id.clone(), column.name.clone()))
                .collect()
        })
        .unwrap_or_default()
}

// Empty is a real status filter. A wildcard has no stored value.
const ANY_TRIGGER_VALUE: &str = "\0any";

fn trigger_choice(value: &str) -> Option<String> {
    (value != ANY_TRIGGER_VALUE).then(|| value.to_owned())
}

fn column_choices(
    catalog: Option<&AutomationCatalog>,
    column: Option<&str>,
) -> Vec<(String, String)> {
    column
        .and_then(|id| catalog?.columns.iter().find(|column| column.id == id))
        .map(|column| {
            column
                .choices
                .iter()
                .map(|choice| (choice.value.clone(), choice.name.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn trigger_choices(
    catalog: Option<&AutomationCatalog>,
    column: Option<&str>,
) -> Vec<(String, String)> {
    let mut choices = vec![(ANY_TRIGGER_VALUE.to_owned(), "Anything".to_owned())];
    if column_kind(catalog, column) == Some("status") {
        choices.push((String::new(), "Empty".to_owned()));
    }
    choices.extend(column_choices(catalog, column));
    choices
}

fn choice_name(choices: &[(String, String)], value: Option<&str>) -> String {
    value
        .and_then(|value| {
            choices
                .iter()
                .find(|(key, _)| key == value)
                .map(|(_, name)| name.clone())
        })
        .unwrap_or_else(|| match value {
            Some(value) if !value.is_empty() => value.to_owned(),
            _ => "Anything".to_owned(),
        })
}

fn column_kind<'a>(catalog: Option<&'a AutomationCatalog>, id: Option<&str>) -> Option<&'a str> {
    let id = id?;
    catalog?
        .columns
        .iter()
        .find(|column| column.id == id)
        .map(|column| column.kind.as_str())
}

fn is_text_kind(kind: Option<&str>) -> bool {
    matches!(kind, Some("text" | "date" | "number"))
}

fn recipient_phrase(
    recipient: AutomationRecipient,
    trigger: AutomationTriggerKind,
) -> &'static str {
    match recipient {
        AutomationRecipient::People => "people",
        AutomationRecipient::Assigned => "Assigned",
        AutomationRecipient::Creator => "item creator",
        AutomationRecipient::TriggerPeople => match trigger {
            AutomationTriggerKind::PersonAssigned => "newly assigned people",
            AutomationTriggerKind::PersonMentioned => "newly mentioned people",
            AutomationTriggerKind::ReactionAdded => "person who reacted",
            _ => "person who posted",
        },
    }
}

fn recipient_choices(trigger: AutomationTriggerKind) -> Vec<(String, String)> {
    let mut choices = vec![
        ("people".to_owned(), "people".to_owned()),
        ("assigned".to_owned(), "Assigned".to_owned()),
        ("creator".to_owned(), "item creator".to_owned()),
    ];
    if matches!(
        trigger,
        AutomationTriggerKind::PersonAssigned
            | AutomationTriggerKind::PersonMentioned
            | AutomationTriggerKind::UpdatePosted
            | AutomationTriggerKind::ReplyPosted
            | AutomationTriggerKind::ReactionAdded
    ) {
        choices.push((
            "trigger_people".to_owned(),
            recipient_phrase(AutomationRecipient::TriggerPeople, trigger).to_owned(),
        ));
    }
    choices
}

fn notification_tokens(trigger: AutomationTriggerKind) -> Vec<(&'static str, &'static str)> {
    let mut tokens = vec![
        ("Item name", "{item.name}"),
        ("Board name", "{board.name}"),
        ("Item ID", "{item.id}"),
    ];
    if matches!(
        trigger,
        AutomationTriggerKind::PersonMentioned
            | AutomationTriggerKind::UpdatePosted
            | AutomationTriggerKind::ReplyPosted
            | AutomationTriggerKind::ReactionAdded
    ) {
        tokens.extend([
            ("Update link", "{post.url}"),
            ("Update ID", "{post.id}"),
            ("Person who triggered", "{actor.name}"),
        ]);
    }
    if trigger == AutomationTriggerKind::ReactionAdded {
        tokens.push(("Reaction", "{reaction.type}"));
    }
    tokens
}

fn format_timestamp(raw: &str) -> String {
    let text = raw.trim_end_matches('Z');
    if text.len() >= 16
        && text.as_bytes()[4] == b'-'
        && text.as_bytes()[7] == b'-'
        && text.as_bytes()[10] == b'T'
    {
        format!("{} {}", &text[..10], &text[11..16])
    } else {
        text.to_owned()
    }
}

// The default button label is a single ellipsized line. Recipe values need
// to wrap inside their popover anchor while retaining the whole touch target.
fn mobile_recipe_field(button: Button, label: SharedString, size: f32, cx: &App) -> Button {
    button
        .ghost()
        .h_auto()
        .min_h(px(44.))
        .min_w_0()
        .max_w_full()
        .px(px(2.))
        .py_1()
        .accessibility_label(label.clone())
        .child(
            div()
                .min_w_0()
                .max_w_full()
                .whitespace_normal()
                .text_left()
                .text_size(px(size))
                .line_height(px(size * 1.25))
                .border_b_1()
                .border_dashed()
                .border_color(cx.theme().muted_foreground)
                .child(label),
        )
}

impl AutomationPanel {
    #[expect(
        clippy::type_complexity,
        reason = "The picker accepts one panel-specific choice callback without a one-use wrapper type"
    )]
    fn picker(
        &self,
        cx: &mut Context<Self>,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        choices: Vec<(String, String)>,
        on_pick: Rc<dyn Fn(&mut Self, String, &mut Window, &mut Context<Self>)>,
    ) -> AnyElement {
        let id = id.into();
        let label = label.into();
        let people = id.starts_with("action-people-");
        let recipe = id.starts_with("automation-trigger-")
            || id.starts_with("trigger-")
            || id.starts_with("action-")
            || id.starts_with("add-automation-action");
        let sentence = self.layout == AutomationLayout::Desktop && recipe;
        let mobile = self.layout == AutomationLayout::Mobile;
        let search_label = if people {
            "Search people".to_owned()
        } else {
            format!("Search {}", label.to_lowercase())
        };
        let owner = cx.weak_entity();
        let trigger = Button::new(id.clone())
            .disabled(self.wizard_saving)
            .when(self.picker_trigger.as_ref() == Some(&id), |button| {
                button.track_focus(&self.picker_focus)
            })
            .with_size(if sentence {
                Size::Large
            } else {
                control_size(self.layout)
            })
            .when(sentence, |b| {
                b.ghost().accessibility_label(label.clone()).child(
                    div()
                        .text_size(px(30.))
                        .border_b_1()
                        .border_dashed()
                        .border_color(cx.theme().muted_foreground)
                        .child(label.clone()),
                )
            })
            .when(mobile, |b| {
                mobile_recipe_field(b, label.clone(), if recipe { 23. } else { 18. }, cx)
            })
            .when(!sentence && !mobile, |b| b.label(label));
        Popover::new(ui_key(format!("automation-picker-{id}")))
            .when(mobile, |popover| {
                popover.trigger_style(gpui_kit::StyleRefinement::default().min_w_0().max_w_full())
            })
            .track_focus(&self.picker_search.read(cx).focus_handle(cx))
            .open(self.picker_open.as_ref() == Some(&id))
            .on_open_change(cx.listener(move |panel, shown: &bool, w, cx| {
                if *shown {
                    panel.picker_open = Some(id.clone());
                    panel.picker_trigger = Some(id.clone());
                    panel.picker_cursor = 0;
                    panel.picker_scroll.set_offset(Default::default());
                    panel.picker_search.update(cx, |input, cx| {
                        input.set_value("", w, cx);
                        input.focus(w, cx);
                    });
                } else if panel.picker_open.as_ref() == Some(&id) {
                    panel.picker_open = None;
                }
                cx.notify();
            }))
            .trigger(trigger)
            .content(move |_, w, cx| {
                owner
                    .update(cx, |panel, cx| {
                        let query = panel.picker_search.read(cx).value().trim().to_lowercase();
                        let results: Vec<_> = choices
                            .iter()
                            .filter(|(_, name)| name.to_lowercase().contains(&query))
                            .collect();
                        let ids: Vec<_> = results.iter().map(|(id, _)| id.clone()).collect();
                        let mut list = div()
                            .id(if people {
                                "automation-people-results"
                            } else {
                                "automation-picker-results"
                            })
                            .max_h(px(232.).min(w.viewport_size().height * 0.4))
                            .overflow_y_scroll()
                            .track_scroll(&panel.picker_scroll);
                        if results.is_empty() {
                            list = list.child("No matches");
                        }
                        for (index, (value, name)) in results.into_iter().enumerate() {
                            let value = value.clone();
                            let select = on_pick.clone();
                            let option = if people {
                                format!("automation-person-{value}")
                            } else {
                                format!("automation-option-{value}")
                            };
                            list = list.child(
                                Button::new(ui_key(option))
                                    .with_size(control_size(panel.layout))
                                    .w_full()
                                    .justify_start()
                                    .ghost()
                                    .when(panel.layout == AutomationLayout::Desktop, |b| {
                                        b.label(name.clone())
                                    })
                                    .when(panel.layout == AutomationLayout::Mobile, |b| {
                                        b.h_auto()
                                            .min_h(px(44.))
                                            .py_1()
                                            .accessibility_label(name.clone())
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .w_full()
                                                    .whitespace_normal()
                                                    .text_left()
                                                    .child(name.clone()),
                                            )
                                    })
                                    .when(index == panel.picker_cursor, |b| b.bg(cx.theme().accent))
                                    .on_click(cx.listener(move |panel, _, w, cx| {
                                        panel.picker_open = None;
                                        panel.picker_focus.focus(w, cx);
                                        select(panel, value.clone(), w, cx);
                                        cx.notify();
                                    })),
                            );
                        }
                        let select = on_pick.clone();
                        div()
                            .w(px(285.).min(w.viewport_size().width - px(24.)))
                            .p_2()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .capture_key_down(cx.listener(
                                move |panel, event: &KeyDownEvent, w, cx| {
                                    let n = ids.len();
                                    match event.keystroke.key.as_str() {
                                        "up" | "down" if n > 0 => {
                                            let step = if event.keystroke.key == "up" {
                                                n - 1
                                            } else {
                                                1
                                            };
                                            panel.picker_cursor = (panel.picker_cursor + step) % n;
                                            panel.picker_scroll.scroll_to_item(panel.picker_cursor);
                                        }
                                        "enter" => {
                                            if let Some(value) = ids.get(panel.picker_cursor) {
                                                panel.picker_open = None;
                                                panel.picker_focus.focus(w, cx);
                                                select(panel, value.clone(), w, cx);
                                            }
                                        }
                                        "escape" => {
                                            panel.picker_open = None;
                                            panel.picker_focus.focus(w, cx);
                                        }
                                        _ => return,
                                    }
                                    cx.notify();
                                    cx.stop_propagation();
                                },
                            ))
                            .child(
                                Input::new(&panel.picker_search)
                                    .id(if people {
                                        "automation-person-search"
                                    } else {
                                        "automation-picker-search"
                                    })
                                    .aria_label(search_label.clone()),
                            )
                            .child(list)
                            .into_any_element()
                    })
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------
// Panel navigation and editor lifecycle
// ---------------------------------------------------------------------------

impl AutomationPanel {
    fn form_row(&self) -> gpui_kit::Div {
        let row = div().flex().gap_2().min_w_0();
        match self.layout {
            AutomationLayout::Desktop => row.items_center().flex_wrap(),
            AutomationLayout::Mobile => row.flex_col().items_stretch(),
        }
    }

    fn recipe_row(&self, size: f32) -> gpui_kit::Div {
        match self.layout {
            AutomationLayout::Desktop => self.form_row(),
            AutomationLayout::Mobile => div()
                .flex()
                .min_w_0()
                .max_w_full()
                .items_center()
                .flex_wrap()
                .gap_x_1()
                .text_size(px(size))
                .line_height(px(size * 1.65)),
        }
    }

    /// A pending save must finish before the native Back action leaves the screen.
    pub fn is_busy(&self) -> bool {
        self.wizard_saving || self.rule_busy.is_some()
    }

    /// Dismiss the uppermost surface, preserving the current rule draft.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_busy() {
            return true;
        }
        if self.picker_open.take().is_some() {
            cx.notify();
        } else if self.notification_slot.is_some() {
            self.finish_composer(cx);
        } else if self.wizard_open {
            self.close_wizard(cx);
        } else {
            self.close(cx);
        }
        true
    }

    fn request_error(&self, error: &EditError, cx: &mut Context<Self>) -> String {
        if matches!(error, EditError::SessionRejected) {
            cx.emit(AutomationSessionRejected);
        }
        failure(error)
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if !self.is_busy() {
            cx.emit(AutomationClosed);
        }
    }

    fn set_tab(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        if tab == Tab::History {
            if self.rules.is_none() {
                self.load_rules(false, w, cx);
            }
            self.load_history(false, w, cx);
        }
        cx.notify();
    }

    fn reload_latest(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.load_catalog(w, cx);
        self.load_rules(false, w, cx);
        if self.tab == Tab::History {
            self.load_history(false, w, cx);
        }
    }

    fn choose_archive_view(&mut self, archived: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.rules_archived == archived {
            return;
        }
        self.rules_archived = archived;
        self.enabled_only = false;
        self.rules = None;
        self.load_rules(false, w, cx);
        cx.notify();
    }

    fn toggle_recipe(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.recipe_open.remove(id).is_none() {
            self.recipe_open.insert(id.to_owned(), true);
        }
        cx.notify();
    }

    fn toggle_evidence(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.evidence_open.remove(id).is_none() {
            self.evidence_open.insert(id.to_owned(), true);
        }
        cx.notify();
    }

    fn toggle_run(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.run_details_open.remove(id).is_none() {
            self.run_details_open.insert(id.to_owned(), true);
        }
        cx.notify();
    }

    fn open_new_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let key = "new".to_owned();
        if !self.drafts.contains_key(&key) {
            let draft = Draft::blank(&mut self.next_slot);
            self.drafts.insert(key.clone(), draft);
        }
        self.show_draft(key, w, cx);
    }

    fn open_rule_draft(&mut self, rule: &AutomationRule, w: &mut Window, cx: &mut Context<Self>) {
        let key = rule.id.clone();
        if !self.drafts.contains_key(&key) {
            self.drafts.insert(key.clone(), Draft::from_rule(rule));
        }
        self.show_draft(key, w, cx);
    }

    fn duplicate_rule(&mut self, rule: &AutomationRule, w: &mut Window, cx: &mut Context<Self>) {
        let key = format!("duplicate-{}", rule.id);
        if self.drafts.contains_key(&key) {
            self.show_draft(key, w, cx);
            return;
        }
        let mut draft = Draft::from_rule(rule);
        draft.id = format!("custom-{}", Uuid::new_v4().simple());
        draft.expected_revision = 0;
        draft.name = format!("{} (copy)", rule.name);
        draft.enabled = false;
        self.drafts.insert(key.clone(), draft);
        self.show_draft(key, w, cx);
    }

    /// Reveal a retained draft. Every slot input is rebuilt from the draft so a
    /// discarded or re-opened editor never shows another rule's typing.
    fn show_draft(&mut self, key: String, w: &mut Window, cx: &mut Context<Self>) {
        self.wizard_open = true;
        self.latest = None;
        self.wizard_error.clear();
        self.notification_slot = None;
        self.draft_key = Some(key.clone());
        let Some(draft) = self.drafts.get(&key).cloned() else {
            return;
        };
        // Loaded rules already own slots. Reserve them before any Add command,
        // including slots in retained drafts which are currently hidden.
        self.next_slot = self.next_slot.max(
            self.drafts
                .values()
                .map(Draft::maximum_slot)
                .max()
                .unwrap_or(0),
        );
        self.name_input.update(cx, |input, cx| {
            input.set_value(draft.name.clone(), w, cx);
        });
        self.trigger_previous.update(cx, |input, cx| {
            input.set_value(
                draft.trigger.previous_value.clone().unwrap_or_default(),
                w,
                cx,
            );
        });
        self.trigger_value.update(cx, |input, cx| {
            input.set_value(draft.trigger.value.clone().unwrap_or_default(), w, cx);
        });
        self.condition_inputs.clear();
        self.action_inputs.clear();
        let mut conditions = Vec::new();
        let mut actions = Vec::new();
        for condition in &draft.conditions {
            conditions.push((
                condition.slot,
                condition.condition.value.clone().unwrap_or_default(),
            ));
        }
        for action in &draft.actions {
            actions.push((action.slot, action.action.days));
        }
        for group in &draft.groups {
            for condition in &group.conditions {
                conditions.push((
                    condition.slot,
                    condition.condition.value.clone().unwrap_or_default(),
                ));
            }
            for action in &group.actions {
                actions.push((action.slot, action.action.days));
            }
        }
        for (slot, value) in conditions {
            self.ensure_condition_input(slot, value, w, cx);
        }
        for (slot, days) in actions {
            self.ensure_days_input(slot, days, w, cx);
        }
        cx.notify();
    }

    fn close_wizard(&mut self, cx: &mut Context<Self>) {
        if self.wizard_saving {
            return;
        }
        self.notification_slot = None;
        self.picker_open = None;
        self.wizard_open = false;
        cx.notify();
    }

    fn discard_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.draft_key.clone() else {
            return;
        };
        if let Some(original) = key.strip_prefix("duplicate-")
            && let Some(rule) = self
                .rules
                .as_ref()
                .and_then(|rules| rules.iter().find(|rule| rule.id == original))
                .cloned()
        {
            self.drafts.remove(&key);
            self.duplicate_rule(&rule, w, cx);
            return;
        }
        let replacement = if let Some(rule) = self
            .rules
            .as_ref()
            .and_then(|rules| rules.iter().find(|rule| rule.id == key))
            .cloned()
        {
            Draft::from_rule(&rule)
        } else {
            let mut draft = Draft::blank(&mut self.next_slot);
            if let Some(button) = key.strip_prefix("button-") {
                draft.trigger.kind = AutomationTriggerKind::ButtonClicked;
                draft.trigger.column_id = Some(button.to_owned());
                draft.trigger_chosen = true;
            }
            draft
        };
        self.drafts.insert(key.clone(), replacement);
        self.wizard_error.clear();
        self.show_draft(key, w, cx);
        cx.notify();
    }

    fn review_latest(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active_draft().map(|draft| draft.id.clone()) else {
            return;
        };
        self.latest = None;
        self.load_catalog(w, cx);
        let (transport, board) = (self.transport.clone(), self.board);
        self.requests.push(cx.spawn_in(w, async move |panel, cx| {
            let result = transport.rules(board, false, 0).await;
            let _ = panel.update(cx, |panel, cx| {
                if !panel.wizard_open || panel.wizard_saving || panel.wizard_error.is_empty()
                    || panel.active_draft().is_none_or(|draft| draft.id != id) {
                    return;
                }
                match result {
                    Ok(rules) => {
                        if let Some(saved) = rules.into_iter().find(|rule| rule.id == id) {
                            panel.accept_rule(saved.clone());
                            panel.latest = Some(saved);
                        } else {
                            panel.wizard_error = "This automation is no longer in Board automations. Check Archived before retrying.".into();
                        }
                    }
                    Err(error) => panel.wizard_error = panel.request_error(&error, cx),
                }
                cx.notify();
            });
        }));
    }

    fn save_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.wizard_saving {
            return;
        }
        let Some(key) = self.draft_key.clone() else {
            return;
        };
        let Some(draft) = self.drafts.get(&key).cloned() else {
            return;
        };
        if !draft.trigger_chosen || draft.total_actions() == 0 {
            return;
        }
        let name = self.name_input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.wizard_error = "Enter an automation name.".to_owned();
            cx.notify();
            return;
        }
        let input = SaveAutomationRule {
            id: draft.id.clone(),
            expected_revision: draft.expected_revision,
            name,
            enabled: draft.enabled,
            definition: draft.definition(),
        };
        self.wizard_saving = true;
        self.picker_open = None;
        self.latest = None;
        self.wizard_error.clear();
        self.notification_slot = None;
        let (transport, board) = (self.transport.clone(), self.board);
        self.requests.push(cx.spawn_in(w, async move |panel, cx| {
            let result = transport.save(board, input).await;
            let _ = panel.update_in(cx, |panel, w, cx| {
                panel.wizard_saving = false;
                match result {
                    Ok(saved) => {
                        panel.accept_rule(saved);
                        panel.drafts.remove(&key);
                        panel.draft_key = None;
                        panel.wizard_open = false;
                        panel.load_rules(false, w, cx);
                    }
                    Err(error) => panel.wizard_error = panel.request_error(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if let Some(draft) = self.active_draft_mut() {
            draft.enabled = enabled;
        }
        cx.notify();
    }

    fn set_conditions_mode(&mut self, mode: AutomationConditionMode, cx: &mut Context<Self>) {
        if let Some(draft) = self.active_draft_mut() {
            draft.conditions_mode = mode;
        }
        cx.notify();
    }

    fn set_group_mode(&mut self, slot: u64, mode: AutomationConditionMode, cx: &mut Context<Self>) {
        if let Some(draft) = self.active_draft_mut()
            && let Some(group) = draft.groups.iter_mut().find(|group| group.slot == slot)
        {
            group.mode = mode;
        }
        cx.notify();
    }

    fn clear_trigger(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.active_draft_mut() {
            draft.trigger_chosen = false;
        }
        cx.notify();
    }

    fn add_condition(&mut self, group: Option<u64>, w: &mut Window, cx: &mut Context<Self>) {
        let column = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.columns.first())
            .map_or_else(String::new, |column| column.id.clone());
        let slot = self.slot();
        let condition = DraftCondition {
            slot,
            condition: AutomationCondition {
                column_id: column,
                operator: AutomationConditionOperator::Is,
                value: None,
            },
        };
        if let Some(draft) = self.active_draft_mut() {
            match group {
                Some(group) => {
                    if let Some(found) = draft.groups.iter_mut().find(|entry| entry.slot == group) {
                        found.conditions.push(condition);
                    }
                }
                None => draft.conditions.push(condition),
            }
        }
        self.ensure_condition_input(slot, String::new(), w, cx);
        cx.notify();
    }

    fn remove_condition(&mut self, slot: u64, cx: &mut Context<Self>) {
        if let Some(draft) = self.active_draft_mut() {
            draft.conditions.retain(|condition| condition.slot != slot);
            for group in &mut draft.groups {
                group.conditions.retain(|condition| condition.slot != slot);
            }
        }
        self.condition_inputs.remove(&slot);
        cx.notify();
    }

    fn add_action(
        &mut self,
        group: Option<u64>,
        action: AutomationAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let slot = self.slot();
        let days = action.days;
        let entry = DraftAction { slot, action };
        if let Some(draft) = self.active_draft_mut() {
            match group {
                Some(group) => {
                    if let Some(found) = draft.groups.iter_mut().find(|edge| edge.slot == group) {
                        found.actions.push(entry);
                    }
                }
                None => draft.actions.push(entry),
            }
        }
        self.ensure_days_input(slot, days, w, cx);
        cx.notify();
    }

    fn remove_action(&mut self, slot: u64, cx: &mut Context<Self>) {
        if let Some(draft) = self.active_draft_mut() {
            draft.actions.retain(|action| action.slot != slot);
            for group in &mut draft.groups {
                group.actions.retain(|action| action.slot != slot);
            }
        }
        self.action_inputs.remove(&slot);
        cx.notify();
    }

    fn move_action_up(&mut self, slot: u64, cx: &mut Context<Self>) {
        if let Some(draft) = self.active_draft_mut() {
            if let Some(index) = draft.actions.iter().position(|action| action.slot == slot) {
                if index > 0 {
                    draft.actions.swap(index - 1, index);
                }
            } else {
                for group in &mut draft.groups {
                    if let Some(index) = group.actions.iter().position(|action| action.slot == slot)
                    {
                        if index > 0 {
                            group.actions.swap(index - 1, index);
                        }
                        break;
                    }
                }
            }
        }
        cx.notify();
    }

    fn remove_person(&mut self, slot: u64, person: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.active_draft_mut()
            && let Some(action) = draft.action_mut(slot)
        {
            action.action.person_ids.retain(|id| id != person);
        }
        cx.notify();
    }

    fn add_group(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let column = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.columns.first())
            .map_or_else(String::new, |column| column.id.clone());
        let group_slot = self.slot();
        let condition_slot = self.slot();
        let condition = DraftCondition {
            slot: condition_slot,
            condition: AutomationCondition {
                column_id: column,
                operator: AutomationConditionOperator::Is,
                value: None,
            },
        };
        if let Some(draft) = self.active_draft_mut() {
            draft.groups.push(DraftGroup {
                slot: group_slot,
                mode: AutomationConditionMode::All,
                conditions: vec![condition],
                actions: Vec::new(),
            });
        }
        self.ensure_condition_input(condition_slot, String::new(), w, cx);
        cx.notify();
    }

    fn remove_group(&mut self, slot: u64, cx: &mut Context<Self>) {
        if let Some(draft) = self.active_draft_mut() {
            draft.groups.retain(|group| group.slot != slot);
        }
        cx.notify();
    }

    fn move_group_up(&mut self, slot: u64, cx: &mut Context<Self>) {
        if let Some(draft) = self.active_draft_mut()
            && let Some(index) = draft.groups.iter().position(|group| group.slot == slot)
            && index > 0
        {
            draft.groups.swap(index - 1, index);
        }
        cx.notify();
    }

    fn finish_composer(&mut self, cx: &mut Context<Self>) {
        self.notification_slot = None;
        cx.notify();
    }

    fn ensure_condition_input(
        &mut self,
        slot: u64,
        value: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.condition_inputs.contains_key(&slot) {
            return;
        }
        let input = cx.new(|cx| InputState::new(w, cx).default_value(value));
        let events = cx.subscribe_in(&input, w, move |panel: &mut Self, _, event, _, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(value) = panel
                    .condition_inputs
                    .get(&slot)
                    .map(|input| input.read(cx).value().to_string())
                && let Some(draft) = panel.active_draft_mut()
                && let Some(condition) = draft.condition_mut(slot)
            {
                condition.condition.value = value_choice(&value);
                cx.notify();
            }
        });
        self.condition_inputs.insert(slot, input);
        self._subscriptions.push(events);
    }
}

fn control_size(layout: AutomationLayout) -> Size {
    match layout {
        AutomationLayout::Desktop => Size::Small,
        AutomationLayout::Mobile => Size::Large,
    }
}

// ---------------------------------------------------------------------------
// Rendering: the panel and the Manage tab
// ---------------------------------------------------------------------------

impl Render for AutomationPanel {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.persist_drafts(_w, cx);
        let overlay = div()
            .id("automation-panel-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .when(self.layout == AutomationLayout::Desktop, |layer| {
                layer.p_6()
            })
            .bg(gpui_kit::black().opacity(0.4))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|panel, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" {
                    panel.dismiss(cx);
                    panel.focus_first(w, cx);
                    cx.stop_propagation();
                }
            }));
        let mut panel = div()
            .id("automation-panel")
            .test_support()
            .size_full()
            .max_w_full()
            .max_h_full()
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .overflow_hidden();
        let desktop = self.layout == AutomationLayout::Desktop;
        let wide = desktop && _w.viewport_size().width >= px(820.);
        let size = self.manage_size();
        let manage = match &self.rules {
            Some(rules) if !self.rules_archived => format!(
                "Manage / {}{}",
                rules.len(),
                if self.rules_has_more { "+" } else { "" }
            ),
            _ => "Manage".into(),
        };
        let modes = div()
            .flex()
            .items_center()
            .when(self.owner, |row| {
                row.child(
                    Button::new("automation-tab-create")
                        .with_size(size)
                        .when(wide, |b| b.w(px(136.)).h(px(40.)))
                        .label("Create")
                        .on_click(cx.listener(|panel, _, w, cx| panel.open_new_draft(w, cx))),
                )
            })
            .child(
                Button::new("automation-tab-manage")
                    .with_size(size)
                    .when(wide, |b| b.w(px(136.)).h(px(40.)))
                    .primary()
                    .label(manage)
                    .on_click(cx.listener(|panel, _, w, cx| {
                        panel.set_tab(Tab::Manage, w, cx);
                        panel.choose_archive_view(false, w, cx);
                    })),
            );
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .when(wide, |header| header.px_6().py_6())
            .bg(cx.theme().background)
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .when(!wide, |row| row.flex_col().items_start())
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("Automations"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .max_w_full()
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.board_name.clone()),
                    ),
            );
        let close = Button::new("close-automation-panel")
            .ghost()
            .with_size(size)
            .icon(IconName::Close)
            .accessibility_label("Close automations")
            .tooltip("Close")
            .on_click(cx.listener(|panel, _, _, cx| panel.close(cx)));
        if wide {
            header = header
                .child(modes)
                .child(div().flex_1().flex().justify_end().child(close));
            panel = panel.child(header);
        } else {
            panel = panel
                .child(header.child(close))
                .child(div().px_4().pb_2().child(modes));
        }
        let mut heading = self.form_row().justify_between().child(
            div()
                .text_size(px(if wide { 24. } else { 18. }))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child("Manage your board automations"),
        );
        if self.owner {
            heading = heading.child(
                Button::new("create-automation")
                    .primary()
                    .with_size(size)
                    .label("Create automation")
                    .on_click(cx.listener(|panel, _, w, cx| panel.open_new_draft(w, cx))),
            );
        }
        let mut tabs = div().flex().items_center().flex_wrap().gap_1();
        for (id, label, tab, archived) in [
            ("rules-current", "Automations", Tab::Manage, false),
            ("automation-tab-history", "Run history", Tab::History, false),
            ("rules-archived", "Archived", Tab::Manage, true),
        ] {
            let selected =
                self.tab == tab && (tab == Tab::History || self.rules_archived == archived);
            tabs = tabs.child(
                div()
                    .border_b_2()
                    .border_color(if selected {
                        cx.theme().primary
                    } else {
                        cx.theme().border
                    })
                    .child(
                        Button::new(id)
                            .ghost()
                            .with_size(size)
                            .label(label)
                            .on_click(cx.listener(move |panel, _, w, cx| {
                                panel.set_tab(tab, w, cx);
                                if tab == Tab::Manage {
                                    panel.choose_archive_view(archived, w, cx);
                                }
                            })),
                    ),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_3()
                .border_t_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().muted)
                .px_4()
                .pt_3()
                .when(wide, |bar| bar.px(px(64.)).pt(px(32.)).gap_4())
                .when(wide, |bar| bar.child(heading))
                .child(tabs),
        );
        panel = panel.children(self.draft_notice(cx));
        if self.storage.as_ref().is_some_and(|s| s.loading) {
            return overlay.child(panel.child("Loading saved automation drafts…"));
        }
        panel = panel.child(match self.tab {
            Tab::Manage => self.render_manage(_w, cx),
            Tab::History => self.render_history(_w, cx),
        });
        let mut root = overlay.child(panel);
        if self.wizard_open {
            root = root.child(self.render_wizard(_w, cx));
        }
        root
    }
}

impl AutomationPanel {
    fn automation_manage_signature(&self, window: &Window, cx: &App) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.layout == AutomationLayout::Desktop).hash(&mut h);
        self.search_query.hash(&mut h);
        self.rules_archived.hash(&mut h);
        self.enabled_only.hash(&mut h);
        self.compact.hash(&mut h);
        self.owner.hash(&mut h);
        self.rules_loading.hash(&mut h);
        self.rules_has_more.hash(&mut h);
        self.rules_error.hash(&mut h);
        self.catalog_error.hash(&mut h);
        self.catalog.is_none().hash(&mut h);
        self.rule_busy.hash(&mut h);
        self.rules_generation.hash(&mut h);
        f32::from(window.viewport_size().width)
            .to_bits()
            .hash(&mut h);
        if let Some(rules) = self.rules.as_ref() {
            rules.len().hash(&mut h);
            for rule in rules {
                rule.id.hash(&mut h);
                rule.revision.hash(&mut h);
                rule.enabled.hash(&mut h);
                rule.archived.hash(&mut h);
                rule.name.hash(&mut h);
                rule.trigger.hash(&mut h);
                rule.conditions.len().hash(&mut h);
                rule.actions.len().hash(&mut h);
                disposition_phrase(rule.disposition).hash(&mut h);
                rule.dependency_issue.hash(&mut h);
                rule.canonical_rule_id.hash(&mut h);
                rule.decision.hash(&mut h);
                rule.source_recipes.len().hash(&mut h);
                rule.evidence.len().hash(&mut h);
                rule.definition
                    .as_ref()
                    .map_or(0, |definition| definition.action_groups.len())
                    .hash(&mut h);
                self.recipe_open
                    .get(&rule.id)
                    .copied()
                    .unwrap_or(false)
                    .hash(&mut h);
                self.evidence_open
                    .get(&rule.id)
                    .copied()
                    .unwrap_or(false)
                    .hash(&mut h);
                if let Some(resolution) = self.resolutions.get(&rule.id) {
                    resolution.error.hash(&mut h);
                    resolution.decision.read(cx).value().len().hash(&mut h);
                    resolution.column.hash(&mut h);
                    resolution.assignee.hash(&mut h);
                } else {
                    0u8.hash(&mut h);
                }
            }
        } else {
            0usize.hash(&mut h);
        }
        h.finish()
    }

    fn automation_history_signature(&self, window: &Window) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.layout == AutomationLayout::Desktop).hash(&mut h);
        self.history_rule.hash(&mut h);
        self.history_loading.hash(&mut h);
        self.history_has_more.hash(&mut h);
        self.history_error.hash(&mut h);
        self.history_generation.hash(&mut h);
        self.catalog.is_some().hash(&mut h);
        f32::from(window.viewport_size().width)
            .to_bits()
            .hash(&mut h);
        self.history.len().hash(&mut h);
        for run in &self.history {
            run.id.hash(&mut h);
            run.rule_name.hash(&mut h);
            run.rule_revision.hash(&mut h);
            outcome_phrase(run.outcome).hash(&mut h);
            run.item_id.hash(&mut h);
            run.item_revision.hash(&mut h);
            run.actor_id.hash(&mut h);
            run.created_at.hash(&mut h);
            run.trigger_snapshot.hash(&mut h);
            run.action_snapshot.hash(&mut h);
            self.run_details_open
                .get(&run.id)
                .copied()
                .unwrap_or(false)
                .hash(&mut h);
        }
        h.finish()
    }

    fn visible_rules(&self) -> impl Iterator<Item = usize> + '_ {
        let needle = self.search_query.trim().to_lowercase();
        self.rules
            .iter()
            .flatten()
            .enumerate()
            .filter_map(move |(index, rule)| {
                ((!self.enabled_only || rule.enabled)
                    && (needle.is_empty()
                        || format!("{} {}", rule.name, rule_sentence(rule))
                            .to_lowercase()
                            .contains(&needle)))
                .then_some(index)
            })
    }

    fn render_manage(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut body = div()
            .id("automation-manage")
            .test_support()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_hidden();
        let mut rows = vec![AutomationManageRow::Header];
        rows.extend(self.visible_rules().map(AutomationManageRow::Rule));
        if self.rules_has_more {
            rows.push(AutomationManageRow::LoadMore);
        }
        let signature = self.automation_manage_signature(window, cx);
        let cache = self.rules_row_heights.clone();
        cache
            .borrow_mut()
            .retain(|(cached, _), _| *cached == signature);
        let heights: Vec<f32> = rows
            .iter()
            .map(|row| {
                cache
                    .borrow()
                    .get(&(signature, row.code()))
                    .copied()
                    .unwrap_or_else(|| row.fallback())
                    + if self.compact { 6. } else { 18. }
            })
            .collect();
        let sizes: Rc<Vec<gpui_kit::Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let rows = Rc::new(rows);
        let cache_in = cache.clone();
        let list = v_virtual_list(
            cx.entity(),
            "automation-manage-list",
            sizes,
            move |this, visible_range, _window, cx| {
                visible_range
                    .filter_map(|index| {
                        let row = *rows.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content: AnyElement = match row {
                            AutomationManageRow::Header => this.render_manage_header(cx),
                            AutomationManageRow::Rule(index) => {
                                let rule = this.rules.as_ref()?.get(index)?;
                                this.render_rule(rule, cx)
                            }
                            AutomationManageRow::LoadMore => Button::new("load-more-automations")
                                .with_size(control_size(this.layout))
                                .label("Load more automations")
                                .disabled(this.rules_loading)
                                .on_click(
                                    cx.listener(|panel, _, w, cx| panel.load_rules(true, w, cx)),
                                )
                                .into_any_element(),
                        };
                        let key = (signature, row.code());
                        let weak = cx.weak_entity();
                        let cache = cache_in.clone();
                        let content =
                            div()
                                .w_full()
                                .child(content)
                                .on_prepaint(move |bounds, _, cx| {
                                    let measured = f32::from(bounds.size.height);
                                    let changed = {
                                        let mut map = cache.borrow_mut();
                                        match map.get(&key) {
                                            Some(old) if (*old - measured).abs() <= 0.5 => false,
                                            _ => {
                                                map.insert(key, measured);
                                                true
                                            }
                                        }
                                    };
                                    if changed {
                                        let _ = weak.update(cx, |_, cx| cx.notify());
                                    }
                                });
                        Some(div().w_full().h(height).child(content).into_any_element())
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.rules_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full()
        .p_4()
        .bg(cx.theme().muted)
        .when(
            self.layout == AutomationLayout::Desktop && window.viewport_size().width >= px(820.),
            |list| list.px(px(64.)).pt(px(26.)).pb(px(48.)),
        );
        body = body.child(div().flex().flex_col().flex_1().min_h_0().child(list));
        body.into_any_element()
    }

    fn plugin_summary(catalog: &AutomationCatalog, cx: &App) -> impl IntoElement + use<> {
        let mut plugins = std::collections::BTreeMap::new();
        for block in &catalog.automations {
            let counts = plugins
                .entry(block.plugin_id.clone())
                .or_insert([0usize; 3]);
            counts[0] += usize::from(block.trigger.is_some());
            counts[1] += usize::from(block.condition.is_some());
            counts[2] += usize::from(block.action.is_some());
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(
                plugins
                    .into_iter()
                    .map(|(id, [triggers, conditions, actions])| {
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .text_sm()
                            .child(div().text_color(cx.theme().primary).child(id))
                            .child(format!(
                                "Triggers {triggers} · Conditions {conditions} · Actions {actions}"
                            ))
                    }),
            )
    }

    fn manage_size(&self) -> Size {
        match self.layout {
            AutomationLayout::Desktop => Size::Medium,
            AutomationLayout::Mobile => Size::Large,
        }
    }

    fn render_manage_header(&self, cx: &Context<Self>) -> AnyElement {
        let size = self.manage_size();
        let mut body = div().flex().flex_col().gap_3();
        let tools = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                div().w(px(300.)).max_w_full().child(
                    Input::new(&self.search)
                        .id("automation-search")
                        .prefix(IconName::Search)
                        .with_size(size),
                ),
            )
            .when(!self.rules_archived, |row| {
                row.child(
                    Button::new("automation-enabled-only")
                        .ghost()
                        .with_size(size)
                        .icon(IconName::ListFilter)
                        .when(self.enabled_only, |button| button.primary())
                        .label(if self.enabled_only {
                            "Enabled only"
                        } else {
                            "Filter"
                        })
                        .tooltip("Show enabled automations only")
                        .on_click(cx.listener(|panel, _, _, cx| {
                            panel.enabled_only = !panel.enabled_only;
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("reload-automation-rules")
                    .ghost()
                    .with_size(size)
                    .icon(IconName::RefreshCw)
                    .accessibility_label("Refresh")
                    .tooltip("Refresh automations")
                    .disabled(self.rules_loading || self.rule_busy.is_some())
                    .on_click(cx.listener(|panel, _, w, cx| panel.reload_latest(w, cx))),
            )
            .child(
                Button::new("automation-compact")
                    .with_size(size)
                    .icon(IconName::Rows3)
                    .when(self.compact, |button| button.primary())
                    .accessibility_label("Compact view")
                    .tooltip(if self.compact {
                        "Show full cards"
                    } else {
                        "Compact view"
                    })
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.compact = !panel.compact;
                        cx.notify();
                    })),
            );
        body = body.child(tools);
        if !self.owner {
            body = body
                .child("Rules are read-only for this account. An Owner can change configuration.");
        }
        if !self.rules_error.is_empty() {
            body = body.child(
                div()
                    .id("automation-rule-error")
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().danger)
                    .p_2()
                    .child(self.rules_error.clone())
                    .child(
                        Button::new("reload-latest")
                            .with_size(control_size(self.layout))
                            .label("Reload latest")
                            .on_click(cx.listener(|panel, _, w, cx| panel.reload_latest(w, cx))),
                    ),
            );
        }
        if self.catalog.is_none() && !self.catalog_error.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.catalog_error.clone())
                    .child(
                        Button::new("retry-automation-catalog")
                            .with_size(control_size(self.layout))
                            .label("Retry loading choices")
                            .on_click(cx.listener(|panel, _, w, cx| panel.load_catalog(w, cx))),
                    ),
            );
        }
        if self.rules_loading {
            body = body.child("Loading rules…");
        }
        let no_matches = self.visible_rules().next().is_none();
        if !self.rules_loading
            && self.rules_error.is_empty()
            && self.rules.as_ref().is_some_and(Vec::is_empty)
        {
            let (title, hint) = if self.rules_archived {
                (
                    "No archived automations",
                    "Rules you archive will appear here for later recovery.",
                )
            } else if self.owner {
                (
                    "Create your first automation",
                    "Choose a trigger, add optional conditions and select what happens next.",
                )
            } else {
                (
                    "No automations yet",
                    "An owner can create rules for this board.",
                )
            };
            body = body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .py(px(48.))
                    .px_4()
                    .bg(cx.theme().background)
                    .rounded_xl()
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_center()
                    .child(
                        gpui_kit::component::Icon::new(IconName::Zap)
                            .with_size(px(30.))
                            .text_color(cx.theme().primary),
                    )
                    .child(
                        div()
                            .text_xl()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(hint),
                    )
                    .when(self.owner && !self.rules_archived, |empty| {
                        let Some(catalog) =
                            self.catalog.as_ref().filter(|c| !c.automations.is_empty())
                        else {
                            return empty;
                        };
                        empty.child(
                            div()
                                .mt_3()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .pt_3()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child("Available in the builder")
                                .child(Self::plugin_summary(catalog, cx)),
                        )
                    }),
            );
        }
        if !self.rules_loading
            && self.rules_error.is_empty()
            && self.rules.as_ref().is_some_and(|rules| !rules.is_empty())
            && no_matches
        {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("No matching automations.")
                    .child(
                        Button::new("clear-automation-search")
                            .with_size(control_size(self.layout))
                            .label("Clear filters")
                            .on_click(cx.listener(|panel, _, w, cx| {
                                panel
                                    .search
                                    .update(cx, |input, cx| input.set_value("", w, cx));
                                panel.search_query.clear();
                                panel.enabled_only = false;
                                cx.notify();
                            })),
                    ),
            );
        }
        body.into_any_element()
    }

    fn prepare_resolution(
        &mut self,
        rule: &AutomationRule,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.owner
            || rule.disposition != RuleDisposition::ReviewRequired
            || self.resolutions.contains_key(&rule.id)
        {
            return;
        }
        let decision = cx.new(|cx| {
            TextareaState::new(w, cx)
                .rows(3)
                .placeholder("Record the intended trigger and why it was chosen")
        });
        let changes = cx.subscribe(&decision, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let (column, assignee, text) = self
            .storage
            .as_ref()
            .and_then(|s| s.decisions.get(&rule.id))
            .cloned()
            .unwrap_or_else(|| {
                (
                    rule.product_column_id.clone().unwrap_or_default(),
                    rule.assignee_ids.first().cloned().unwrap_or_default(),
                    String::new(),
                )
            });
        decision.update(cx, |input, cx| input.set_value(text, w, cx));
        self.resolutions.insert(
            rule.id.clone(),
            ResolutionDraft {
                column,
                assignee,
                decision,
                error: String::new(),
                _changes: changes,
            },
        );
    }

    fn resolve_rule(&mut self, id: &str, revision: i64, w: &mut Window, cx: &mut Context<Self>) {
        if !self.owner || self.rule_busy.is_some() || self.rules_loading {
            return;
        }
        let Some(draft) = self.resolutions.get_mut(id) else {
            return;
        };
        let input = ResolveAutomationRule {
            id: id.to_owned(),
            expected_revision: revision,
            product_column_id: draft.column.clone(),
            assignee_id: draft.assignee.clone(),
            decision: draft.decision.read(cx).value().trim().to_owned(),
        };
        draft.error.clear();
        let id = id.to_owned();
        self.rule_busy = Some(id.clone());
        let (transport, board) = (self.transport.clone(), self.board);
        self.requests.push(cx.spawn_in(w, async move |panel, cx| {
            let result = transport.resolve(board, input).await;
            let _ = panel.update(cx, |panel, cx| {
                panel.rule_busy = None;
                match result {
                    Ok(rule) => {
                        panel.resolutions.remove(&id);
                        if let Some(storage)=&mut panel.storage {storage.decisions.remove(&id);}
                        panel.accept_rule(rule);
                    }
                    Err(error) => {
                        let message = panel.request_error(&error, cx);
                        if let Some(draft) = panel.resolutions.get_mut(&id) {
                            draft.error = format!("{message} Your decision is retained. Reload rules before retrying a conflicting revision.");
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn render_resolution(&self, rule: &AutomationRule, cx: &mut Context<Self>) -> AnyElement {
        let mut form = div().flex().flex_col().gap_2().p_2().rounded_md().bg(cx.theme().muted)
            .child("Owner decision required")
            .child(div().text_sm().child("The source trigger is unresolved. Choose the intended product column and record the decision before this rule can run."));
        let (true, Some(draft), Some(catalog)) = (
            self.owner,
            self.resolutions.get(&rule.id),
            self.catalog.as_ref(),
        ) else {
            return form.into_any_element();
        };
        let disabled = self.rule_busy.is_some() || self.rules_loading || rule.archived;
        let products: Vec<_> = catalog
            .columns
            .iter()
            .filter(|column| {
                column.kind == "product"
                    || column.kind == "status"
                        && column.choices.iter().any(|choice| {
                            choice.value == "3" || choice.name.eq_ignore_ascii_case("Required")
                        })
            })
            .map(|column| (column.id.clone(), column.name.clone()))
            .collect();
        let people: Vec<_> = catalog
            .people
            .iter()
            .filter(|person| person.can_assign && !person.team)
            .map(|person| (person.id.clone(), person.name.clone()))
            .collect();
        let mut complete = true;
        for (field, title, placeholder, selected, mut choices) in [
            (
                "product",
                "Product column",
                "Select a product column",
                &draft.column,
                products,
            ),
            (
                "assignee",
                "Add assignee",
                "Select an assignee",
                &draft.assignee,
                people,
            ),
        ] {
            let name = choices
                .iter()
                .find(|(id, _)| id == selected)
                .map(|(_, name)| name.clone());
            complete &= name.is_some();
            let label = name.unwrap_or_else(|| placeholder.to_owned());
            let key = ui_key(format!("resolution-{field}-{}", rule.id));
            let control = if disabled {
                Button::new(key)
                    .with_size(control_size(self.layout))
                    .label(label)
                    .disabled(true)
                    .into_any_element()
            } else {
                let id = rule.id.clone();
                choices.insert(0, (String::new(), placeholder.to_owned()));
                self.picker(
                    cx,
                    key,
                    label,
                    choices,
                    Rc::new(move |panel, value, _, cx| {
                        if let Some(draft) = panel.resolutions.get_mut(&id) {
                            if field == "product" {
                                draft.column = value;
                            } else {
                                draft.assignee = value;
                            }
                            cx.notify();
                        }
                    }),
                )
            };
            form = form.child(self.form_row().child(title).child(control));
        }
        let text = draft.decision.read(cx).value();
        let too_long = text.encode_utf16().count() > 2000;
        form.child("Decision")
            .child(Textarea::new(&draft.decision).accessibility_id(format!("resolution-decision-{}", rule.id)).aria_label("Decision").disabled(disabled))
            .when(too_long, |form| form.child("Use at most 2,000 characters."))
            .child(div().text_sm().child("Trigger: selected product changes to Required. Saving the decision leaves the rule disabled for review. Existing items are not reprocessed."))
            .child(Button::new(ui_key(format!("resolution-save-{}", rule.id)))
                .with_size(control_size(self.layout))
                .label(if self.rule_busy.as_ref() == Some(&rule.id) { "Saving decision…" } else { "Save rule decision" })
                .disabled(disabled || !complete || text.trim().is_empty() || too_long)
                .on_click(cx.listener({
                    let id = rule.id.clone();
                    let revision = rule.revision;
                    move |panel, _, w, cx| panel.resolve_rule(&id, revision, w, cx)
                })))
            .when(!draft.error.is_empty(), |form| form.child(div().text_color(cx.theme().danger).child(draft.error.clone())))
            .into_any_element()
    }

    fn render_rule(&self, rule: &AutomationRule, cx: &mut Context<Self>) -> AnyElement {
        let ready = rule.disposition == RuleDisposition::Ready
            && rule.definition.is_some()
            && !rule.archived;
        let editable = self.owner && ready;
        let busy = self.rule_busy.as_deref() == Some(rule.id.as_str());
        let expanded = self.recipe_open.get(&rule.id).copied().unwrap_or(false);
        let mut title = div().flex().flex_col().gap_1().min_w_0().flex_1();
        let sentence = rule_sentence(rule);
        title = title.when(!rule.enabled, |t| t.text_color(cx.theme().muted_foreground));
        if editable {
            title = title.child(
                div()
                    .id(ui_key(format!("automation-sentence-{}", rule.id)))
                    .test_support()
                    .role(gpui_kit::Role::Button)
                    .aria_label(sentence.clone())
                    .cursor_pointer()
                    .w_full()
                    .min_w_0()
                    .text_size(px(if self.compact { 15. } else { 19. }))
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .line_height(px(30.))
                    .child(sentence)
                    .on_click(cx.listener({
                        let rule = rule.clone();
                        move |panel, _, w, cx| panel.open_rule_draft(&rule, w, cx)
                    })),
            );
        } else {
            title = title.child(
                div()
                    .text_size(px(if self.compact { 15. } else { 19. }))
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .line_height(px(30.))
                    .child(sentence),
            );
        }

        if let Some(issue) = &rule.dependency_issue {
            title = title.child(div().text_sm().rounded_md().p_2().bg(cx.theme().muted).child(
                format!("{issue} Review the referenced columns or groups, then enable the rule when it is ready.")
            ));
        }
        if !self.compact || expanded {
            title = title.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(rule.name.clone())
                    .child("·")
                    .child(format!("Revision {}", rule.revision))
                    .when(rule.disposition != RuleDisposition::Ready, |row| {
                        row.child(disposition_phrase(rule.disposition))
                    })
                    .when(busy, |row| row.child("Saving…")),
            );
        }
        let mut card = div()
            .id(ui_key(format!("automation-rule-{}", rule.id)))
            .flex_shrink_0()
            .bg(cx.theme().background)
            .flex()
            .flex_col()
            .gap_2()
            .rounded_xl()
            .border_1()
            .border_color(cx.theme().border)
            .p_3()
            .when(
                !self.compact && self.layout == AutomationLayout::Desktop,
                |card| card.px(px(30.)).py(px(26.)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(title)
                    .child(
                        gpui_kit::component::switch::Switch::new(ui_key(format!(
                            "automation-toggle-{}",
                            rule.id
                        )))
                        .checked(rule.enabled)
                        .accessibility_label(format!("Enable {}", rule.name))
                        .disabled(!editable || self.rule_busy.is_some() || self.rules_loading)
                        .on_change(cx.listener({
                            let rule = rule.clone();
                            move |panel, _, w, cx| panel.toggle_rule(rule.clone(), w, cx)
                        })),
                    )
                    .child(
                        Button::new(ui_key(format!("automation-details-{}", rule.id)))
                            .ghost()
                            .with_size(control_size(self.layout))
                            .selected(expanded)
                            .icon(IconName::Ellipsis)
                            .accessibility_label("Recipe details and actions")
                            .tooltip("Recipe details and actions")
                            .on_click(cx.listener({
                                let id = rule.id.clone();
                                move |panel, _, _, cx| panel.toggle_recipe(&id, cx)
                            })),
                    ),
            );
        if expanded {
            let mut details = div()
                .flex()
                .flex_col()
                .gap_1()
                .text_sm()
                .child(format!("When: {}", rule.trigger))
                .when(!rule.conditions.is_empty(), |row| {
                    row.child(format!("If: {}", rule.conditions.join(" and ")))
                })
                .child(format!("Then: {}", rule.actions.join(", then ")));
            if let Some(definition) = &rule.definition
                && !definition.action_groups.is_empty()
            {
                details = details.child(format!(
                    "{} conditional action groups. Conditions use the trigger's item values. Every matching group runs in the listed order after the common actions.",
                    definition.action_groups.len()
                ));
            }
            card = card.child(details);
        }
        if let Some(canonical) = &rule.canonical_rule_id {
            let name = self
                .rules
                .as_ref()
                .and_then(|rules| rules.iter().find(|r| &r.id == canonical))
                .map_or(canonical, |r| &r.name);
            card = card.child(div().text_sm().child(format!("Canonical rule: {name}")));
        }
        if rule.disposition == RuleDisposition::ReviewRequired {
            card = card.child(self.render_resolution(rule, cx));
        }
        if !expanded {
            return card.into_any_element();
        }
        let mut footer = self.form_row();
        if editable {
            footer = footer.child(
                Button::new(ui_key(format!("automation-edit-{}", rule.id)))
                    .with_size(control_size(self.layout))
                    .label("Edit automation")
                    .on_click(cx.listener({
                        let rule = rule.clone();
                        move |panel, _, w, cx| panel.open_rule_draft(&rule, w, cx)
                    })),
            );
        }
        if self.owner && rule.definition.is_some() && rule.disposition == RuleDisposition::Ready {
            footer = footer.child(
                Button::new(ui_key(format!("automation-duplicate-{}", rule.id)))
                    .with_size(control_size(self.layout))
                    .label("Duplicate")
                    .on_click(cx.listener({
                        let rule = rule.clone();
                        move |panel, _, w, cx| panel.duplicate_rule(&rule, w, cx)
                    })),
            );
        }
        if self.owner {
            footer = footer.child(
                Button::new(ui_key(format!("automation-archive-{}", rule.id)))
                    .with_size(control_size(self.layout))
                    .label(if rule.archived { "Restore" } else { "Archive" })
                    .disabled(self.rule_busy.is_some() || self.rules_loading)
                    .on_click(cx.listener({
                        let rule = rule.clone();
                        move |panel, _, w, cx| panel.set_archived(rule.clone(), w, cx)
                    })),
            );
        }
        let evidence = self.evidence_open.contains_key(&rule.id);
        footer = footer.child(
            Button::new(ui_key(format!("automation-evidence-{}", rule.id)))
                .with_size(control_size(self.layout))
                .label(if evidence {
                    "Hide evidence"
                } else {
                    "Source and decision evidence"
                })
                .on_click(cx.listener({
                    let id = rule.id.clone();
                    move |panel, _, _, cx| panel.toggle_evidence(&id, cx)
                })),
        );
        footer = footer.child(
            Button::new(ui_key(format!("automation-history-{}", rule.id)))
                .with_size(control_size(self.layout))
                .label("View runs")
                .on_click(cx.listener({
                    let id = rule.id.clone();
                    move |panel, _, w, cx| panel.open_history(Some(id.clone()), w, cx)
                })),
        );
        card.child(footer)
            .when(evidence, |card| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_sm()
                        .when(!rule.decision.is_empty(), |row| {
                            row.child(rule.decision.clone())
                        })
                        .when(!rule.source_recipes.is_empty(), |row| {
                            row.child(format!(
                                "Source recipes: {}",
                                rule.source_recipes.join(", ")
                            ))
                        })
                        .children(rule.evidence.clone())
                        .child(div().text_xs().child(format!("Rule ID: {}", rule.id))),
                )
            })
            .into_any_element()
    }
}

impl AutomationPanel {
    fn render_history(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut body = div()
            .id("automation-history")
            .test_support()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_hidden();
        let rules = self.rules.clone().unwrap_or_default();
        let current = self
            .history_rule
            .as_ref()
            .and_then(|id| rules.iter().find(|rule| &rule.id == id))
            .map_or_else(|| "All rules".to_owned(), |rule| rule.name.clone());
        let weak = cx.weak_entity();
        let rules_for_menu = rules.clone();
        body = body.child(
            self.form_row()
                .child(
                    Button::new("history-rule-filter")
                        .max_w_full()
                        .with_size(control_size(self.layout))
                        .label(current)
                        .dropdown_menu(move |mut menu, _, _| {
                            let weak_all = weak.clone();
                            menu = menu.item(PopupMenuItem::new("All rules").on_click(
                                move |_, w, cx| {
                                    let _ = weak_all.update(cx, |panel, cx| {
                                        panel.choose_history_rule(None, w, cx)
                                    });
                                },
                            ));
                            for rule in &rules_for_menu {
                                let id = rule.id.clone();
                                let weak_rule = weak.clone();
                                menu = menu.item(PopupMenuItem::new(rule.name.clone()).on_click(
                                    move |_, w, cx| {
                                        let _ = weak_rule.update(cx, |panel, cx| {
                                            panel.choose_history_rule(Some(id.clone()), w, cx)
                                        });
                                    },
                                ));
                            }
                            menu
                        }),
                )
                .child(
                    Button::new("reload-automation-history")
                        .with_size(control_size(self.layout))
                        .label("Reload history")
                        .disabled(self.history_loading)
                        .on_click(cx.listener(|panel, _, w, cx| panel.load_history(false, w, cx))),
                ),
        );
        if !self.history_error.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().danger)
                    .p_2()
                    .child(self.history_error.clone())
                    .child(
                        Button::new("reload-history-latest")
                            .with_size(control_size(self.layout))
                            .label("Reload latest")
                            .on_click(
                                cx.listener(|panel, _, w, cx| panel.load_history(false, w, cx)),
                            ),
                    ),
            );
        }
        if self.history_loading {
            body = body.child("Loading run history…");
        }
        if !self.history_loading && self.history.is_empty() && self.history_error.is_empty() {
            body = body.child(div().text_lg().child(if self.history_rule.is_some() {
                "No runs for this rule yet"
            } else {
                "No automation runs yet"
            }));
            if self.history_rule.is_some() {
                body = body.child(
                    Button::new("automation-show-all-rules")
                        .with_size(control_size(self.layout))
                        .label("Show all rules")
                        .on_click(
                            cx.listener(|panel, _, w, cx| panel.choose_history_rule(None, w, cx)),
                        ),
                );
            }
        }
        let mut rows: Vec<AutomationHistoryRow> = (0..self.history.len())
            .map(AutomationHistoryRow::Run)
            .collect();
        if self.history_has_more {
            rows.push(AutomationHistoryRow::LoadMore);
        }
        let signature = self.automation_history_signature(window);
        let cache = self.history_row_heights.clone();
        cache
            .borrow_mut()
            .retain(|(cached, _), _| *cached == signature);
        let heights: Vec<f32> = rows
            .iter()
            .map(|row| {
                cache
                    .borrow()
                    .get(&(signature, row.code()))
                    .copied()
                    .unwrap_or_else(|| row.fallback())
                    + 8.
            })
            .collect();
        let sizes: Rc<Vec<gpui_kit::Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let rows = Rc::new(rows);
        let cache_in = cache.clone();
        let list = v_virtual_list(
            cx.entity(),
            "automation-history-list",
            sizes,
            move |this, visible_range, _window, cx| {
                visible_range
                    .filter_map(|index| {
                        let row = *rows.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content: AnyElement = match row {
                            AutomationHistoryRow::Run(index) => {
                                let run = this.history.get(index)?;
                                this.render_run(run, cx)
                            }
                            AutomationHistoryRow::LoadMore => Button::new("load-more-history")
                                .with_size(control_size(this.layout))
                                .label("Load more runs")
                                .disabled(this.history_loading)
                                .on_click(
                                    cx.listener(|panel, _, w, cx| panel.load_history(true, w, cx)),
                                )
                                .into_any_element(),
                        };
                        let key = (signature, row.code());
                        let weak = cx.weak_entity();
                        let cache = cache_in.clone();
                        let content =
                            div()
                                .w_full()
                                .child(content)
                                .on_prepaint(move |bounds, _, cx| {
                                    let measured = f32::from(bounds.size.height);
                                    let changed = {
                                        let mut map = cache.borrow_mut();
                                        match map.get(&key) {
                                            Some(old) if (*old - measured).abs() <= 0.5 => false,
                                            _ => {
                                                map.insert(key, measured);
                                                true
                                            }
                                        }
                                    };
                                    if changed {
                                        let _ = weak.update(cx, |_, cx| cx.notify());
                                    }
                                });
                        Some(div().w_full().h(height).child(content).into_any_element())
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.history_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full()
        .p_4();
        body = body.child(div().flex().flex_col().flex_1().min_h_0().child(list));
        body.into_any_element()
    }
    fn render_run(&self, run: &AutomationRun, cx: &mut Context<Self>) -> AnyElement {
        let details = self.run_details_open.get(&run.id).copied().unwrap_or(false);
        let mut card = div()
            .id(ui_key(format!("automation-run-{}", run.id)))
            .flex()
            .flex_col()
            .gap_1()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .p_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(run.rule_name.clone())
                    .child(div().text_xs().child(outcome_phrase(run.outcome))),
            )
            .child(div().text_xs().child(format!(
                "{} · {} · rule revision {}",
                format_timestamp(&run.created_at),
                person_name(self.catalog.as_ref(), &run.actor_id),
                run.rule_revision
            )))
            .child(
                self.form_row()
                    .text_sm()
                    .child(format!(
                        "Item: {}",
                        item_name(self.catalog.as_ref(), &run.item_id)
                    ))
                    .child(
                        Button::new(ui_key(format!("automation-run-item-{}", run.id)))
                            .with_size(control_size(self.layout))
                            .label("Open item")
                            .on_click(cx.listener({
                                let item = run.item_id.clone();
                                move |_panel, _, _, cx| cx.emit(AutomationItemOpened(item.clone()))
                            })),
                    ),
            )
            .child(div().text_xs().child(format!(
                    "Trigger: {}",
                    snapshot_text(&run.trigger_snapshot, "Trigger", "Recorded item transition")
                        .join(" · ")
                )))
            .child(
                div()
                    .text_xs()
                    .child(if run.outcome == AutomationOutcome::Succeeded {
                        format!(
                            "Actions: {}",
                            snapshot_text(&run.action_snapshot, "Actions", "Recorded local action")
                                .join(" · ")
                        )
                    } else {
                        "Actions: No actions applied.".to_owned()
                    }),
            )
            .child(
                Button::new(ui_key(format!("automation-run-details-{}", run.id)))
                    .with_size(control_size(self.layout))
                    .label(if details {
                        "Hide run details"
                    } else {
                        "Run details"
                    })
                    .on_click(cx.listener({
                        let id = run.id.clone();
                        move |panel, _, _, cx| panel.toggle_run(&id, cx)
                    })),
            );
        if details {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_xs()
                    .child(format!(
                        "Item: {} · revision {}",
                        run.item_id, run.item_revision
                    ))
                    .child(format!("Run: {}", run.id))
                    .child(format!("Rule: {}", run.rule_id))
                    .child(format!("Stored trigger: {}", run.trigger_snapshot))
                    .child(format!("Stored result: {}", run.action_snapshot)),
            );
        }
        card.into_any_element()
    }
}

// ---------------------------------------------------------------------------
// Rendering: the rule wizard
// ---------------------------------------------------------------------------

impl AutomationPanel {
    fn extension(&self, value: &str) -> Option<&AutomationExtension> {
        let index = value.strip_prefix("plugin-")?.parse::<usize>().ok()?;
        self.catalog.as_ref()?.automations.get(index)
    }

    fn action_choice(&self, value: &str) -> Option<AutomationAction> {
        self.extension(value)
            .and_then(|e| e.action.clone())
            .or_else(|| {
                serde_json::from_value(serde_json::Value::String(value.to_owned()))
                    .ok()
                    .map(blank_action)
            })
    }

    fn with_extensions(
        &self,
        mut choices: Vec<(String, String)>,
        matches: impl Fn(&AutomationExtension) -> bool,
    ) -> Vec<(String, String)> {
        if let Some(catalog) = &self.catalog {
            for (index, extension) in catalog.automations.iter().enumerate() {
                if matches(extension) {
                    choices.push((format!("plugin-{index}"), extension.name.clone()));
                }
            }
        }
        choices
    }

    fn action_choices(&self) -> Vec<(String, String)> {
        let choices = self
            .catalog
            .iter()
            .flat_map(|catalog| &catalog.actions)
            .map(|kind| (wire(kind), action_phrase(*kind).to_owned()))
            .collect();
        self.with_extensions(choices, |e| e.action.is_some())
    }

    fn choice_picker(
        &self,
        cx: &mut Context<Self>,
        id: String,
        label: String,
        choices: Vec<(String, String)>,
        pick: Pick,
    ) -> AnyElement {
        self.picker(
            cx,
            ui_key(id),
            label,
            choices,
            Rc::new(move |panel, value, w, cx| {
                panel.pick(pick, &value, w, cx);
            }),
        )
    }
}

impl AutomationPanel {
    fn render_wizard(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(draft) = self.active_draft().cloned() else {
            return div().into_any_element();
        };
        let catalog = self.catalog.as_ref();
        let columns = all_columns(catalog);
        let maximum_conditions = catalog.map_or(8, |catalog| catalog.maximum_conditions as usize);
        let maximum_actions = catalog.map_or(8, |catalog| catalog.maximum_actions as usize);
        let total_conditions = draft.total_conditions();
        let total_actions = draft.total_actions();
        let saving = self.wizard_saving;
        let layer = div()
            .id("automation-editor-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .when(self.layout == AutomationLayout::Desktop, |layer| {
                layer.p_6()
            })
            .bg(gpui_kit::black().opacity(0.4));
        let mut sheet = div()
            .id("automation-editor")
            .test_support()
            .size_full()
            .max_w_full()
            .max_h_full()
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .overflow_hidden();
        sheet = sheet.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .when(self.layout == AutomationLayout::Mobile, |row| {
                    row.flex_wrap()
                })
                .gap_2()
                .p_3()
                .child(
                    Button::new("automation-editor-back")
                        .with_size(control_size(self.layout))
                        .label("Back")
                        .disabled(saving)
                        .on_click(cx.listener(|panel, _, w, cx| {
                            panel.close_wizard(cx);
                            panel.focus_first(w, cx);
                        })),
                )
                .when(self.layout == AutomationLayout::Desktop, |row| {
                    row.child(div().text_sm().child(self.board_name.clone()))
                })
                .child(
                    Button::new("automation-editor-discard")
                        .with_size(control_size(self.layout))
                        .label("Discard draft")
                        .disabled(saving)
                        .on_click(cx.listener(|panel, _, w, cx| panel.discard_draft(w, cx))),
                )
                .child(
                    Button::new("automation-editor-close")
                        .with_size(control_size(self.layout))
                        .label("Close")
                        .disabled(saving)
                        .on_click(cx.listener(|panel, _, w, cx| {
                            panel.close_wizard(cx);
                            panel.focus_first(w, cx);
                        })),
                ),
        );
        let mut body = div()
            .id("automation-editor-body")
            .test_support()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .overflow_y_scroll()
            .when(self.layout == AutomationLayout::Desktop, |body| {
                body.px_8().pt(px(56.)).pb(px(90.))
            })
            .child(div().text_sm().child(if draft.expected_revision > 0 {
                "Edit automation"
            } else {
                "Create automation"
            }))
            .child(
                Input::new(&self.name_input)
                    .id("automation-name")
                    .aria_label("Automation name")
                    .when(self.layout == AutomationLayout::Mobile, |input| {
                        input.with_size(Size::Large).text_size(px(20.))
                    })
                    .disabled(saving),
            );
        if self.layout == AutomationLayout::Mobile && !draft.name.is_empty() {
            let width = w
                .text_system()
                .shape_line(
                    draft.name.clone().into(),
                    px(20.),
                    &[w.text_style().to_run(draft.name.len())],
                    None,
                )
                .width;
            // Allow for the sheet, scroll gutter and input padding.
            if width > w.viewport_size().width - px(68.) {
                body = body.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(draft.name.clone()),
                );
            }
        }
        body = body.children(self.draft_notice(cx));
        if !self.wizard_error.is_empty() {
            body = body.child(
                div()
                    .id("automation-editor-error")
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().danger)
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(self.wizard_error.clone())
                    .when(draft.expected_revision > 0, |banner| {
                        banner.child(
                            Button::new("review-latest-automation")
                                .with_size(control_size(self.layout))
                                .label("Review latest saved version")
                                .on_click(
                                    cx.listener(|panel, _, w, cx| panel.review_latest(w, cx)),
                                ),
                        )
                    }),
            );
        }
        if let Some(latest) = &self.latest {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .bg(cx.theme().muted)
                    .child(format!(
                        "Latest saved version · revision {}",
                        latest.revision
                    ))
                    .child(rule_sentence(latest))
                    .child(
                        Button::new("keep-automation-draft")
                            .with_size(control_size(self.layout))
                            .label("Keep my draft and use this revision")
                            .on_click(cx.listener(|panel, _, _, cx| {
                                if let Some(latest) = panel.latest.take()
                                    && let Some(draft) = panel.active_draft_mut()
                                    && latest.id == draft.id
                                {
                                    draft.expected_revision = latest.revision;
                                    panel.wizard_error.clear();
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        if !self.catalog_error.is_empty() {
            body = body.child(
                self.form_row().child(self.catalog_error.clone()).child(
                    Button::new("wizard-retry-automation-catalog")
                        .with_size(control_size(self.layout))
                        .label("Retry loading choices")
                        .on_click(cx.listener(|panel, _, w, cx| panel.load_catalog(w, cx))),
                ),
            );
        }
        if catalog.is_none() {
            if self.catalog_loading {
                body = body.child("Loading automation choices…");
            }
            return layer.child(sheet.child(body)).into_any_element();
        }

        if let Some(catalog) = catalog.filter(|c| !c.automations.is_empty()) {
            body = body.child(Self::plugin_summary(catalog, cx));
        }
        let trigger_kinds: Vec<(String, String)> = catalog
            .map(|catalog| {
                catalog
                    .triggers
                    .iter()
                    .map(|kind| (wire(kind), trigger_phrase(*kind).to_owned()))
                    .collect()
            })
            .unwrap_or_default();
        let trigger_label = if draft.trigger_chosen {
            trigger_phrase(draft.trigger.kind).to_owned()
        } else {
            "this happens".to_owned()
        };
        let mut trigger = self
            .recipe_row(23.)
            .when(self.layout == AutomationLayout::Desktop, |row| {
                row.mt_8().text_size(px(30.))
            })
            .child("When")
            .child(self.choice_picker(
                cx,
                "automation-trigger-kind".to_owned(),
                trigger_label,
                self.with_extensions(trigger_kinds, |e| e.trigger.is_some()),
                Pick::TriggerKind,
            ));
        if draft.trigger_chosen {
            match draft.trigger.kind {
                AutomationTriggerKind::ButtonClicked => {
                    let choices = named_columns(catalog, "button");
                    let label = choice_name(&choices, draft.trigger.column_id.as_deref());
                    trigger = trigger.child(self.choice_picker(
                        cx,
                        "automation-trigger-button".to_owned(),
                        label,
                        choices,
                        Pick::TriggerColumn,
                    ));
                }
                AutomationTriggerKind::PersonAssigned => {
                    let choices = named_columns(catalog, "people");
                    let label = choice_name(&choices, draft.trigger.column_id.as_deref());
                    trigger = trigger.child(self.choice_picker(
                        cx,
                        "automation-trigger-people".to_owned(),
                        label,
                        choices,
                        Pick::TriggerColumn,
                    ));
                }
                AutomationTriggerKind::ColumnChanged => {
                    let label = choice_name(&columns, draft.trigger.column_id.as_deref());
                    trigger = trigger.child(self.choice_picker(
                        cx,
                        "automation-trigger-column".to_owned(),
                        label,
                        columns.clone(),
                        Pick::TriggerColumn,
                    ));
                    let kind = column_kind(catalog, draft.trigger.column_id.as_deref());
                    if is_text_kind(kind) {
                        trigger = trigger
                            .child("from")
                            .child(
                                Input::new(&self.trigger_previous)
                                    .disabled(self.wizard_saving)
                                    .id("trigger-previous")
                                    .with_size(control_size(self.layout)),
                            )
                            .child("to")
                            .child(
                                Input::new(&self.trigger_value)
                                    .disabled(self.wizard_saving)
                                    .id("trigger-value")
                                    .with_size(control_size(self.layout)),
                            );
                    } else {
                        let choices = trigger_choices(catalog, draft.trigger.column_id.as_deref());
                        let previous =
                            choice_name(&choices, draft.trigger.previous_value.as_deref());
                        let value = choice_name(&choices, draft.trigger.value.as_deref());
                        trigger = trigger
                            .child("from")
                            .child(self.choice_picker(
                                cx,
                                "trigger-previous-choice".to_owned(),
                                previous,
                                choices.clone(),
                                Pick::TriggerPrevious,
                            ))
                            .child("to")
                            .child(self.choice_picker(
                                cx,
                                "trigger-value-choice".to_owned(),
                                value,
                                choices,
                                Pick::TriggerValue,
                            ));
                    }
                }
                _ => {}
            }
        }
        body = body.child(trigger);

        let mut conditions = div().flex().flex_col().gap_2();
        if !draft.conditions.is_empty() {
            conditions = conditions.child(self.picker(
                cx,
                "automation-conditions-mode",
                mode_phrase(draft.conditions_mode),
                vec![
                    ("all".to_owned(), "all conditions match (AND)".to_owned()),
                    ("any".to_owned(), "any condition matches (OR)".to_owned()),
                ],
                Rc::new(move |panel, value, _, cx| {
                    let mode = if value == "any" {
                        AutomationConditionMode::Any
                    } else {
                        AutomationConditionMode::All
                    };
                    panel.set_conditions_mode(mode, cx);
                }),
            ));
        }
        for condition in &draft.conditions {
            conditions = conditions.child(self.render_condition(condition, &columns, catalog, cx));
        }
        conditions = conditions.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("add-automation-condition")
                        .with_size(control_size(self.layout))
                        .label("Add condition")
                        .disabled(saving || total_conditions >= maximum_conditions)
                        .on_click(cx.listener(|panel, _, w, cx| panel.add_condition(None, w, cx))),
                )
                .child(
                    Button::new("clear-automation-trigger")
                        .disabled(self.wizard_saving)
                        .with_size(control_size(self.layout))
                        .label("Clear trigger")
                        .on_click(cx.listener(|panel, _, _, cx| panel.clear_trigger(cx))),
                ),
        );
        if draft.trigger_chosen {
            body = body.child(conditions);
        }
        body = body.child(div().text_color(cx.theme().success).text_2xl().child("↓"));

        for (index, action) in draft.actions.iter().enumerate() {
            body = body.child(self.render_action(index, action, catalog, draft.trigger.kind, cx));
        }
        let action_choices = self.action_choices();
        {
            let empty = draft.actions.is_empty();
            body = body.child(
                self.recipe_row(23.)
                    .when(empty && self.layout == AutomationLayout::Desktop, |row| {
                        row.text_size(px(30.))
                    })
                    .child(if empty { "Then" } else { "and" })
                    .child(self.picker(
                        cx,
                        "add-automation-action",
                        if draft.actions.is_empty() {
                            "do this"
                        } else {
                            "Add action"
                        },
                        action_choices.clone(),
                        Rc::new(move |panel, value, w, cx| {
                            if let Some(action) = panel.action_choice(&value) {
                                panel.add_action(None, action, w, cx);
                            }
                        }),
                    )),
            );
        }

        for (group_index, group) in draft.groups.iter().enumerate() {
            let group_slot = group.slot;
            let mut group_box = div()
                .id(ui_key(format!("automation-group-{group_slot}")))
                .flex()
                .flex_col()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .p_2();
            let mut heading = self
                .form_row()
                .child(format!("If group {}", group_index + 1));
            {
                heading = heading.child(self.picker(
                    cx,
                    ui_key(format!("group-mode-{group_slot}")),
                    mode_phrase(group.mode),
                    vec![
                        ("all".to_owned(), "all conditions match (AND)".to_owned()),
                        ("any".to_owned(), "any condition matches (OR)".to_owned()),
                    ],
                    Rc::new(move |panel, value, _, cx| {
                        let mode = if value == "any" {
                            AutomationConditionMode::Any
                        } else {
                            AutomationConditionMode::All
                        };
                        panel.set_group_mode(group_slot, mode, cx);
                    }),
                ));
            }
            if group_index > 0 {
                heading = heading.child(
                    Button::new(ui_key(format!("group-up-{group_slot}")))
                        .disabled(self.wizard_saving)
                        .with_size(control_size(self.layout))
                        .label("Move group up")
                        .on_click(
                            cx.listener(move |panel, _, _, cx| panel.move_group_up(group_slot, cx)),
                        ),
                );
            }
            heading = heading.child(
                Button::new(ui_key(format!("group-remove-{group_slot}")))
                    .disabled(self.wizard_saving)
                    .with_size(control_size(self.layout))
                    .label("Remove group")
                    .on_click(
                        cx.listener(move |panel, _, _, cx| panel.remove_group(group_slot, cx)),
                    ),
            );
            group_box = group_box.child(heading);
            for condition in &group.conditions {
                group_box =
                    group_box.child(self.render_condition(condition, &columns, catalog, cx));
            }
            group_box = group_box.child(
                Button::new(ui_key(format!("group-add-condition-{group_slot}")))
                    .with_size(control_size(self.layout))
                    .label("Add condition")
                    .disabled(saving || total_conditions >= maximum_conditions)
                    .on_click(cx.listener(move |panel, _, w, cx| {
                        panel.add_condition(Some(group_slot), w, cx)
                    })),
            );
            for (action_index, action) in group.actions.iter().enumerate() {
                group_box = group_box.child(self.render_action(
                    action_index,
                    action,
                    catalog,
                    draft.trigger.kind,
                    cx,
                ));
            }
            {
                group_box = group_box.child(self.picker(
                    cx,
                    ui_key(format!("group-add-action-{group_slot}")),
                    "Add action",
                    action_choices.clone(),
                    Rc::new(move |panel, value, w, cx| {
                        if let Some(action) = panel.action_choice(&value) {
                            panel.add_action(Some(group_slot), action, w, cx);
                        }
                    }),
                ));
            }
            body = body.child(group_box);
        }
        body = body.child(
            Button::new("add-automation-group")
                .with_size(control_size(self.layout))
                .label("Add conditional actions")
                .disabled(
                    saving
                        || draft.groups.len() >= MAXIMUM_ACTION_GROUPS
                        || total_actions >= maximum_actions,
                )
                .on_click(cx.listener(|panel, _, w, cx| panel.add_group(w, cx))),
        );
        if !draft.groups.is_empty() {
            body = body.child(div().text_sm().child("Conditions are checked using the item values when the trigger fires. Common actions run first, then every matching conditional group runs in the order shown."));
        }
        let footer = self
            .form_row()
            .justify_between()
            .p_3()
            .child(
                Checkbox::new("automation-enabled")
                    .label(if cfg!(target_os = "android") {
                        if draft.enabled {
                            "[x] Enable automation"
                        } else {
                            "[ ] Enable automation"
                        }
                    } else {
                        "Enable automation"
                    })
                    .accessibility_label("Enable automation")
                    .checked(draft.enabled)
                    .disabled(saving)
                    .on_click(cx.listener(|panel, checked, _, cx| {
                        panel.set_enabled(*checked, cx);
                    })),
            )
            .child(
                div()
                    .text_sm()
                    .child("Applies to future changes. Your draft is kept when you go back."),
            )
            .child(
                Button::new("save-automation")
                    .with_size(control_size(self.layout))
                    .label(if saving {
                        "Saving…"
                    } else if draft.expected_revision > 0 {
                        "Update automation"
                    } else {
                        "Create automation"
                    })
                    .disabled(
                        saving
                            || catalog.is_none()
                            || !draft.trigger_chosen
                            || draft.total_actions() == 0,
                    )
                    .on_click(cx.listener(|panel, _, w, cx| panel.save_draft(w, cx))),
            );
        sheet = sheet.child(body).child(footer);
        let mut root = layer.child(sheet);
        if self.notification_slot.is_some() {
            root = root.child(self.render_composer(draft.trigger.kind, cx));
        }
        root.into_any_element()
    }

    fn render_condition(
        &self,
        condition: &DraftCondition,
        columns: &[(String, String)],
        catalog: Option<&AutomationCatalog>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = condition.slot;
        let mut row = self
            .recipe_row(18.)
            .child(self.choice_picker(
                cx,
                format!("condition-column-{slot}"),
                choice_name(columns, Some(condition.condition.column_id.as_str())),
                self.with_extensions(columns.to_vec(), |e| e.condition.is_some()),
                Pick::ConditionColumn(slot),
            ))
            .child(self.choice_picker(
                cx,
                format!("condition-operator-{slot}"),
                operator_phrase(condition.condition.operator).to_owned(),
                vec![
                    ("is".to_owned(), "is".to_owned()),
                    ("is_not".to_owned(), "is not".to_owned()),
                    ("is_empty".to_owned(), "is empty".to_owned()),
                    ("is_not_empty".to_owned(), "is not empty".to_owned()),
                ],
                Pick::ConditionOperator(slot),
            ));
        if matches!(
            condition.condition.operator,
            AutomationConditionOperator::Is | AutomationConditionOperator::IsNot
        ) {
            let column = Some(condition.condition.column_id.as_str());
            let kind = column_kind(catalog, column);
            if is_text_kind(kind) {
                if let Some(input) = self.condition_inputs.get(&slot) {
                    row = row.child(
                        Input::new(input)
                            .disabled(self.wizard_saving)
                            .id(ui_key(format!("condition-input-{slot}")))
                            .with_size(control_size(self.layout)),
                    );
                }
            } else {
                let choices = column_choices(catalog, column);
                row = row.child(self.choice_picker(
                    cx,
                    format!("condition-value-{slot}"),
                    choice_name(&choices, condition.condition.value.as_deref()),
                    choices,
                    Pick::ConditionValue(slot),
                ));
            }
        }
        row.child(
            Button::new(ui_key(format!("condition-remove-{slot}")))
                .disabled(self.wizard_saving)
                .with_size(control_size(self.layout))
                .label("Remove")
                .on_click(cx.listener(move |panel, _, _, cx| panel.remove_condition(slot, cx))),
        )
        .into_any_element()
    }
}

impl AutomationPanel {
    fn render_action(
        &self,
        index: usize,
        action: &DraftAction,
        catalog: Option<&AutomationCatalog>,
        trigger: AutomationTriggerKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = action.slot;
        let kind = action.action.kind;
        let mut line = self
            .recipe_row(23.)
            .when(self.layout == AutomationLayout::Desktop, |row| {
                row.text_size(px(30.))
            })
            .child(if index == 0 { "Then" } else { "and then" })
            .child(self.choice_picker(
                cx,
                format!("action-kind-{slot}"),
                action_phrase(kind).to_owned(),
                self.action_choices(),
                Pick::ActionKind(slot),
            ));
        match kind {
            AutomationActionKind::AssignPeople | AutomationActionKind::ReplacePeople => {
                line = line
                    .child(if kind == AutomationActionKind::AssignPeople {
                        "add"
                    } else {
                        "replace with"
                    })
                    .child(self.render_people(action, catalog, cx))
                    .child(if kind == AutomationActionKind::AssignPeople {
                        "to"
                    } else {
                        "in"
                    });
                let choices = named_columns(catalog, "people");
                let label = choice_name(&choices, action.action.column_id.as_deref());
                line = line.child(self.choice_picker(
                    cx,
                    format!("action-column-{slot}"),
                    label,
                    choices,
                    Pick::ActionColumn(slot),
                ));
            }
            AutomationActionKind::ClearPeople => {
                let choices = named_columns(catalog, "people");
                let label = choice_name(&choices, action.action.column_id.as_deref());
                line = line.child("from").child(self.choice_picker(
                    cx,
                    format!("action-column-{slot}"),
                    label,
                    choices,
                    Pick::ActionColumn(slot),
                ));
            }
            AutomationActionKind::AssignCreator => {
                let choices = named_columns(catalog, "people");
                let label = choice_name(&choices, action.action.column_id.as_deref());
                line = line.child("as").child(self.choice_picker(
                    cx,
                    format!("action-column-{slot}"),
                    label,
                    choices,
                    Pick::ActionColumn(slot),
                ));
            }
            AutomationActionKind::SetDate | AutomationActionKind::PushDate => {
                let choices = named_columns(catalog, "date");
                let label = choice_name(&choices, action.action.column_id.as_deref());
                line = line.child(self.choice_picker(
                    cx,
                    format!("action-column-{slot}"),
                    label,
                    choices,
                    Pick::ActionColumn(slot),
                ));
                if kind == AutomationActionKind::SetDate {
                    let basis = match action.action.date_basis() {
                        AutomationDateBasis::Today => "Today",
                        AutomationDateBasis::ItemCreation => "item creation date",
                    };
                    line = line.child("to").child(self.choice_picker(
                        cx,
                        format!("action-basis-{slot}"),
                        basis.to_owned(),
                        vec![
                            ("today".to_owned(), "Today".to_owned()),
                            ("item_creation".to_owned(), "item creation date".to_owned()),
                        ],
                        Pick::ActionBasis(slot),
                    ));
                }
                line = line.child(if kind == AutomationActionKind::SetDate {
                    "plus"
                } else {
                    "by"
                });
                if let Some(input) = self.action_inputs.get(&slot) {
                    line = line.child(
                        div().w(px(96.)).flex_none().child(
                            Input::new(input)
                                .disabled(self.wizard_saving)
                                .id(ui_key(format!("action-days-{slot}")))
                                .aria_label("Day offset")
                                .with_size(control_size(self.layout)),
                        ),
                    );
                }
                line = line.child("days");
            }
            AutomationActionKind::MoveToGroup => {
                let choices = group_choices(catalog);
                let label = choice_name(&choices, action.action.value.as_deref());
                line = line.child(self.choice_picker(
                    cx,
                    format!("action-group-{slot}"),
                    label,
                    choices,
                    Pick::ActionValue(slot),
                ));
            }
            AutomationActionKind::ChangeStatus => {
                let columns = named_columns(catalog, "status");
                let label = choice_name(&columns, action.action.column_id.as_deref());
                line = line.child(self.choice_picker(
                    cx,
                    format!("action-column-{slot}"),
                    label,
                    columns,
                    Pick::ActionColumn(slot),
                ));
                let choices = column_choices(catalog, action.action.column_id.as_deref());
                let label = choice_name(&choices, action.action.value.as_deref());
                line = line.child("to").child(self.choice_picker(
                    cx,
                    format!("action-status-{slot}"),
                    label,
                    choices,
                    Pick::ActionValue(slot),
                ));
            }
            AutomationActionKind::Notify => {
                let message_label = if action.action.message.is_some() {
                    "edit message"
                } else {
                    "write a notification"
                };
                line = line
                    .child(
                        Button::new(ui_key(format!("action-message-{slot}")))
                            .disabled(self.wizard_saving)
                            .with_size(control_size(self.layout))
                            .when(self.layout == AutomationLayout::Desktop, |button| {
                                button.label(message_label)
                            })
                            .when(self.layout == AutomationLayout::Mobile, |button| {
                                mobile_recipe_field(button, message_label.into(), 23., cx)
                            })
                            .on_click(cx.listener(move |panel, _, w, cx| {
                                panel.open_notification(slot, w, cx)
                            })),
                    )
                    .child("to");
                let choices = recipient_choices(trigger);
                let label = recipient_phrase(action.action.recipient(), trigger).to_owned();
                line = line.child(self.choice_picker(
                    cx,
                    format!("action-recipient-{slot}"),
                    label,
                    choices,
                    Pick::ActionRecipient(slot),
                ));
                if action.action.recipient() == AutomationRecipient::People {
                    line = line.child(self.render_people(action, catalog, cx));
                } else if action.action.recipient() == AutomationRecipient::Assigned {
                    let columns = named_columns(catalog, "people");
                    let selected = action.action.column_id.as_deref().unwrap_or("Assigned");
                    let label = columns
                        .iter()
                        .find(|(id, _)| id == selected)
                        .map(|(_, name)| name.clone())
                        .unwrap_or_else(|| "Choose a People column".into());
                    line = line.child("in").child(self.choice_picker(
                        cx,
                        format!("action-column-{slot}"),
                        label,
                        columns,
                        Pick::ActionColumn(slot),
                    ));
                }
            }
        }
        let mut controls = div().flex().items_center().gap_2();
        if index > 0 {
            controls = controls.child(
                Button::new(ui_key(format!("action-up-{slot}")))
                    .disabled(self.wizard_saving)
                    .with_size(control_size(self.layout))
                    .label("Move up")
                    .on_click(cx.listener(move |panel, _, _, cx| panel.move_action_up(slot, cx))),
            );
        }
        controls = controls.child(
            Button::new(ui_key(format!("action-remove-{slot}")))
                .disabled(self.wizard_saving)
                .with_size(control_size(self.layout))
                .label("Remove")
                .on_click(cx.listener(move |panel, _, _, cx| panel.remove_action(slot, cx))),
        );
        div()
            .id(ui_key(format!("action-{slot}")))
            .flex()
            .flex_col()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .p_2()
            .child(line)
            .child(controls)
            .into_any_element()
    }

    fn render_people(
        &self,
        action: &DraftAction,
        catalog: Option<&AutomationCatalog>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = action.slot;
        let mut people = div().flex().items_center().flex_wrap().gap_1();
        for id in &action.action.person_ids {
            let id = id.clone();
            people = people.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded_full()
                    .bg(cx.theme().muted)
                    .px_2()
                    .child(div().text_xs().child(person_name(catalog, &id)))
                    .child(
                        Button::new(ui_key(format!("remove-person-{slot}-{id}")))
                            .disabled(self.wizard_saving)
                            .with_size(control_size(self.layout))
                            .label("x")
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |panel, _, _, cx| panel.remove_person(slot, &id, cx)
                            })),
                    ),
            );
        }
        let assign = action.action.kind != AutomationActionKind::Notify;
        let choices = catalog
            .into_iter()
            .flat_map(|c| &c.people)
            .filter(|p| {
                (if assign { p.can_assign } else { p.can_mention })
                    && !action.action.person_ids.contains(&p.id)
            })
            .map(|p| {
                (
                    p.id.clone(),
                    if p.team {
                        format!("{} · Team", p.name)
                    } else {
                        p.name.clone()
                    },
                )
            })
            .collect::<Vec<_>>();
        people = people.child(self.picker(
            cx,
            ui_key(format!("action-people-{slot}")),
            if action.action.person_ids.is_empty() {
                "someone"
            } else {
                "+ person"
            },
            choices,
            Rc::new(move |panel, value, w, cx| {
                panel.pick(Pick::ActionPerson(slot), &value, w, cx);
            }),
        ));
        people.into_any_element()
    }

    fn render_composer(
        &self,
        trigger: AutomationTriggerKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut dialog = div()
            .id("automation-composer")
            .test_support()
            .when(self.layout == AutomationLayout::Desktop, |dialog| {
                dialog.w(px(560.))
            })
            .when(self.layout == AutomationLayout::Mobile, |dialog| {
                dialog.w_full().max_h_full().overflow_y_scroll()
            })
            .max_w_full()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .p_4()
            .child(div().text_lg().child("Create a notification"))
            .child("Subject line")
            .child(Input::new(&self.notification_title).id("notification-title"))
            .child("Message")
            .child(Textarea::new(&self.notification_message));
        let mut tokens = div().flex().items_center().flex_wrap().gap_1();
        for (label, token) in notification_tokens(trigger) {
            tokens = tokens.child(
                Button::new(ui_key(format!("notification-token-{token}")))
                    .with_size(control_size(self.layout))
                    .label(label)
                    .on_click(cx.listener(move |panel, _, w, cx| panel.append_token(token, w, cx))),
            );
        }
        dialog = dialog.child(tokens).child(
            div().flex().items_center().justify_end().child(
                Button::new("notification-done")
                    .with_size(control_size(self.layout))
                    .label("Done")
                    .on_click(cx.listener(|panel, _, w, cx| {
                        panel.finish_composer(cx);
                        panel.focus_first(w, cx);
                    })),
            ),
        );
        div()
            .id("automation-composer-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(cx.theme().background.opacity(0.92))
            .child(dialog)
            .into_any_element()
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests;
