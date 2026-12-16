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
type Cells = [&'static str; 4];
type Entry = (&'static str, &'static str, Cells);
const ADMIN: Cells = ["Yes", "No", "No", "No"];
const WRITE: Cells = ["Yes", "Yes", "No", "No"];
const AUTHORED: Cells = ["Any author", "Own only", "No", "No"];
const INTERNAL: Cells = ["Yes", "Yes", "Yes", "No"];
const GROUPS: &[(&str, &[Entry])] = &[
    (
        "Boards",
        &[
            (
                "Read main boards",
                "Members and Viewers must also have workspace access: an open workspace, or creator or member of a closed workspace.",
                INTERNAL,
            ),
            (
                "Read private boards",
                "Workspace access still applies. Admin's account role passes both visibility checks.",
                [
                    "Yes",
                    "Creator or subscriber",
                    "Creator or subscriber",
                    "No",
                ],
            ),
            (
                "Read shareable boards",
                "An individual board subscription gives a Guest access even in a closed workspace. It does not open other boards.",
                [
                    "Yes",
                    "Creator or subscriber",
                    "Creator or subscriber",
                    "Subscriber only",
                ],
            ),
            (
                "Create or rename a board",
                "Board ownership or a subscription does not grant the account Admin role required here.",
                ADMIN,
            ),
        ],
    ),
    (
        "Items and updates",
        &[
            (
                "Change an item name",
                "On an accessible active board; assignment and authorship are not required.",
                WRITE,
            ),
            (
                "Change item approval",
                "Changing the approval value requires Admin, even for the item's creator.",
                ADMIN,
            ),
            (
                "Post an update or reply",
                "Applies to a new post on an accessible item.",
                WRITE,
            ),
            (
                "Edit an update or reply",
                "Imported historical posts cannot be edited, even by Admin.",
                AUTHORED,
            ),
        ],
    ),
    (
        "Teams",
        &[
            ("Browse the team directory", "Lists active teams.", INTERNAL),
            (
                "Rename a team",
                "Team ownership is recorded on the team membership; belonging to the team alone is insufficient.",
                ["Yes", "Team owner only", "No", "No"],
            ),
        ],
    ),
    (
        "Views and workflows",
        &[
            (
                "Select a saved view",
                "Changes the signed-in person's selection on an accessible board.",
                ["Yes"; 4],
            ),
            (
                "Edit an author-created view",
                "Author restriction applies to non-preset views. Admin and Member may also edit presets.",
                AUTHORED,
            ),
            (
                "Save a board automation rule",
                "The account role is checked, not rule authorship. An archived or unresolved rule must be restored or resolved before editing.",
                ADMIN,
            ),
        ],
    ),
    (
        "Account and API",
        &[
            (
                "Manage local accounts",
                "Requires a current interactive Admin. You cannot demote, disable or delete yourself.",
                ADMIN,
            ),
            (
                "Create a personal API key",
                "Requires an interactive session. A key acts as its account and cannot manage keys or open the account directory.",
                ["Own only", "Own only", "Own only", "No"],
            ),
        ],
    ),
];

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
        let line = |action: &'static str, detail: &'static str, cells: Cells| {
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
        for &(title, entries) in GROUPS {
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
