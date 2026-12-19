//! The mobile application's floating tab bar for the shared phone destinations.
use crate::home::Palette;
use gpui_kit::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, div, prelude::FluentBuilder, px,
};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShellTab {
    Home,
    Chats,
    MyWork,
    Notifications,
}

type TabSelected = Rc<dyn Fn(&ShellTab, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct ShellTabBar {
    selected: ShellTab,
    unread: i64,
    palette: Palette,
    on_selected: Option<TabSelected>,
}

impl ShellTabBar {
    pub(crate) fn new(selected: ShellTab, unread: i64, palette: Palette) -> Self {
        Self {
            selected,
            unread,
            palette,
            on_selected: None,
        }
    }

    pub(crate) fn on_selected(
        mut self,
        listener: impl Fn(&ShellTab, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selected = Some(Rc::new(listener));
        self
    }
}

/// Unread badge: 99+, the count, or nothing.
fn unread_label(unread: i64) -> Option<String> {
    match unread {
        unread if unread > 99 => Some("99+".into()),
        unread if unread > 0 => Some(unread.to_string()),
        _ => None,
    }
}

impl RenderOnce for ShellTabBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let unread = unread_label(self.unread).filter(|_| self.selected != ShellTab::Notifications);
        let p = self.palette;
        let mut slots = div().flex().size_full();
        slots = slots
            .child(slot(
                p,
                ShellTab::Home,
                self.selected,
                "mobile-tab-home",
                "Home",
                gpui_kit::assets::IconName::House,
                None,
                self.on_selected.clone(),
            ))
            .child(slot(
                p,
                ShellTab::Chats,
                self.selected,
                "mobile-tab-chats",
                "Chats",
                gpui_kit::assets::IconName::MessageCircle,
                None,
                self.on_selected.clone(),
            ))
            .child(slot(
                p,
                ShellTab::MyWork,
                self.selected,
                "mobile-tab-my-work",
                "My Work",
                gpui_kit::assets::IconName::Calendar,
                None,
                self.on_selected.clone(),
            ))
            .child(slot(
                p,
                ShellTab::Notifications,
                self.selected,
                "mobile-tab-notifications",
                "Notifications",
                gpui_kit::assets::IconName::Bell,
                unread,
                self.on_selected.clone(),
            ));
        div()
            .id("mobile-tab-bar")
            .test_support()
            .occlude()
            .flex()
            .h(px(64.))
            .mx(px(10.))
            .mt(px(8.))
            .mb(px(12.))
            .p(px(4.))
            .rounded(px(32.))
            .border_1()
            .border_color(p.outline)
            .bg(p.raised)
            .shadow(vec![
                gpui_kit::BoxShadow::new(px(0.), px(3.), gpui_kit::rgba(0x00000059).into())
                    .blur_radius(px(10.)),
            ])
            .child(slots)
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
)]
fn slot(
    p: Palette,
    tab: ShellTab,
    selected: ShellTab,
    id: &'static str,
    label: &'static str,
    icon: gpui_kit::assets::IconName,
    unread: Option<String>,
    on_selected: Option<TabSelected>,
) -> impl IntoElement {
    let current = tab == selected;
    let mut button = div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(px(54.))
                .rounded(px(27.))
                .when(current, |slot| slot.bg(p.selected))
                .child(
                    div()
                        .text_size(px(24.))
                        .text_color(if current { p.accent } else { p.secondary })
                        .child(icon),
                )
                .children(unread.map(|text| {
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .pl(px(26.))
                        .pb(px(26.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(16.))
                                .min_w(px(16.))
                                .px(px(3.))
                                .rounded(px(8.))
                                .bg(p.foreground)
                                .text_size(px(9.))
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .text_color(p.background)
                                .child(SharedString::from(text)),
                        )
                })),
        );
    if let Some(on_selected) = on_selected {
        button = button.cursor_pointer().on_click(move |_, window, cx| {
            on_selected(&tab, window, cx);
        });
    }
    button
}
