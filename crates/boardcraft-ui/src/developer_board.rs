//! Shared presentation for the direct-store development board and name recovery.
use gpui_kit::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role,
    SharedString, StatefulInteractiveElement, Styled, Window,
    component::{button::Button, label::Label},
    div,
};

#[derive(IntoElement)]
pub struct NameFailureNotice {
    id: ElementId,
    title: Option<SharedString>,
    message: SharedString,
    actions: Vec<Button>,
    compact: bool,
}
impl NameFailureNotice {
    pub fn new(id: impl Into<ElementId>, message: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: None,
            message: message.into(),
            actions: Vec::new(),
            compact: false,
        }
    }
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }
    pub fn action(mut self, button: Button) -> Self {
        self.actions.push(button);
        self
    }
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }
}
impl RenderOnce for NameFailureNotice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::component::ActiveTheme;
        let mut notice = div()
            .id(self.id)
            .role(Role::Alert)
            .aria_label(self.message.clone())
            .flex()
            .min_w_0()
            .gap_2();
        if self.compact {
            notice = notice
                .flex_wrap()
                .items_center()
                .p_3()
                .text_sm()
                .border_1()
                .border_color(cx.theme().danger)
                .bg(cx.theme().danger.opacity(0.08));
        } else {
            notice = notice.flex_col();
        }
        notice
            .children(self.title.map(Label::new))
            .child(Label::new(self.message))
            .child(div().flex().gap_2().children(self.actions))
    }
}

#[derive(IntoElement)]
pub struct DeveloperBoard {
    message: SharedString,
    retry: Option<Button>,
    failures: Vec<AnyElement>,
    rows: Vec<AnyElement>,
}
impl DeveloperBoard {
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self {
            message: message.into(),
            retry: None,
            failures: Vec::new(),
            rows: Vec::new(),
        }
    }
    pub fn retry(mut self, retry: Button) -> Self {
        self.retry = Some(retry);
        self
    }
    pub fn failures(mut self, failures: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.failures = failures
            .into_iter()
            .map(IntoElement::into_any_element)
            .collect();
        self
    }
    pub fn rows(mut self, rows: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.rows = rows
            .into_iter()
            .map(IntoElement::into_any_element)
            .collect();
        self
    }
}
impl RenderOnce for DeveloperBoard {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id("board")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child("boardcraft · Board items")
            .child(Label::new(self.message))
            .children(self.retry)
            .children(self.failures)
            .children(self.rows)
    }
}
