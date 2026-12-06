//! One Status palette for cell and selected-item edits on every client.
//! The caller owns the accepted value and maps selection to its transport.
use crate::UiPresentation;
use boardcraft_mobile_edit_client::StatusChoice;
use gpui_kit::{
    App, ClickEvent, FocusHandle, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, RenderOnce, Role, SharedString, StatefulInteractiveElement, Styled, Window,
    component::{
        ActiveTheme, Colorize, IconName, Sizable,
        button::{Button, ButtonCustomVariant, ButtonVariants},
    },
    div, rems, rgb,
};
use std::rc::Rc;

type Change = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct StatusPalette {
    choices: Vec<StatusChoice>,
    selection: Option<Option<String>>,
    focus: FocusHandle,
    namespace: SharedString,
    label: SharedString,
    presentation: UiPresentation,
    edit_labels: Option<Button>,
    on_change: Change,
}

impl StatusPalette {
    pub fn new(choices: Vec<StatusChoice>, focus: &FocusHandle) -> Self {
        Self {
            choices,
            selection: None,
            focus: focus.clone(),
            namespace: "status".into(),
            label: "Choose Status".into(),
            presentation: UiPresentation::default(),
            edit_labels: None,
            on_change: Rc::new(|_, _, _| {}),
        }
    }
    pub fn selection(mut self, value: Option<String>) -> Self {
        self.selection = Some(value);
        self
    }
    pub fn namespace(mut self, namespace: impl Into<SharedString>) -> Self {
        self.namespace = namespace.into();
        self
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
    pub fn presentation(mut self, presentation: UiPresentation) -> Self {
        self.presentation = presentation;
        self
    }
    pub fn edit_labels(mut self, button: Button) -> Self {
        self.edit_labels = Some(button);
        self
    }
    pub fn on_change(
        mut self,
        callback: impl Fn(Option<String>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Rc::new(callback);
        self
    }
}

impl RenderOnce for StatusPalette {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let touch = self.presentation.is_touch();
        let width = if touch {
            (window.viewport_size().width / window.rem_size() - 3.).clamp(16., 21.)
        } else {
            21.
        };
        // Archived labels stay readable in cells but never appear as choices.
        let mut choices: Vec<_> = self
            .choices
            .iter()
            .filter(|choice| choice.state == 0)
            .map(Some)
            .collect();
        if !self.choices.iter().any(|choice| choice.key == "empty") {
            choices.push(None);
        }
        let mut options = div()
            .id(SharedString::from(format!("{}-options", self.namespace)))
            .role(Role::ListBox)
            .aria_label(self.label)
            .flex()
            .flex_col()
            .gap_2();
        let mut row = div().flex().gap_2();
        let mut handles = Vec::with_capacity(choices.len());
        let count = choices.len();
        for (ix, choice) in choices.into_iter().enumerate() {
            let value = choice.and_then(StatusChoice::value);
            let checked = self
                .selection
                .as_ref()
                .is_some_and(|current| *current == value);
            let id: SharedString = match choice {
                Some(choice) if choice.key != "empty" => {
                    format!("{}-choice-{}", self.namespace, choice.key).into()
                }
                _ => format!("{}-empty", self.namespace).into(),
            };
            let focus = if checked || (self.selection.is_none() && ix == 0) {
                self.focus.clone()
            } else {
                window
                    .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle().tab_stop(true))
                    .read(cx)
                    .clone()
            };
            // Server palette colors are cell data, including the source's empty grey.
            let color: Hsla = choice
                .and_then(|choice| Hsla::parse_hex(&choice.color).ok())
                .unwrap_or_else(|| rgb(0xc4c4c4).into());
            let label = choice
                .filter(|choice| !choice.label.is_empty())
                .map_or("Empty", |choice| choice.label.as_str());
            let change = self.on_change.clone();
            let mut button = Button::new(id)
                .role(Role::ListBoxOption)
                .track_focus(&focus)
                .w_full()
                .min_w_0()
                .rounded_sm()
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(color)
                        .foreground(gpui_kit::white())
                        .hover(color.darken(0.08))
                        .active(color.darken(0.15)),
                )
                .bg(color)
                .text_color(gpui_kit::white())
                .label(if (touch || cfg!(target_os = "android")) && checked {
                    format!("✓ {label}")
                } else {
                    label.to_owned()
                })
                .toggled(checked)
                .on_click(move |_: &ClickEvent, window, cx| change(value.clone(), window, cx));
            button = if touch { button.large() } else { button.h_8() };
            if checked && !cfg!(target_os = "android") {
                button = button.icon(IconName::Check);
            }
            row = row.child(div().flex_1().flex_basis(rems(0.)).min_w_0().child(button));
            handles.push(focus);
            if ix % 2 == 1 || ix + 1 == count {
                if ix % 2 == 0 {
                    row = row.child(div().flex_1().flex_basis(rems(0.)).min_w_0());
                }
                options = options.child(row);
                row = div().flex().gap_2();
            }
        }
        let change = self.on_change;
        let mut clear = Button::new(SharedString::from(format!("{}-clear", self.namespace)))
            .w_full()
            .label("Clear value")
            .on_click(move |_, window, cx| change(None, window, cx));
        clear = if touch {
            clear.large().ghost()
        } else {
            clear.h_8().bg(cx.theme().muted)
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .w(rems(width))
            .child(options)
            .children(self.edit_labels.map(|button| {
                let button = button.ghost().w_full().label("Edit labels");
                div()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_2()
                    .child(if touch { button.large() } else { button.h_8() })
            }))
            .child(clear)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let Some(ix) = handles.iter().position(|handle| handle.is_focused(window)) else {
                    return;
                };
                let count = handles.len();
                let next = match event.keystroke.key.as_str() {
                    "right" | "down" => (ix + 1) % count,
                    "left" | "up" => (ix + count - 1) % count,
                    "home" => 0,
                    "end" => count - 1,
                    _ => return,
                };
                handles[next].focus(window, cx);
                cx.stop_propagation();
            })
    }
}
