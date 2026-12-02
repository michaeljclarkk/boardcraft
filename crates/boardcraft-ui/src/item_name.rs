//! The item-name control used by both connected and direct-store board screens.
use crate::UiPresentation;
use gpui_kit::{
    App, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, RenderOnce, Role, SharedString, StatefulInteractiveElement, Styled, Window,
    base::Disableable,
    component::{
        Sizable, Size,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
    },
    div,
};
use std::rc::Rc;

#[derive(Clone, Copy, Debug)]
pub enum ItemNameAction {
    Open,
    Cancel,
    Complete,
}
type NameAction = Rc<dyn Fn(ItemNameAction, &mut Window, &mut App)>;

/// The owner supplies the input and accepted/request state; this control owns
/// activation, focus routing and the one visible name/edit/status composition.
#[derive(IntoElement)]
pub struct ItemNameEditor {
    id: ElementId,
    input_id: ElementId,
    label: SharedString,
    input: Entity<InputState>,
    focus: FocusHandle,
    editing: bool,
    disabled: bool,
    message: SharedString,
    warning: Option<SharedString>,
    presentation: UiPresentation,
    action: Option<NameAction>,
}
impl ItemNameEditor {
    pub fn new(
        id: impl Into<ElementId>,
        input_id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        input: &Entity<InputState>,
        focus: &FocusHandle,
    ) -> Self {
        Self {
            id: id.into(),
            input_id: input_id.into(),
            label: label.into(),
            input: input.clone(),
            focus: focus.clone(),
            editing: false,
            disabled: false,
            message: SharedString::default(),
            warning: None,
            presentation: UiPresentation::default(),
            action: None,
        }
    }
    pub fn editing(mut self, editing: bool) -> Self {
        self.editing = editing;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = message.into();
        self
    }
    pub fn warning(mut self, warning: Option<SharedString>) -> Self {
        self.warning = warning;
        self
    }
    pub fn presentation(mut self, presentation: UiPresentation) -> Self {
        self.presentation = presentation;
        self
    }
    pub fn on_action(
        mut self,
        listener: impl Fn(ItemNameAction, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(Rc::new(listener));
        self
    }
}
impl RenderOnce for ItemNameEditor {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let size = if self.presentation.is_touch() {
            Size::Large
        } else {
            Size::Small
        };
        let disabled = self.disabled;
        // Read-only boards still open the item when the name is tapped on touch.
        let display_disabled = self.disabled && !self.presentation.is_touch();
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .items_start()
            .justify_center()
            .gap_1();
        if self.editing {
            let cancel = self.action.clone();
            let complete = self.action.clone();
            content = content
                .capture_action(move |_: &gpui_kit::component::input::Escape, w, cx| {
                    if !disabled {
                        if let Some(action) = &cancel {
                            action(ItemNameAction::Cancel, w, cx);
                        }
                    }
                    cx.stop_propagation();
                })
                .capture_action(move |_: &gpui_kit::component::input::Enter, w, cx| {
                    if !disabled {
                        if let Some(action) = &complete {
                            action(ItemNameAction::Complete, w, cx);
                        }
                    }
                    cx.stop_propagation();
                })
                .child(
                    Input::new(&self.input)
                        .id(self.input_id)
                        .with_size(size)
                        .w_full()
                        .disabled(self.disabled)
                        .aria_label("Edit item name"),
                );
        } else {
            let keyboard = self.action.clone();
            let action = self.action.clone();
            let focused = self.focus.clone();
            let clicked = self.focus.clone();
            content = content
                .on_key_down(move |event: &KeyDownEvent, w, cx| {
                    if !disabled && event.keystroke.key == "f2" && focused.is_focused(w) {
                        if let Some(action) = &keyboard {
                            action(ItemNameAction::Open, w, cx);
                        }
                        cx.stop_propagation();
                    }
                })
                .child(
                    Button::new(self.id)
                        .ghost()
                        .with_size(size)
                        .w_full()
                        .max_w_full()
                        .track_focus(&self.focus)
                        .accessibility_label(self.label.clone())
                        .disabled(display_disabled)
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_left()
                                .truncate()
                                .child(self.label),
                        )
                        .on_click(move |event, w, cx| {
                            clicked.focus(w, cx);
                            if event.click_count() == 2
                                || event.is_keyboard()
                                || w.last_input_was_touch()
                            {
                                if let Some(action) = &action {
                                    action(ItemNameAction::Open, w, cx);
                                }
                            }
                        }),
                );
        }
        if !self.message.is_empty() {
            content = content.child(
                div()
                    .id("name-status")
                    .role(Role::Status)
                    .aria_label(self.message.clone())
                    .child(self.message),
            );
        }
        content.children(self.warning)
    }
}
