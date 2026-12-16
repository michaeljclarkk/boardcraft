//! Read-only guide for interactive roles. Resource checks remain server-side.
use super::*;
use gpui_kit::{
    component::{
        IndexPath,
        select::{Select, SelectEvent, SelectState},
    },
    relative,
};

const ROLES: [&str; 4] = ["Admin", "Member", "Viewer", "Guest"];
const ALL: &str = "Compare all roles";
pub(super) struct Guide {
    filter: Entity<SelectState<Vec<&'static str>>>,
}

impl Guide {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Directory>) -> Self {
        let mut choices = vec![ALL];
        choices.extend(ROLES);
        let filter = cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(0)), w, cx));
        cx.subscribe(&filter, |_, _, _: &SelectEvent<_>, cx| cx.notify())
            .detach();
        Self { filter }
    }

    pub(super) fn render(&self, cx: &Context<Directory>) -> Div {
        let selected = self
            .filter
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(ALL);
        let compare = selected == ALL;
        let mut guide = col().p_4().gap_4().max_w(rems(68.))
            .child(div().max_w(rems(38.)).child("Compare what each account role can do in Boardcraft. This read-only guide covers the actions listed; each action also checks the resource and its current state."))
            .child(row().child("Show roles").child(div().w(px(190.)).child(
                Select::new(&self.filter).id("permissions-filter").accessibility_label("Show roles").w_full()
            )));
        let line = |action: &'static str, detail: &'static str, cells: PermissionCells| {
            let mut row = div()
                .flex()
                .items_start()
                .w_full()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .w(relative(if compare { 0.48 } else { 0.65 }))
                        .px_2()
                        .py(px(10.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(action))
                        .when(!detail.is_empty(), |d| {
                            d.child(
                                div()
                                    .mt_1()
                                    .text_size(rems(0.84))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(detail),
                            )
                        }),
                );
            for (role, value) in ROLES.into_iter().zip(cells) {
                if compare || selected == role {
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py(px(10.))
                            .when(detail.is_empty(), |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(value),
                    );
                }
            }
            row
        };
        for &(title, entries) in PERMISSION_GROUPS {
            let mut table = div()
                .w_full()
                .when(compare, |d| d.min_w(rems(40.)))
                .child(
                    div()
                        .py_2()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(rems(1.15))
                        .child(title),
                )
                .child(line("Action", "", ROLES));
            for &(action, detail, cells) in entries {
                table = table.child(line(action, detail, cells));
            }
            guide = guide.child(
                div()
                    .id(SharedString::from(format!("permissions-{title}")))
                    .test_support()
                    .role(Role::Table)
                    .aria_label(format!("{title} permissions · {selected}"))
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .overflow_x_scroll()
                    .child(table),
            );
        }
        guide
    }
}
