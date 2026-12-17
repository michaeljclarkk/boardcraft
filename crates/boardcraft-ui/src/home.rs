//! The reference mobile app's Home (Rise and shine): greeting, Don't Miss, favorites,
//! recently visited and workspaces. Presented only by the mobile shell.
use boardcraft_mobile_edit_client::{EditError, HomeData, HomeDestination, ThemePalette};
use gpui_kit::{
    App, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, TestSupportExt, Window,
    component::{
        ActiveTheme, Disableable,
        button::{Button, ButtonVariants},
        spinner::Spinner,
    },
    div, px, rgb,
};
use std::rc::Rc;
use uuid::Uuid;

const WORKSPACE_PREVIEW_LIMIT: usize = 10;

/// The colors this screen draws with. They are the account's server-side theme
/// preference resolved by the host; the fallback reads the shared Kit theme so
/// the first frame before Home loads still uses the application theme.
#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub background: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub foreground: Hsla,
    pub secondary: Hsla,
    pub accent: Hsla,
    pub selected: Hsla,
    pub outline: Hsla,
    pub link: Hsla,
    pub favorites: Hsla,
    pub favorite_star: Hsla,
    pub art: Hsla,
    pub art_panel: Hsla,
    pub art_row: Hsla,
    pub art_green: Hsla,
    pub art_amber: Hsla,
    pub art_red: Hsla,
}

pub(crate) fn parse(value: &str) -> Hsla {
    let hex = value.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return rgb(0x808080).into();
    }
    u32::from_str_radix(hex, 16)
        .map(|value| rgb(value).into())
        .unwrap_or_else(|_| rgb(0x808080).into())
}

impl Palette {
    pub(crate) fn from_server_screen(theme: &ThemePalette) -> Self {
        Self {
            background: parse(&theme.background),
            ..Self::from_server(theme)
        }
    }

    pub(crate) fn from_server(theme: &ThemePalette) -> Self {
        Self {
            background: parse(&theme.home_background),
            surface: parse(&theme.surface),
            raised: parse(&theme.raised),
            foreground: parse(&theme.foreground),
            secondary: parse(&theme.secondary),
            accent: parse(&theme.accent),
            selected: parse(&theme.selected),
            outline: parse(&theme.outline),
            link: parse(&theme.link),
            favorites: parse(&theme.favorites),
            favorite_star: parse(&theme.favorite_star),
            art: parse(&theme.art),
            art_panel: parse(&theme.art_panel),
            art_row: parse(&theme.art_row),
            art_green: parse(&theme.art_green),
            art_amber: parse(&theme.art_amber),
            art_red: parse(&theme.art_red),
        }
    }

    pub(crate) fn from_theme(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            background: theme.background,
            surface: theme.muted,
            raised: theme.secondary,
            foreground: theme.foreground,
            secondary: theme.muted_foreground,
            accent: theme.primary,
            selected: theme.selection,
            outline: theme.border,
            link: theme.link,
            favorites: theme.primary,
            favorite_star: theme.warning,
            art: theme.primary,
            art_panel: theme.background,
            art_row: theme.border,
            art_green: theme.success,
            art_amber: theme.warning,
            art_red: theme.danger,
        }
    }
}

/// Home's decisions the shell can raise without a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HomeAction {
    DontMiss,
    OpenBoard(Uuid),
    OpenWorkspace(Uuid),
    BrowseWorkspaces,
    SearchWorkspaces,
    BrowseFavorites,
    OpenSettings,
    QuickSearch,
    ToggleFavorite { board: Uuid, favorite: bool },
    Retry,
}

type HomeActionFn = Rc<dyn Fn(&HomeAction, &mut Window, &mut App)>;

/// `HomeView.UpdateGreeting`: the greeting is the reader's local clock hour.
pub(crate) fn greeting_label(hour: Option<u8>) -> &'static str {
    match hour {
        Some(hour) if hour < 12 => "Rise and shine,",
        Some(hour) if hour < 18 => "Good afternoon,",
        Some(_) => "Good evening,",
        None => "Rise and shine,",
    }
}

/// First letter of the first and last whitespace-separated word, upper case.
/// `PersonText.Initials`: "Alex · Owner" is AO, and one word is one letter.
pub(crate) fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let (Some(first), Some(last)) = (words.first(), words.last()) else {
        return "T".into();
    };
    let mut initials = String::new();
    if let Some(character) = first.chars().next().and_then(|c| c.to_uppercase().next()) {
        initials.push(character);
    }
    if words.len() > 1
        && let Some(character) = last.chars().next().and_then(|c| c.to_uppercase().next())
    {
        initials.push(character);
    }
    if initials.is_empty() {
        "T".into()
    } else {
        initials
    }
}

/// The reference shows the transport's message; this port reads one typed error.
pub(crate) fn reason(error: &EditError) -> &'static str {
    match error {
        EditError::PostContent(reason) => reason.message(),
        EditError::SessionRejected => "Your session has ended.",
        EditError::PermissionDenied => "This is no longer available.",
        EditError::Missing => "This is no longer available.",
        EditError::AccessUnavailable => "Access could not be checked. Try again.",
        _ => "Check your connection and try again.",
    }
}

#[derive(IntoElement)]
pub(crate) struct HomeContent {
    data: Option<HomeData>,
    picture: Option<gpui_kit::Div>,
    hour: Option<u8>,
    top_inset: gpui_kit::Pixels,
    palette: Option<Palette>,
    loading: bool,
    message: SharedString,
    retry_favorite: bool,
    saving_favorite: bool,
    scroll: ScrollHandle,
    action: Option<HomeActionFn>,
}

impl HomeContent {
    pub(crate) fn new(data: Option<HomeData>, hour: Option<u8>) -> Self {
        let palette = data.as_ref().map(|data| Palette::from_server(&data.theme));
        Self {
            data,
            hour,
            top_inset: px(0.),
            picture: None,
            palette,
            loading: false,
            message: SharedString::default(),
            retry_favorite: false,
            saving_favorite: false,
            scroll: ScrollHandle::new(),
            action: None,
        }
    }

    pub(crate) fn picture(mut self, picture: Option<gpui_kit::Div>) -> Self {
        self.picture = picture;
        self
    }

    pub(crate) fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// The phone status bar / notch, so the header starts below the system UI.
    pub(crate) fn top_inset(mut self, inset: gpui_kit::Pixels) -> Self {
        self.top_inset = inset;
        self
    }

    pub(crate) fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = message.into();
        self
    }

    pub(crate) fn retry_favorite(mut self, retry_favorite: bool) -> Self {
        self.retry_favorite = retry_favorite;
        self
    }

    pub(crate) fn saving_favorite(mut self, saving_favorite: bool) -> Self {
        self.saving_favorite = saving_favorite;
        self
    }

    pub(crate) fn scroll(mut self, scroll: ScrollHandle) -> Self {
        self.scroll = scroll;
        self
    }

    pub(crate) fn on_action(
        mut self,
        listener: impl Fn(&HomeAction, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(Rc::new(listener));
        self
    }
}

impl RenderOnce for HomeContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.palette.unwrap_or_else(|| Palette::from_theme(cx));
        let (name, initials) = match self.data.as_ref() {
            Some(data) if !data.person_name.trim().is_empty() => {
                (data.person_name.clone(), initials(&data.person_name))
            }
            _ => ("Boardcraft".to_owned(), "B".to_owned()),
        };
        let unread = self.data.as_ref().map_or("— unread".to_owned(), |data| {
            format!("{} unread", data.unread)
        });

        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .px(px(16.))
            .pt(self.top_inset + px(4.))
            .pb(px(112.))
            .child(header(
                p,
                &name,
                self.picture.unwrap_or_else(|| div().child(initials)),
                greeting_label(self.hour),
                self.action.clone(),
            ));
        if self.loading || !self.message.is_empty() {
            column = column.child(feedback(
                p,
                self.loading,
                !self.saving_favorite && !self.message.is_empty(),
                self.message.clone(),
                self.retry_favorite,
                &self.action,
            ));
        }
        column = column.child(dont_miss(p, &unread, &self.action));
        column = column.child(section_card(
            p,
            "mobile-home-favorites",
            "My favorites",
            p.favorites,
            16.,
            [section_arrow(
                p,
                "mobile-home-favorites",
                "Browse favorites",
                HomeAction::BrowseFavorites,
                &self.action,
            )],
            favorites_body(p, self.data.as_ref(), self.saving_favorite, &self.action),
        ));
        column = column.child(section_card(
            p,
            "mobile-home-recent",
            "Recently visited",
            p.raised,
            8.,
            [section_arrow(
                p,
                "mobile-home-recent",
                "Show recent destinations",
                HomeAction::QuickSearch,
                &self.action,
            )],
            recent_body(p, self.data.as_ref(), self.saving_favorite, &self.action),
        ));
        column = column.child(section_card(
            p,
            "mobile-home-workspaces",
            "Workspaces",
            p.raised,
            8.,
            [
                home_button(
                    "mobile-home-workspaces-search".into(),
                    "Search workspaces",
                    HomeAction::SearchWorkspaces,
                    &self.action,
                )
                .size(px(44.))
                .flex_shrink_0()
                .rounded(px(16.))
                .bg(p.surface)
                .text_color(p.foreground)
                .icon(gpui_kit::assets::IconName::Search),
                section_arrow(
                    p,
                    "mobile-home-workspaces",
                    "Browse all workspaces",
                    HomeAction::BrowseWorkspaces,
                    &self.action,
                ),
            ],
            workspaces_body(p, self.data.as_ref(), &self.action),
        ));

        div()
            .id("mobile-home")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(p.background)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(column)
    }
}

fn header(
    p: Palette,
    name: &str,
    picture: gpui_kit::Div,
    greeting: &'static str,
    action: Option<HomeActionFn>,
) -> impl IntoElement {
    let mut profile = div()
        .id("mobile-home-profile")
        .test_support()
        .role(Role::Button)
        .aria_label("Open app settings")
        .flex()
        .items_center()
        .justify_center()
        .size(px(44.))
        .flex_shrink_0()
        .rounded(px(22.))
        .bg(p.selected)
        .text_size(px(21.))
        .font_weight(FontWeight::BOLD)
        .text_color(p.foreground)
        .child(picture);
    if let Some(run) = action.clone() {
        profile = profile.on_click(move |_, window, cx| {
            run(&HomeAction::OpenSettings, window, cx);
        });
    }
    let mut search = Button::new("mobile-home-search")
        .ghost()
        .accessibility_id("mobile-home-search")
        .accessibility_label("Search Boardcraft")
        .size(px(44.))
        .rounded(px(16.))
        .bg(p.surface)
        .text_color(p.foreground)
        .child(
            div()
                .text_size(px(22.))
                .child(gpui_kit::assets::IconName::Search),
        );
    if let Some(run) = action {
        search = search.on_click(move |_, window, cx| {
            run(&HomeAction::QuickSearch, window, cx);
        });
    }
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(64.))
        .child(profile)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .id("mobile-home-greeting")
                        .text_size(px(14.))
                        .text_color(p.secondary)
                        .child(greeting),
                )
                .child(
                    div()
                        .id("mobile-home-name")
                        .test_support()
                        .truncate()
                        .text_size(px(21.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.foreground)
                        .child(name.to_owned()),
                ),
        )
        .child(search)
}

fn feedback(
    p: Palette,
    loading: bool,
    retry: bool,
    message: SharedString,
    retry_favorite: bool,
    action: &Option<HomeActionFn>,
) -> impl IntoElement {
    let mut row = div()
        .id("mobile-home-feedback")
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(32.));
    if loading {
        row = row.child(Spinner::new().color(p.accent));
    }
    row = row.child(
        div()
            .flex_1()
            .min_w_0()
            .text_size(px(13.))
            .text_color(p.secondary)
            .child(message),
    );
    if !retry {
        return row;
    }
    let run = action.clone();
    let retry = div()
        .id("home-retry")
        .test_support()
        .role(Role::Button)
        .aria_label(if retry_favorite {
            "Retry favorite"
        } else {
            "Retry Home"
        })
        .flex()
        .items_center()
        .justify_center()
        .h(px(36.))
        .px(px(12.))
        .rounded(px(8.))
        .bg(p.selected)
        .text_size(px(14.))
        .text_color(p.accent)
        .child(if retry_favorite {
            "Retry favorite"
        } else {
            "Retry"
        });
    let retry = match run {
        Some(run) => retry.on_click(move |_, window, cx| run(&HomeAction::Retry, window, cx)),
        None => retry,
    };
    row.child(retry)
}

fn dont_miss(p: Palette, unread: &str, action: &Option<HomeActionFn>) -> impl IntoElement + use<> {
    home_button(
        "mobile-home-dont-miss".into(),
        format!("Don't Miss, {unread}"),
        HomeAction::DontMiss,
        action,
    )
    .justify_start()
    .h_auto()
    .w_full()
    .gap(px(10.))
    .rounded(px(24.))
    .bg(p.surface)
    .px(px(20.))
    .py(px(16.))
    .child(
        div()
            .text_size(px(23.))
            .font_weight(FontWeight::BOLD)
            .text_color(p.foreground)
            .child("Don't Miss"),
    )
    .child(
        div()
            .flex()
            .rounded(px(8.))
            .bg(p.selected)
            .px(px(7.))
            .py(px(4.))
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(p.link)
                    .child(unread.to_owned()),
            ),
    )
}

fn section_card(
    p: Palette,
    id: &'static str,
    heading: &'static str,
    background: Hsla,
    spacing: f32,
    controls: impl IntoIterator<Item = Button>,
    body: impl IntoElement,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(spacing))
        .rounded(px(30.))
        .bg(background)
        .p(px(20.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(23.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.foreground)
                        .child(heading),
                )
                .children(controls),
        )
        .child(body)
}

fn section_arrow(
    p: Palette,
    section: &'static str,
    label: &'static str,
    event: HomeAction,
    action: &Option<HomeActionFn>,
) -> Button {
    home_button(format!("{section}-browse"), label, event, action)
        .size(px(44.))
        .flex_shrink_0()
        .rounded(px(16.))
        .bg(p.surface)
        .text_color(p.foreground)
        .child(div().text_size(px(28.)).child("→"))
}

fn home_button(
    id: String,
    label: impl Into<SharedString>,
    event: HomeAction,
    action: &Option<HomeActionFn>,
) -> Button {
    let id = SharedString::from(id);
    let button = Button::new(id.clone())
        .ghost()
        .accessibility_id(id)
        .accessibility_label(label)
        .p_0();
    match action.clone() {
        Some(run) => button.on_click(move |_, window, cx| run(&event, window, cx)),
        None => button.disabled(true),
    }
}

fn empty_text(p: Palette, text: &'static str, primary: bool) -> impl IntoElement {
    div()
        .my(px(8.))
        .text_size(px(if primary { 18. } else { 14. }))
        .text_color(if primary { p.foreground } else { p.secondary })
        .child(text)
}

fn favorites_body(
    p: Palette,
    data: Option<&HomeData>,
    saving: bool,
    action: &Option<HomeActionFn>,
) -> impl IntoElement {
    match data {
        None => div()
            .flex()
            .flex_col()
            .child(empty_text(
                p,
                "Your favorite boards will appear here.",
                true,
            ))
            .into_any_element(),
        Some(data) if data.favorites.is_empty() => div()
            .flex()
            .flex_col()
            .child(empty_text(p, "Keep your boards close", true))
            .child(empty_text(
                p,
                "Tap a star beside a recently visited board to add it here.",
                true,
            ))
            .into_any_element(),
        Some(data) => {
            let mut cards = div().flex().gap(px(14.));
            for row in &data.favorites {
                cards = cards.child(favorite_card(p, row, saving, action));
            }
            div()
                .id("mobile-home-favorites-carousel")
                .h(px(120.))
                .overflow_x_scroll()
                .child(cards)
                .into_any_element()
        }
    }
}

fn favorite_card(
    p: Palette,
    row: &HomeDestination,
    saving: bool,
    action: &Option<HomeActionFn>,
) -> impl IntoElement {
    let mut art_rows = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .p(px(8.))
        .bg(p.art_panel);
    for accent in [p.art_green, p.art_amber, p.art_red] {
        art_rows = art_rows.child(
            div()
                .flex()
                .h(px(6.))
                .gap(px(12.))
                .child(div().flex_1().bg(p.art_row))
                .child(div().w(px(36.)).bg(accent)),
        );
    }
    let board = row.board_id;
    let label = format!("Open {}", row.name);
    let graphic = home_button(
        format!("home-art-{board}"),
        label.clone(),
        HomeAction::OpenBoard(board),
        action,
    )
    .h(px(56.))
    .w_full()
    .rounded(px(0.))
    .bg(p.art)
    .child(div().w_full().px(px(16.)).child(art_rows));
    let title = row.name.clone();
    let subtitle = subtitle(row);
    let details = home_button(
        format!("home-card-open-{board}"),
        label,
        HomeAction::OpenBoard(board),
        action,
    )
    .flex_1()
    .min_w_0()
    .h(px(64.))
    .pl(px(12.))
    .child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .child(
                div()
                    .truncate()
                    .text_size(px(18.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.foreground)
                    .child(title),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(p.secondary)
                    .child(subtitle),
            ),
    );
    div()
        .id(SharedString::from(format!("home-favorite-{board}")))
        .test_support()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(184.))
        .h(px(120.))
        .rounded(px(24.))
        .overflow_hidden()
        .bg(p.background)
        .child(graphic)
        .child(
            div()
                .flex()
                .items_center()
                .pr(px(12.))
                .child(details)
                .child(star_button(
                    p,
                    "home-card-star",
                    row.board_id,
                    &row.name,
                    true,
                    !saving,
                    action,
                )),
        )
}

fn recent_body(
    p: Palette,
    data: Option<&HomeData>,
    saving: bool,
    action: &Option<HomeActionFn>,
) -> impl IntoElement {
    match data {
        None => div()
            .child(empty_text(
                p,
                "Connect to load recently visited destinations.",
                false,
            ))
            .into_any_element(),
        Some(data) if data.recent.is_empty() => div()
            .child(empty_text(
                p,
                "The boards and items you open will appear here.",
                false,
            ))
            .into_any_element(),
        Some(data) => {
            let mut rows = div().flex().flex_col();
            for row in data.recent.iter().take(3) {
                let board = row.board_id;
                rows = rows.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(destination_button(
                            p,
                            format!("home-open-{board}"),
                            BoardSymbol::Board,
                            &row.name,
                            &subtitle(row),
                            HomeAction::OpenBoard(board),
                            action,
                        ))
                        .child(star_button(
                            p,
                            "home-star",
                            board,
                            &row.name,
                            row.favorite,
                            !saving,
                            action,
                        )),
                );
            }
            rows.into_any_element()
        }
    }
}

fn workspaces_body(
    p: Palette,
    data: Option<&HomeData>,
    action: &Option<HomeActionFn>,
) -> impl IntoElement {
    match data {
        None => div()
            .child(empty_text(p, "Connect to load your workspaces.", false))
            .into_any_element(),
        Some(data) if data.workspaces.is_empty() => div()
            .child(empty_text(
                p,
                "No workspaces are available for this identity.",
                false,
            ))
            .into_any_element(),
        Some(data) => {
            let mut rows = div().flex().flex_col();
            for workspace in data.workspaces.iter().take(WORKSPACE_PREVIEW_LIMIT) {
                rows = rows.child(destination_button(
                    p,
                    format!("home-workspace-{}", workspace.id),
                    BoardSymbol::Workspace,
                    &workspace.name,
                    "Workspace",
                    HomeAction::OpenWorkspace(workspace.id),
                    action,
                ));
            }
            rows.into_any_element()
        }
    }
}

#[derive(Clone, Copy)]
enum BoardSymbol {
    Board,
    Workspace,
}

impl BoardSymbol {
    fn symbol(self) -> &'static str {
        match self {
            Self::Board => "▤",
            Self::Workspace => "▦",
        }
    }
}

fn destination_tile(p: Palette, symbol: &'static str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(48.))
        .flex_shrink_0()
        .rounded(px(17.))
        .bg(p.surface)
        .text_size(px(28.))
        .text_color(p.accent)
        .child(symbol)
}

fn details(p: Palette, title: &str, subtitle: &str) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(17.))
                .font_weight(FontWeight::BOLD)
                .text_color(p.foreground)
                .whitespace_normal()
                .line_height(px(22.))
                .max_h(px(44.))
                .overflow_hidden()
                .child(title.to_owned()),
        )
        .child(
            div()
                .truncate()
                .text_size(px(12.))
                .text_color(p.secondary)
                .child(subtitle.to_owned()),
        )
}

fn destination_button(
    p: Palette,
    id: String,
    symbol: BoardSymbol,
    title: &str,
    subtitle: &str,
    event: HomeAction,
    action: &Option<HomeActionFn>,
) -> impl IntoElement {
    home_button(id, format!("Open {title}"), event, action)
        .flex_1()
        .min_w_0()
        .gap(px(10.))
        .py(px(4.))
        .min_h(px(56.))
        .h_auto()
        .child(destination_tile(p, symbol.symbol()))
        .child(details(p, title, subtitle))
}

fn star_button(
    p: Palette,
    section: &'static str,
    board: Uuid,
    name: &str,
    favorite: bool,
    enabled: bool,
    action: &Option<HomeActionFn>,
) -> impl IntoElement {
    let (label, glyph, tint) = if favorite {
        (
            format!("Remove {name} from favorites"),
            "★",
            p.favorite_star,
        )
    } else {
        (format!("Add {name} to favorites"), "☆", p.secondary)
    };
    home_button(
        format!("{section}-{board}"),
        label,
        HomeAction::ToggleFavorite {
            board,
            favorite: !favorite,
        },
        action,
    )
    .disabled(!enabled || action.is_none())
    .w(px(44.))
    .h(px(48.))
    .flex_shrink_0()
    .text_color(tint)
    .child(div().text_size(px(26.)).child(glyph))
}

fn subtitle(row: &HomeDestination) -> String {
    format!("{} · {}", row.name, row.workspace_name)
}
