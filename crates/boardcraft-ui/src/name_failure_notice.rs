//! Shared failure notice used when an item rename cannot be saved.
use gpui_kit::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Window,
    component::{button::Button, label::Label},
    div,
};

#[derive(IntoElement)]
pub(crate) struct NameFailureNotice {
    id: ElementId,
    message: SharedString,
    actions: Vec<Button>,
}
impl NameFailureNotice {
    pub(crate) fn new(id: impl Into<ElementId>, message: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            message: message.into(),
            actions: Vec::new(),
        }
    }
    pub(crate) fn action(mut self, button: Button) -> Self {
        self.actions.push(button);
        self
    }
}
impl RenderOnce for NameFailureNotice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::component::ActiveTheme;
        div()
            .id(self.id)
            .role(Role::Alert)
            .aria_label(self.message.clone())
            .flex()
            .min_w_0()
            .gap_2()
            .flex_wrap()
            .items_center()
            .p_3()
            .text_sm()
            .border_1()
            .border_color(cx.theme().danger)
            .bg(cx.theme().danger.opacity(0.08))
            .child(Label::new(self.message))
            .child(div().flex().gap_2().children(self.actions))
    }
}
