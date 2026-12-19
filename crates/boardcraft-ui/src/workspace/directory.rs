//! Teams and administration share the same retained directory on every presentation.
mod ownership;
mod permissions;
use super::*;
use DirectoryAction as Action;
use TeamChange as Change;
use boardcraft_client::teams::*;
use gpui_kit::{
    AnyElement, Div, ListSizingBehavior, Pixels, Size, WeakEntity,
    assets::IconName,
    component::{VirtualListScrollHandle, checkbox::Checkbox, v_virtual_list},
    size,
};

impl Workspace {
    pub(super) fn load_my_teams(&mut self, cx: &mut Context<Self>) {
        self.settings.teams_message = "Loading your teams…".into();
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let mut teams = Vec::new();
            let mut message = String::new();
            loop {
                let offset = teams.len();
                match services
                    .directory(DirectoryRequest {
                        query: DirectoryQuery {
                            mine: true,
                            offset,
                            ..Default::default()
                        },
                        action: None,
                    })
                    .await
                {
                    Ok(page) if page.error.is_none() => {
                        teams.extend(page.teams.into_iter().map(|t| (t.id, t.name, t.avatar)));
                        if teams.len() >= page.total || teams.len() == offset {
                            break;
                        }
                    }
                    _ => {
                        message = "Teams could not be loaded. Retry.".into();
                        break;
                    }
                }
            }
            _ = this.update(cx, |v, cx| {
                if message.is_empty() {
                    v.settings.my_teams = teams;
                }
                v.settings.teams_message = message;
                cx.notify();
            });
        })
        .detach();
    }
    pub fn dismiss_directory(&mut self, cx: &mut Context<Self>) {
        if self.desktop.settings_open {
            self.desktop.settings_open = false;
            self.settings.profile_title.dismiss();
            self.dismiss_personal_editors();
            self.settings.section = SettingsSection::Main;
        }
        self.api_keys = None;
        self.directory = None;
        cx.notify();
    }
    pub fn open_teams(&mut self, team: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::TeamsChanged(Some(team)));
        self.show_directory(
            DirectoryQuery {
                team,
                ..Default::default()
            },
            false,
            window,
            cx,
        );
    }
    pub fn open_ownership(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::OwnershipChanged(true));
        self.show_directory(
            DirectoryQuery {
                users: true,
                ownership: true,
                ..Default::default()
            },
            false,
            window,
            cx,
        );
    }
    pub fn open_permissions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::PermissionsChanged(true));
        self.show_directory(
            DirectoryQuery {
                users: true,
                permissions: true,
                ..Default::default()
            },
            false,
            window,
            cx,
        );
    }
    pub fn open_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::SessionsChanged(true));
        self.show_directory(
            DirectoryQuery {
                users: true,
                ..Default::default()
            },
            true,
            window,
            cx,
        );
    }
    pub fn open_users(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::UsersChanged(true));
        self.show_directory(
            DirectoryQuery {
                users: true,
                ..Default::default()
            },
            false,
            window,
            cx,
        );
    }
    fn show_directory(
        &mut self,
        query: DirectoryQuery,
        sessions: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.api_keys = None;
        self.desktop.account_open = false;
        let owner = cx.weak_entity();

        self.directory = Some(cx.new(|cx| {
            Directory::new(
                owner,
                self.session.clone(),
                self.services.clone(),
                query,
                sessions,
                self.presentation.is_touch(),
                w,
                cx,
            )
        }));
        cx.notify();
    }
}

#[derive(Clone)]
enum Editor {
    User(Option<ManagedUser>),
    Team,
    Add,
    Share(String),
    Confirm(String, Action),
    Access(String),
}

pub(super) struct Directory {
    owner: WeakEntity<Workspace>,
    parent: Option<Entity<Directory>>,
    session: Session,
    services: Rc<dyn WorkspaceTransport>,
    mobile: bool,
    sessions: bool,
    ownership: Option<ownership::OwnerForm>,
    permissions: Option<permissions::Guide>,
    expanded: &'static str,
    sidebar_open: bool,
    focus: FocusHandle,
    query: DirectoryQuery,
    page: DirectoryPage,
    search: Entity<InputState>,
    filter: Entity<InputState>,
    add_search: Entity<InputState>,
    body_scroll: gpui_kit::ScrollHandle,
    session_scroll: VirtualListScrollHandle,
    session_header_height: Option<f32>,
    users_scroll: VirtualListScrollHandle,
    users_header_height: Option<f32>,
    users_footer_height: Option<f32>,
    people_scroll: VirtualListScrollHandle,
    teams_scroll: VirtualListScrollHandle,
    teams_header_height: Option<f32>,
    teams_footer_height: Option<f32>,
    teams_detail_scroll: VirtualListScrollHandle,
    detail_row_heights: Rc<std::cell::RefCell<std::collections::HashMap<(u64, u64), f32>>>,
    name: Entity<InputState>,
    email: Entity<InputState>,
    password: Entity<InputState>,
    editor: Option<Editor>,
    role: String,
    active: bool,
    content: bool,
    mail: bool,
    menu: bool,
    draft: Option<Action>,
    submitted: bool,
    review: Option<TeamSummary>,
    saved: Option<String>,
    writing: bool,
    storage_error: bool,
    error: String,
    notice: String,
    busy: bool,
    loading: bool,
    generation: u64,
    _events: Vec<Subscription>,
}
fn row() -> Div {
    div().flex().items_center().flex_wrap().gap_2().min_w_0()
}
fn col() -> Div {
    div().flex().flex_col().min_w_0().gap_2()
}
fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}
fn role_name(role: &str) -> &'static str {
    match role {
        "owner" => "Admin",
        "viewer" => "Viewer",
        "guest" => "Guest",
        _ => "Member",
    }
}
fn button(
    cx: &Context<Directory>,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    run: impl Fn(&mut Directory, &mut Window, &mut Context<Directory>) + 'static,
) -> Button {
    let id: SharedString = id.into();
    Button::new(id.clone())
        .accessibility_id(id)
        .label(label.into())
        .on_click(cx.listener(move |view, _, w, cx| {
            if !view.busy {
                run(view, w, cx);
                cx.notify();
            }
        }))
}

#[derive(Clone, Copy)]
enum SessionRow {
    Header,
    Row(usize),
    Footer,
}

#[derive(Clone, Copy)]
enum UsersRow {
    Header,
    Row(usize),
    Footer,
}

#[derive(Clone, Copy)]
enum PeopleRow {
    Create(usize),
    Add(usize),
    Empty,
}

#[derive(Clone, Copy)]
enum TeamNavRow {
    Header,
    Team(usize),
    Footer,
}

#[derive(Clone, Copy)]
enum DetailRow {
    Back,
    EmptySelection,
    Unavailable,
    Prefix,
    Deleted,
    ContentEmpty,
    Board(usize),
    AddHeading,
    Subscribe(usize),
    ContentNote,
    UsersToolbar,
    LastRequest,
    MemberHeader,
    Member(usize),
    NoMembers,
    LastOwnerNote,
    RequestsHeading,
    Request(usize),
}

impl DetailRow {
    fn code(self) -> u64 {
        let (variant, index): (u64, usize) = match self {
            DetailRow::Back => (0, 0),
            DetailRow::EmptySelection => (1, 0),
            DetailRow::Unavailable => (2, 0),
            DetailRow::Prefix => (3, 0),
            DetailRow::Deleted => (4, 0),
            DetailRow::ContentEmpty => (5, 0),
            DetailRow::Board(index) => (6, index),
            DetailRow::AddHeading => (7, 0),
            DetailRow::Subscribe(index) => (8, index),
            DetailRow::ContentNote => (9, 0),
            DetailRow::UsersToolbar => (10, 0),
            DetailRow::LastRequest => (11, 0),
            DetailRow::MemberHeader => (12, 0),
            DetailRow::Member(index) => (13, index),
            DetailRow::NoMembers => (14, 0),
            DetailRow::LastOwnerNote => (15, 0),
            DetailRow::RequestsHeading => (16, 0),
            DetailRow::Request(index) => (17, index),
        };
        (variant << 32) | index as u64
    }

    fn fallback(self) -> f32 {
        match self {
            DetailRow::Back => 40.,
            DetailRow::EmptySelection => 90.,
            DetailRow::Unavailable => 30.,
            DetailRow::Prefix => 360.,
            DetailRow::Deleted => 110.,
            DetailRow::ContentEmpty => 90.,
            DetailRow::Board(_) => 52.,
            DetailRow::AddHeading => 40.,
            DetailRow::Subscribe(_) => 40.,
            DetailRow::ContentNote => 30.,
            DetailRow::UsersToolbar => 70.,
            DetailRow::LastRequest => 30.,
            DetailRow::MemberHeader => 30.,
            DetailRow::Member(_) => 110.,
            DetailRow::NoMembers => 30.,
            DetailRow::LastOwnerNote => 30.,
            DetailRow::RequestsHeading => 40.,
            DetailRow::Request(_) => 60.,
        }
    }

    fn trailing_gap(self) -> f32 {
        match self {
            DetailRow::Back => 8.,
            DetailRow::EmptySelection => 0.,
            _ => 16.,
        }
    }
}

fn directory_text_width(window: &Window, text: &str, font_size: f32, weight: FontWeight) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    f32::from(
        window
            .text_system()
            .shape_line(
                SharedString::from(text.to_owned()),
                px(font_size),
                &[run],
                None,
            )
            .width,
    )
}

fn directory_flow_height(items: &[(f32, f32)], width: f32, gap: f32) -> f32 {
    let mut lines: Vec<f32> = Vec::new();
    let mut current_width = 0f32;
    let mut current_height = 0f32;
    let mut any = false;
    for (item_width, item_height) in items {
        if any && current_width + gap + item_width > width {
            lines.push(current_height);
            current_width = *item_width;
            current_height = *item_height;
        } else {
            if any {
                current_width += gap;
            }
            current_width += item_width;
            current_height = current_height.max(*item_height);
        }
        any = true;
    }
    if any {
        lines.push(current_height);
    }
    lines.iter().sum::<f32>() + gap * lines.len().saturating_sub(1) as f32
}

fn directory_text_lines(
    window: &Window,
    text: &str,
    font_size: f32,
    weight: FontWeight,
    width: f32,
) -> usize {
    if text.is_empty() {
        return 1;
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            px(font_size),
            &[run],
            Some(px(width.max(1.))),
            None,
        )
        .map(|lines| {
            lines
                .iter()
                .map(|line| line.wrap_boundaries.len() + 1)
                .sum::<usize>()
                .max(1)
        })
        .unwrap_or(1)
}

impl Directory {
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn new(
        owner: WeakEntity<Workspace>,
        session: Session,
        services: Rc<dyn WorkspaceTransport>,
        query: DirectoryQuery,
        sessions: bool,
        mobile: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(w, cx).placeholder(if sessions {
                "Username or email"
            } else if query.users {
                "Search username or email"
            } else {
                "Search teams"
            })
        });
        let filter = cx.new(|cx| InputState::new(w, cx).placeholder("Search by name or email"));
        let add_search = cx.new(|cx| InputState::new(w, cx).placeholder("Search name"));
        let name = cx.new(|cx| InputState::new(w, cx));
        let email = cx.new(|cx| InputState::new(w, cx));
        let password = cx.new(|cx| InputState::new(w, cx).masked(true));
        let events = vec![
            cx.observe_window_activation(w, |d, w, cx| {
                if w.is_window_active() && !d.busy && !d.loading {
                    d.load(None, w, cx);
                }
            }),
            cx.subscribe_in(&search, w, |d, _, e, w, cx| match e {
                InputEvent::PressEnter { .. } => d.search(w, cx),
                InputEvent::Change if !d.query.users => d.search(w, cx),
                _ => (),
            }),
            cx.subscribe_in(&filter, w, |_, _, _: &InputEvent, _, cx| cx.notify()),
            cx.subscribe_in(&add_search, w, |d, _, e, w, cx| {
                if matches!(e, InputEvent::Change) && matches!(d.editor, Some(Editor::Add)) {
                    d.load(None, w, cx);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&name, w, |d, _, e, _, cx| {
                if matches!(e, InputEvent::Change) && matches!(d.editor, Some(Editor::Team)) {
                    let value = d.name.read(cx).value().to_string();
                    if d.submitted {
                        return;
                    }
                    if let Some(
                        Action::CreateTeam { name, .. }
                        | Action::ChangeTeam {
                            change: Change::Edit { name, .. },
                            ..
                        },
                    ) = &mut d.draft
                    {
                        *name = value;
                        d.persist(cx);
                    }
                    cx.notify();
                }
            }),
            cx.subscribe_in(&password, w, |d, _, e, w, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    d.save(w, cx);
                }
            }),
        ];
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let mut view = Self {
            owner,
            parent: None,
            session,
            services,
            mobile,
            sessions,
            ownership: None,
            permissions: query.permissions.then(|| permissions::Guide::new(w, cx)),
            expanded: if query.permissions {
                "Permissions"
            } else if sessions {
                "Security"
            } else {
                "Directory"
            },
            sidebar_open: false,
            focus,
            query,
            page: Default::default(),
            search,
            filter,
            add_search,
            body_scroll: gpui_kit::ScrollHandle::new(),
            session_scroll: VirtualListScrollHandle::new(),
            session_header_height: None,
            users_scroll: VirtualListScrollHandle::new(),
            users_header_height: None,
            users_footer_height: None,
            people_scroll: VirtualListScrollHandle::new(),
            teams_scroll: VirtualListScrollHandle::new(),
            teams_header_height: None,
            teams_footer_height: None,
            teams_detail_scroll: VirtualListScrollHandle::new(),
            detail_row_heights: Rc::new(std::cell::RefCell::new(std::collections::HashMap::new())),
            name,
            email,
            password,
            editor: None,
            role: String::new(),
            active: true,
            content: false,
            mail: false,
            menu: false,
            draft: None,
            submitted: false,
            review: None,
            saved: None,
            writing: false,
            storage_error: false,
            error: String::new(),
            notice: String::new(),
            busy: false,
            loading: false,
            generation: 0,
            _events: events,
        };
        view.load(None, w, cx);
        view
    }
    fn search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.body_scroll.set_offset(Default::default());
        self.users_scroll.set_offset(Default::default());
        self.session_scroll.set_offset(Default::default());
        self.teams_scroll.set_offset(Default::default());
        self.query.search = self.search.read(cx).value().to_string();
        self.query.offset = 0;
        self.load(None, w, cx);
    }
    fn load(&mut self, action: Option<Action>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        self.busy = action.is_some();
        self.loading = true;
        self.error.clear();
        self.notice.clear();
        let mut query = self.query.clone();
        match &action {
            Some(Action::CreateTeam { id, .. }) => {
                query.team = Some(*id);
                query.deleted = false;
            }
            Some(Action::ChangeTeam {
                change: Change::Delete | Change::Restore,
                ..
            }) => query.team = None,
            Some(Action::ChangeTeam { id, .. }) => query.team = Some(*id),
            Some(Action::RequestJoin { team, .. } | Action::ResolveJoin { team, .. }) => {
                query.team = Some(*team)
            }
            _ => (),
        }
        let request = self.services.directory(DirectoryRequest {
            query: query.clone(),
            action: action.clone(),
        });
        cx.spawn_in(w, async move |this, cx| {
            let response = request.await;
            _ = this.update_in(cx, |d, w, cx| {
                if generation != d.generation {
                    return;
                }
                d.busy = false;
                d.loading = false;
                if d.query.ownership {
                    d.accept_ownership(response, w, cx);
                    return;
                }
                match response {
                    Ok(page) if page.error.is_none() => {
                        let first = d.page.current.is_nil();
                        d.page = page;
                        d.query = query;
                        if d.query.users {
                            d.query.offset =
                                d.query.offset.min(d.page.total.saturating_sub(1) / 50 * 50);
                        }
                        if !d.query.users {
                            let owner = d.owner.clone();
                            let id = d.query.team;
                            cx.defer(move |cx| {
                                _ = owner.update(cx, |_, cx| {
                                    cx.emit(WorkspaceEvent::TeamsChanged(Some(id)))
                                });
                            });
                        }
                        if first && !d.query.users {
                            d.restore(cx);
                        }
                        if let Some(action) = action {
                            d.notice = match (&action, &d.editor) {
                                (Action::EndSessions { .. }, Some(Editor::Confirm(name, _))) => {
                                    let count = d.page.ended_sessions.unwrap_or_default();
                                    format!(
                                        "Ended {count} {} for {name}.",
                                        if count == 1 { "session" } else { "sessions" }
                                    )
                                }
                                (Action::SaveUser { username, .. }, _) => {
                                    format!("Saved {username}.")
                                }
                                (Action::DeleteUser { .. }, Some(Editor::Confirm(name, _))) => {
                                    format!("Deleted {name}.")
                                }
                                (Action::RequestJoin { .. }, _) => {
                                    "Membership request submitted.".into()
                                }
                                _ => String::new(),
                            };
                            d.dismiss(w, cx);
                            if !d.query.users {
                                d.submitted = false;
                                d.draft = None;
                                d.persist(cx);
                            }
                            let owner = d.owner.clone();
                            cx.defer_in(w, move |_, w, cx| {
                                _ = owner.update(cx, |v, cx| {
                                    v.refresh(w, cx);
                                    if v.settings_visible() {
                                        v.load_my_teams(cx);
                                    }
                                });
                            });
                        }
                    }
                    Ok(page) => {
                        d.error = page.error.unwrap_or_default();
                        if d.sessions && action.is_some() && !d.error.starts_with("ACCESS:") {
                            let notice = std::mem::take(&mut d.error);
                            d.dismiss(w, cx);
                            d.load(None, w, cx);
                            d.notice = notice;
                        }
                        if d.error.starts_with("ACCESS:") {
                            d.page = Default::default();
                            d.dismiss(w, cx);
                        }
                    }
                    Err(EditError::SessionRejected) => {
                        let owner = d.owner.clone();
                        cx.defer(move |cx| {
                            _ = owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                        });
                    }
                    Err(_) if d.sessions && action.is_some() => {
                        d.dismiss(w, cx);
                        d.load(None, w, cx);
                        d.notice =
                            "Could not confirm the result. Review the refreshed session count."
                                .into();
                    }
                    Err(error) => d.error = home::reason(&error).to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn restore(&mut self, cx: &mut Context<Self>) {
        let key = format!("teams:{}", self.page.current);
        let session = self.session.clone();
        self.writing = true;
        cx.spawn(async move |this, cx| {
            let result = session.read_label_draft(key).await;
            _ = this.update(cx, |d, cx| {
                d.writing = false;
                match result {
                    Ok(raw) => {
                        d.saved = raw;
                        if let Some(raw) = &d.saved {
                            let restored =
                                serde_json::from_str::<(bool, Action)>(raw).or_else(|_| {
                                    serde_json::from_str(raw).map(|action| (false, action))
                                });
                            let parsed = restored.map(|(submitted, action)| {
                                d.submitted =
                                    submitted && matches!(action, Action::CreateTeam { .. });
                                action
                            });
                            match parsed {
                                Ok(
                                    action @ (Action::CreateTeam { .. }
                                    | Action::ChangeTeam { .. }
                                    | Action::RequestJoin { .. }
                                    | Action::ResolveJoin { .. }),
                                ) if d.draft.is_none() => d.draft = Some(action),
                                _ => d.storage_error = true,
                            }
                        }
                    }
                    Err(()) => d.storage_error = true,
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn persist(&mut self, cx: &mut Context<Self>) {
        if self.writing || self.storage_error || self.query.users {
            return;
        }
        let wanted = self
            .draft
            .as_ref()
            .and_then(|d| serde_json::to_string(&(self.submitted, d)).ok());
        if self.saved == wanted {
            return;
        }
        self.writing = true;
        let session = self.session.clone();
        let key = format!("teams:{}", self.page.current);
        let previous = self.saved.clone();
        cx.spawn(async move |this, cx| {
            let written = session
                .update_label_draft(key, previous, wanted.clone())
                .await
                == Ok(true);
            _ = this.update(cx, |d, cx| {
                d.writing = false;
                if written {
                    d.saved = wanted;
                    d.persist(cx);
                } else {
                    d.storage_error = true;
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.review = None;
        self.editor = None;
        self.menu = false;
        self.query.inspect = None;
        self.password.update(cx, |s, cx| s.set_value("", w, cx));
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub(super) fn back(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.editor.is_some() || self.menu {
            self.error.clear();
            self.dismiss(w, cx);
        } else if self.sidebar_open {
            self.sidebar_open = false;
            cx.notify();
        } else if self.mobile && self.query.team.is_some() {
            self.select(None, w, cx);
        } else {
            let parent = self.parent.take();
            let sessions = self.sessions;
            let permissions = self.query.permissions;
            let ownership = self.query.ownership;
            let teams = !self.query.users;
            let owner = self.owner.clone();
            cx.defer_in(w, move |_, w, cx| {
                _ = owner.update(cx, |v, cx| {
                    if parent.is_none() {
                        if ownership {
                            cx.emit(WorkspaceEvent::OwnershipChanged(false));
                        } else if permissions {
                            cx.emit(WorkspaceEvent::PermissionsChanged(false));
                        } else if sessions {
                            cx.emit(WorkspaceEvent::SessionsChanged(false));
                        } else if teams {
                            cx.emit(WorkspaceEvent::TeamsChanged(None));
                        } else {
                            cx.emit(WorkspaceEvent::UsersChanged(false));
                        }
                    }
                    v.directory = parent;
                    if let Some(previous) = &v.directory {
                        cx.emit(WorkspaceEvent::UsersChanged(true));
                        previous.update(cx, |d, cx| {
                            d.focus.focus(w, cx);
                            d.load(None, w, cx);
                        });
                    } else {
                        v.focus.focus(w, cx);
                    }
                    cx.notify();
                });
            });
        }
    }
    fn select(&mut self, id: Option<Uuid>, w: &mut Window, cx: &mut Context<Self>) {
        self.query.team = id;
        self.teams_detail_scroll.set_offset(Default::default());
        self.menu = false;
        self.content = false;
        self.filter.update(cx, |s, cx| s.set_value("", w, cx));
        self.load(None, w, cx);
    }
    fn edit_user(&mut self, user: Option<ManagedUser>, w: &mut Window, cx: &mut Context<Self>) {
        self.error.clear();
        self.notice.clear();
        self.active = user.as_ref().is_none_or(|u| u.active);
        self.role = user.as_ref().map_or("member", |u| &u.role).to_owned();
        self.email.update(cx, |s, cx| {
            s.set_value(
                user.as_ref().map(|u| u.email.clone()).unwrap_or_default(),
                w,
                cx,
            )
        });
        self.name.update(cx, |s, cx| {
            s.set_value(
                user.as_ref()
                    .map(|u| u.username.clone())
                    .unwrap_or_default(),
                w,
                cx,
            );
            s.focus(w, cx)
        });
        self.editor = Some(Editor::User(user));
    }
    fn edit_team(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        self.menu = false;
        self.error.clear();
        match &action {
            Action::CreateTeam { name, .. }
            | Action::ChangeTeam {
                change: Change::Edit { name, .. },
                ..
            } => {
                self.editor = Some(Editor::Team);
                self.filter.update(cx, |s, cx| s.set_value("", w, cx));
                self.name.update(cx, |s, cx| {
                    s.set_value(name.clone(), w, cx);
                    s.focus(w, cx);
                });
            }
            _ => {
                self.editor = Some(Editor::Confirm(
                    action_name(&action, &self.page),
                    action.clone(),
                ))
            }
        }
        self.draft = Some(action);
        self.persist(cx);
    }
    fn review_creation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Action::CreateTeam { id, .. }) = self.draft else {
            return;
        };
        let request = self.services.directory(DirectoryRequest {
            query: DirectoryQuery {
                team: Some(id),
                ..Default::default()
            },
            action: None,
        });
        self.busy = true;
        cx.spawn_in(w,async move|this,cx|{
            let result=request.await;
            _=this.update_in(cx,|d,w,cx|{
                d.busy=false;
                match result{
                    Ok(page) if page.detail.is_some()=>{
                        d.submitted=false;d.draft=None;d.persist(cx);d.dismiss(w,cx);d.query.deleted=false;
                        d.select(Some(id),w,cx);
                    }
                    Ok(page) if page.error.as_deref().is_none_or(|e|e.starts_with("This team is unavailable"))=>{
                        d.submitted=false;d.persist(cx);
                        d.error="No active team was found for this creation identity. You may correct the draft and submit it again.".into();
                    }
                    Ok(page)=>d.error=page.error.unwrap_or_default(),
                    Err(e)=>d.error=home::reason(&e).to_owned()
                }
                cx.notify();
            });
        }).detach();
    }
    fn review_latest(&mut self, cx: &mut Context<Self>) {
        let Some((id, _)) = self.revision() else {
            return;
        };
        let query = DirectoryQuery {
            team: Some(id),
            deleted: matches!(
                self.draft,
                Some(Action::ChangeTeam {
                    change: Change::Restore,
                    ..
                })
            ),
            ..Default::default()
        };
        let request = self.services.directory(DirectoryRequest {
            query,
            action: None,
        });
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let result = request.await;
            _ = this.update(cx, |d, cx| {
                d.busy = false;
                match result {
                    Ok(page) if page.error.is_none() => {
                        d.review = page.detail.map(|detail| detail.team)
                    }
                    Ok(page) => d.error = page.error.unwrap_or_default(),
                    Err(error) => d.error = home::reason(&error).to_owned(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn revision(&self) -> Option<(Uuid, i32)> {
        match self.draft.as_ref()? {
            Action::ChangeTeam { id, revision, .. }
            | Action::ResolveJoin {
                team: id, revision, ..
            } => Some((*id, *revision)),
            _ => None,
        }
    }
    fn retry_reviewed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(team) = self.review.take() else {
            return;
        };
        let Some(mut action) = self.draft.clone() else {
            return;
        };
        if let Action::ChangeTeam { revision, .. } | Action::ResolveJoin { revision, .. } =
            &mut action
        {
            *revision = team.revision;
            self.edit_team(action, w, cx);
            self.save(w, cx);
        }
    }
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || (self.query.users && self.error.starts_with("CONFLICT:")) {
            return;
        }
        let action = match &self.editor {
            Some(Editor::User(user)) => Action::SaveUser {
                id: user.as_ref().map(|u| u.id),
                revision: user.as_ref().map_or(0, |u| u.revision),
                username: self.name.read(cx).value().to_string(),
                email: self.email.read(cx).value().to_string(),
                role: self.role.clone(),
                active: self.active,
                password: self.password.read(cx).value().to_string(),
            },
            Some(Editor::Team) => {
                let Some(mut action) = self.draft.clone() else {
                    return;
                };
                if let Action::CreateTeam { name, .. }
                | Action::ChangeTeam {
                    change: Change::Edit { name, .. },
                    ..
                } = &mut action
                {
                    *name = self.name.read(cx).value().to_string();
                }
                action
            }
            Some(Editor::Confirm(_, action)) => action.clone(),
            _ => return,
        };
        if matches!(action, Action::CreateTeam { .. }) {
            self.submitted = true;
            self.draft = Some(action.clone());
            self.persist(cx);
        }
        self.load(Some(action), w, cx);
    }
}

impl Directory {
    fn roles(&self, editor: bool, locked: bool, cx: &Context<Self>) -> Div {
        let current = if editor { &self.role } else { &self.query.role };
        let label = if current.is_empty() {
            "All roles"
        } else {
            role_name(current)
        };
        let weak = cx.weak_entity();
        row().child(
            Button::new(if editor { "user-role" } else { "filter-role" })
                .label(label.to_string())
                .icon(IconName::ChevronDown)
                .accessibility_label(if editor { "Role" } else { "Filter by role" })
                .disabled(locked || self.busy)
                .dropdown_menu(move |mut menu, _, _| {
                    for role in ["", "owner", "member", "viewer", "guest"] {
                        if editor && role.is_empty() {
                            continue;
                        }
                        let weak = weak.clone();
                        menu = menu.item(
                            PopupMenuItem::new(if role.is_empty() {
                                "All roles"
                            } else {
                                role_name(role)
                            })
                            .on_click(move |_, w, cx| {
                                _ = weak.update(cx, |d, cx| {
                                    if d.busy {
                                        return;
                                    }
                                    if editor {
                                        d.role = role.into();
                                        cx.notify();
                                    } else {
                                        d.query.role = role.into();
                                        d.query.offset = 0;
                                        d.load(None, w, cx);
                                    }
                                });
                            }),
                        );
                    }
                    menu
                }),
        )
    }
    fn pages(&self, cx: &Context<Self>) -> Div {
        row()
            .child(
                button(cx, "previous", "Previous", |d, w, cx| {
                    d.query.offset = d.query.offset.saturating_sub(50);
                    d.body_scroll.set_offset(Default::default());
                    d.users_scroll.set_offset(Default::default());
                    d.session_scroll.set_offset(Default::default());
                    d.teams_scroll.set_offset(Default::default());
                    d.load(None, w, cx)
                })
                .ghost()
                .disabled(self.loading || self.query.offset == 0),
            )
            .child(
                button(cx, "next", "Next", |d, w, cx| {
                    d.query.offset += 50;
                    d.body_scroll.set_offset(Default::default());
                    d.users_scroll.set_offset(Default::default());
                    d.session_scroll.set_offset(Default::default());
                    d.teams_scroll.set_offset(Default::default());
                    d.load(None, w, cx)
                })
                .ghost()
                .disabled(self.loading || self.query.offset + 50 >= self.page.total),
            )
    }
    fn session_header(&self, cx: &Context<Self>) -> AnyElement {
        let mut header = col()
            .p_4()
            .gap_3()
            .child("Sessions are saved sign-ins, not a count of people currently online. Ending them requires the account to sign in again. Personal API keys are unaffected.")
            .child(
                row()
                    .child(
                        div()
                            .min_w(px(140.))
                            .flex_1()
                            .child(Input::new(&self.search)),
                    )
                    .child(button(cx, "session-search", "Search", |d, w, cx| {
                        d.search(w, cx)
                    }))
                    .child(button(cx, "session-refresh", "Refresh", |d, w, cx| {
                        d.load(None, w, cx)
                    })),
            );
        if !(self.loading || !self.error.is_empty()) {
            if self.page.users.is_empty() {
                header = header.child("No matching accounts.");
            } else {
                header = header
                    .child(format!(
                        "{}–{} of {} accounts",
                        self.query.offset + 1,
                        self.query.offset + self.page.users.len(),
                        self.page.total
                    ))
                    .child(row().font_weight(FontWeight::SEMIBOLD).children(
                        ["Account", "Sessions", "Action"].map(|s| div().flex_1().child(s)),
                    ));
            }
        }
        let weak = cx.weak_entity();
        let measured = self.session_header_height;
        header
            .on_prepaint(move |bounds, _, cx| {
                let height = f32::from(bounds.size.height);
                if measured.is_none_or(|current| (current - height).abs() > 0.5) {
                    let _ = weak.update(cx, |view, cx| {
                        if view
                            .session_header_height
                            .is_none_or(|current| (current - height).abs() > 0.5)
                        {
                            view.session_header_height = Some(height);
                            cx.notify();
                        }
                    });
                }
            })
            .into_any_element()
    }

    fn session_row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let Some(user) = self.page.users.get(index) else {
            return div().into_any_element();
        };
        let id = user.id;
        let revision = user.revision;
        let name = user.username.clone();
        let mut action = div().flex_1();
        if id == self.page.current {
            action = action.child("Your account");
        } else if user.session_count == 0 {
            action = action.child("—");
        } else {
            action = action.child(
                button(
                    cx,
                    format!("end-sessions-{id}"),
                    "End sessions",
                    move |d, _, _| {
                        d.notice.clear();
                        d.editor = Some(Editor::Confirm(
                            name.clone(),
                            Action::EndSessions {
                                id,
                                revision,
                                confirmed: true,
                            },
                        ));
                    },
                )
                .accessibility_label(format!("End all sessions for {}", user.username)),
            );
        }
        row()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().child(format!(
                "{}{}",
                user.username,
                if user.active { "" } else { " · Disabled" }
            )))
            .child(div().flex_1().child(user.session_count.to_string()))
            .child(action)
            .into_any_element()
    }

    fn session_row_height(&self, window: &Window, content_width: f32, user: &ManagedUser) -> f32 {
        let cell_width = ((content_width - 16.) / 3.).max(20.);
        let account = format!(
            "{}{}",
            user.username,
            if user.active { "" } else { " · Disabled" }
        );
        let mut max_cell =
            directory_text_lines(window, &account, 14., FontWeight::NORMAL, cell_width) as f32
                * 23.;
        let sessions = user.session_count.to_string();
        max_cell = max_cell.max(
            directory_text_lines(window, &sessions, 14., FontWeight::NORMAL, cell_width) as f32
                * 23.,
        );
        if user.id != self.page.current && user.session_count != 0 {
            max_cell = max_cell.max(32.);
        } else {
            max_cell = max_cell.max(23.);
        }
        max_cell + 16. + 1.
    }

    fn session_list(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds_width = f32::from(self.session_scroll.bounds().size.width);
        let mut content_width = if bounds_width > 32. {
            bounds_width - 32.
        } else {
            0.
        };
        if content_width <= 0. {
            content_width = (f32::from(window.viewport_size().width) - 240.).max(120.);
            cx.notify();
        }
        let has_rows = !(self.loading || !self.error.is_empty()) && !self.page.users.is_empty();
        let mut rows: Vec<(SessionRow, f32)> = Vec::new();
        rows.push((
            SessionRow::Header,
            self.session_header_height.unwrap_or(260.) + if has_rows { 12. } else { 0. },
        ));
        if has_rows {
            for (index, user) in self.page.users.iter().enumerate() {
                rows.push((
                    SessionRow::Row(index),
                    self.session_row_height(window, content_width, user) + 12.,
                ));
            }
            rows.push((SessionRow::Footer, 32.));
        }
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            rows.iter()
                .map(|(_, height)| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let kinds: Rc<Vec<SessionRow>> = Rc::new(rows.iter().map(|(kind, _)| *kind).collect());
        let list = v_virtual_list(
            cx.entity(),
            "directory-sessions-list",
            sizes,
            move |this, visible, _window, cx| {
                visible
                    .filter_map(|index| {
                        let kind = *kinds.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content: AnyElement = match kind {
                            SessionRow::Header => this.session_header(cx),
                            SessionRow::Row(index) => this.session_row(index, cx),
                            SessionRow::Footer => this.pages(cx).into_any_element(),
                        };
                        Some(div().w_full().h(height).child(content).into_any_element())
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.session_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full();
        div()
            .id("directory-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list)
    }

    fn users_virtual(&self) -> bool {
        self.page.role == "owner"
            && !self.query.ownership
            && self.permissions.is_none()
            && !self.sessions
    }

    fn users_header(&self, cx: &Context<Self>) -> AnyElement {
        let p = &self.page;
        let mut header = col().p_4().gap_3().w_full();
        if p.active_admins == 1 {
            header = header.child(div().p_3().border_l_4().border_color(cx.theme().warning).bg(cx.theme().muted).child("Only one active admin can sign in. Set up a second admin so someone else can manage users and password resets if access is lost."));
        }
        header = header.child(
            row()
                .child(
                    div()
                        .min_w(px(160.))
                        .when(self.mobile, |v| v.flex_1())
                        .when(!self.mobile, |v| v.w(px(174.)))
                        .child(Input::new(&self.search)),
                )
                .child(button(cx, "user-search", "Search", |d, w, cx| {
                    d.search(w, cx)
                }))
                .child(self.roles(false, false, cx))
                .when(
                    !self.query.role.is_empty() || !self.query.search.is_empty(),
                    |r| {
                        r.child(
                            button(cx, "clear-filters", "Clear filters", |d, w, cx| {
                                d.search.update(cx, |s, cx| s.set_value("", w, cx));
                                d.query.role.clear();
                                d.search(w, cx);
                            })
                            .ghost(),
                        )
                    },
                )
                .when(!self.mobile, |r| r.child(div().flex_1()))
                .child(
                    button(cx, "user-create", "Create user", |d, w, cx| {
                        d.edit_user(None, w, cx)
                    })
                    .primary()
                    .disabled(p.role != "owner"),
                ),
        );
        let range = if p.users.is_empty() {
            String::new()
        } else {
            format!(
                "{}–{} of ",
                self.query.offset + 1,
                self.query.offset + p.users.len()
            )
        };
        header = header.child(format!("{range}{} users", p.total));
        if !self.mobile {
            header = header.child(
                row()
                    .bg(cx.theme().muted)
                    .py_2()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_md()
                    .font_weight(FontWeight::SEMIBOLD)
                    .children(
                        ["Username", "Login email", "Status", "Role"]
                            .map(|v| div().flex_1().child(v)),
                    )
                    .child(div().w(px(257.)).child("Actions")),
            );
        }
        let weak = cx.weak_entity();
        let measured = self.users_header_height;
        header
            .on_prepaint(move |bounds, _, cx| {
                let height = f32::from(bounds.size.height);
                if measured.is_none_or(|current| (current - height).abs() > 0.5) {
                    let _ = weak.update(cx, |view, cx| {
                        if view
                            .users_header_height
                            .is_none_or(|current| (current - height).abs() > 0.5)
                        {
                            view.users_header_height = Some(height);
                            cx.notify();
                        }
                    });
                }
            })
            .into_any_element()
    }

    fn users_row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let p = &self.page;
        let Some(user) = p.users.get(index) else {
            return div().into_any_element();
        };
        let id = user.id;
        let edit = user.clone();
        let name = user.username.clone();
        let inspect = name.clone();
        let revision = user.revision;
        let status = if !user.active {
            "Disabled"
        } else if user.needs_password {
            "Imported · awaiting sign-in setup"
        } else {
            "Active"
        };
        let status = if user.reset_requested {
            format!("{status} · Password reset requested")
        } else {
            status.into()
        };
        let mut entry = row().border_t_1().border_color(cx.theme().border).py_2();
        for text in [
            if id == p.current {
                format!("{} (you)", user.username)
            } else {
                user.username.clone()
            },
            if user.email.is_empty() {
                "—".into()
            } else {
                user.email.clone()
            },
            status,
            role_name(&user.role).into(),
        ] {
            entry = entry.child(
                div()
                    .when(self.mobile, |c| c.min_w(px(114.)))
                    .when(!self.mobile, |c| c.flex_1().min_w_0())
                    .child(text),
            );
        }
        entry
            .child(
                row()
                    .child(
                        button(cx, format!("user-edit-{id}"), "Edit", move |d, w, cx| {
                            d.edit_user(Some(edit.clone()), w, cx)
                        })
                        .ghost(),
                    )
                    .child(
                        button(cx, format!("user-remove-{id}"), "Delete", move |d, _, _| {
                            d.editor = Some(Editor::Confirm(
                                name.clone(),
                                Action::DeleteUser { id, revision },
                            ));
                            d.error.clear();
                        })
                        .ghost()
                        .disabled(id == p.current),
                    )
                    .child(
                        button(
                            cx,
                            format!("user-access-{id}"),
                            "Effective access",
                            move |d, w, cx| {
                                d.query.inspect = Some(id);
                                d.editor = Some(Editor::Access(inspect.clone()));
                                d.load(None, w, cx);
                            },
                        )
                        .ghost(),
                    ),
            )
            .into_any_element()
    }

    fn users_footer(&self, cx: &Context<Self>) -> AnyElement {
        let p = &self.page;
        let mut footer = col().gap_3();
        if p.users.is_empty() {
            footer =
                footer.child("No users match these filters. Try another username, email or role.");
        }
        footer = footer.child(self.pages(cx)).child(
            button(cx, "email-setup", "Email setup", |d, _, _| d.mail = !d.mail)
                .icon(if self.mail {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .ghost(),
        );
        if self.mail {
            let m = &p.mail;
            let state = |configured: bool| {
                if configured {
                    "Configured"
                } else {
                    "Not configured"
                }
            };
            footer = footer
                .child(heading(format!(
                    "Inbound updates · {}",
                    state(m.inbound_domain.is_some() && m.inbound_mx_host.is_some())
                )))
                .child(format!("Add MX {} 10 {}. The target needs a DNS-only A record and inbound TCP port 25. This is for item replies, not mailboxes for the parent domain.", m.inbound_domain.as_deref().unwrap_or("updates.<hostname>"), m.inbound_mx_host.as_deref().unwrap_or("<DNS-only hostname>")))
                .child(heading(format!(
                    "Outbound notifications · {}",
                    state(m.outbound_domain.is_some())
                )))
                .child(format!("Sending does not require an MX record. Use your SMTP relay’s exact SPF (TXT), DKIM (TXT or CNAME), and DMARC (TXT at _dmarc.{}) records. Do not add a second SPF record if one exists.", m.outbound_domain.as_deref().unwrap_or("<sending domain>")))
                .child("Use the email address assigned in Users for notification delivery and replies.");
        }
        let weak = cx.weak_entity();
        let measured = self.users_footer_height;
        div()
            .w_full()
            .px(px(16.))
            .pb(px(16.))
            .child(footer)
            .on_prepaint(move |bounds, _, cx| {
                let height = f32::from(bounds.size.height);
                if measured.is_none_or(|current| (current - height).abs() > 0.5) {
                    let _ = weak.update(cx, |view, cx| {
                        if view
                            .users_footer_height
                            .is_none_or(|current| (current - height).abs() > 0.5)
                        {
                            view.users_footer_height = Some(height);
                            cx.notify();
                        }
                    });
                }
            })
            .into_any_element()
    }

    fn users_row_height(&self, window: &Window, content_width: f32, user: &ManagedUser) -> f32 {
        let id = user.id;
        let p = &self.page;
        let status = if !user.active {
            "Disabled".to_string()
        } else if user.needs_password {
            "Imported · awaiting sign-in setup".to_string()
        } else {
            "Active".to_string()
        };
        let status = if user.reset_requested {
            format!("{status} · Password reset requested")
        } else {
            status
        };
        let texts = [
            if id == p.current {
                format!("{} (you)", user.username)
            } else {
                user.username.clone()
            },
            if user.email.is_empty() {
                "—".to_string()
            } else {
                user.email.clone()
            },
            status,
            role_name(&user.role).to_string(),
        ];
        let labels = ["Edit", "Delete", "Effective access"];
        let buttons: Vec<f32> = labels
            .iter()
            .map(|label| 20. + directory_text_width(window, label, 14., FontWeight::NORMAL))
            .collect();
        let buttons_intrinsic: f32 = buttons.iter().sum::<f32>() + 8. * 2.;
        let gap = 8f32;
        let line = 23f32;
        let content_height = if !self.mobile {
            if buttons_intrinsic + gap * 4. <= content_width {
                let cell_width = ((content_width - buttons_intrinsic - gap * 4.) / 4.).max(1.);
                let mut max_cell = 32f32;
                for text in &texts {
                    let lines =
                        directory_text_lines(window, text, 14., FontWeight::NORMAL, cell_width)
                            as f32;
                    max_cell = max_cell.max(lines * line);
                }
                max_cell
            } else {
                let cell_width = ((content_width - gap * 3.) / 4.).max(1.);
                let mut max_cell = line;
                for text in &texts {
                    let lines =
                        directory_text_lines(window, text, 14., FontWeight::NORMAL, cell_width)
                            as f32;
                    max_cell = max_cell.max(lines * line);
                }
                let actions: Vec<(f32, f32)> = buttons.iter().map(|width| (*width, 32.)).collect();
                max_cell + gap + directory_flow_height(&actions, content_width, gap)
            }
        } else {
            let mut items: Vec<(f32, f32)> = Vec::new();
            for text in &texts {
                let natural =
                    (114f32).max(directory_text_width(window, text, 14., FontWeight::NORMAL));
                if natural > content_width {
                    let lines =
                        directory_text_lines(window, text, 14., FontWeight::NORMAL, content_width)
                            as f32;
                    items.push((content_width, lines * line));
                } else {
                    items.push((natural, line));
                }
            }
            if buttons_intrinsic > content_width {
                let actions: Vec<(f32, f32)> = buttons.iter().map(|width| (*width, 32.)).collect();
                items.push((
                    content_width,
                    directory_flow_height(&actions, content_width, gap),
                ));
            } else {
                items.push((buttons_intrinsic, 32.));
            }
            let mut lines: Vec<f32> = Vec::new();
            let mut current_width = 0f32;
            let mut current_height = 0f32;
            let mut any = false;
            for (width, height) in items {
                if any && current_width + gap + width > content_width {
                    lines.push(current_height);
                    current_width = width;
                    current_height = height;
                } else {
                    if any {
                        current_width += gap;
                    }
                    current_width += width;
                    current_height = current_height.max(height);
                }
                any = true;
            }
            if any {
                lines.push(current_height);
            }
            lines.iter().sum::<f32>() + gap * lines.len().saturating_sub(1) as f32
        };
        content_height + 16. + 1. + 12.
    }

    fn users_list(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds_width = f32::from(self.users_scroll.bounds().size.width);
        let mut content_width = if bounds_width > 32. {
            bounds_width - 32.
        } else {
            0.
        };
        if content_width <= 0. {
            content_width = (f32::from(window.viewport_size().width) - 200.).max(160.);
            cx.notify();
        }
        let mut rows: Vec<(UsersRow, f32)> = Vec::new();
        rows.push((
            UsersRow::Header,
            self.users_header_height.unwrap_or(260.) + 12.,
        ));
        for (index, user) in self.page.users.iter().enumerate() {
            rows.push((
                UsersRow::Row(index),
                self.users_row_height(window, content_width, user),
            ));
        }
        rows.push((UsersRow::Footer, self.users_footer_height.unwrap_or(160.)));
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            rows.iter()
                .map(|(_, height)| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let kinds: Rc<Vec<UsersRow>> = Rc::new(rows.iter().map(|(kind, _)| *kind).collect());
        let list = v_virtual_list(
            cx.entity(),
            "directory-users-list",
            sizes,
            move |this, visible, _window, cx| {
                visible
                    .filter_map(|index| {
                        let kind = *kinds.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content: AnyElement = match kind {
                            UsersRow::Header => this.users_header(cx),
                            UsersRow::Row(index) => div()
                                .w_full()
                                .px(px(16.))
                                .child(this.users_row(index, cx))
                                .into_any_element(),
                            UsersRow::Footer => this.users_footer(cx),
                        };
                        Some(div().w_full().h(height).child(content).into_any_element())
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.users_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full();
        div()
            .id("directory-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list)
    }

    fn users(&self, cx: &Context<Self>) -> Div {
        let p = &self.page;
        let mut body = col().p_4().gap_3();
        if p.role != "owner" {
            return body;
        }
        if self.query.ownership {
            if let Some(form) = &self.ownership {
                return form.render(self.mobile, self.busy || self.loading, cx);
            }
            return body;
        }
        if let Some(permissions) = &self.permissions {
            if self.loading || !self.error.is_empty() {
                return body;
            }
            return permissions.render(cx);
        }
        if p.active_admins == 1 {
            body=body.child(div().p_3().border_l_4().border_color(cx.theme().warning).bg(cx.theme().muted).child("Only one active admin can sign in. Set up a second admin so someone else can manage users and password resets if access is lost."));
        }
        body = body.child(
            row()
                .child(
                    div()
                        .min_w(px(160.))
                        .when(self.mobile, |v| v.flex_1())
                        .when(!self.mobile, |v| v.w(px(174.)))
                        .child(Input::new(&self.search)),
                )
                .child(button(cx, "user-search", "Search", |d, w, cx| {
                    d.search(w, cx)
                }))
                .child(self.roles(false, false, cx))
                .when(
                    !self.query.role.is_empty() || !self.query.search.is_empty(),
                    |r| {
                        r.child(
                            button(cx, "clear-filters", "Clear filters", |d, w, cx| {
                                d.search.update(cx, |s, cx| s.set_value("", w, cx));
                                d.query.role.clear();
                                d.search(w, cx);
                            })
                            .ghost(),
                        )
                    },
                )
                .when(!self.mobile, |r| r.child(div().flex_1()))
                .child(
                    button(cx, "user-create", "Create user", |d, w, cx| {
                        d.edit_user(None, w, cx)
                    })
                    .primary()
                    .disabled(p.role != "owner"),
                ),
        );

        let range = if p.users.is_empty() {
            String::new()
        } else {
            format!(
                "{}–{} of ",
                self.query.offset + 1,
                self.query.offset + p.users.len()
            )
        };
        body = body.child(format!("{range}{} users", p.total));
        if !self.mobile {
            body = body.child(
                row()
                    .bg(cx.theme().muted)
                    .py_2()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_md()
                    .font_weight(FontWeight::SEMIBOLD)
                    .children(
                        ["Username", "Login email", "Status", "Role"]
                            .map(|v| div().flex_1().child(v)),
                    )
                    .child(div().w(px(257.)).child("Actions")),
            );
        }
        for user in &p.users {
            let id = user.id;
            let edit = user.clone();
            let name = user.username.clone();
            let inspect = name.clone();
            let revision = user.revision;
            let status = if !user.active {
                "Disabled"
            } else if user.needs_password {
                "Imported · awaiting sign-in setup"
            } else {
                "Active"
            };
            let status = if user.reset_requested {
                format!("{status} · Password reset requested")
            } else {
                status.into()
            };
            let mut entry = row().border_t_1().border_color(cx.theme().border).py_2();
            for text in [
                if id == p.current {
                    format!("{} (you)", user.username)
                } else {
                    user.username.clone()
                },
                if user.email.is_empty() {
                    "—".into()
                } else {
                    user.email.clone()
                },
                status,
                role_name(&user.role).into(),
            ] {
                entry = entry.child(
                    div()
                        .when(self.mobile, |c| c.min_w(px(114.)))
                        .when(!self.mobile, |c| c.flex_1().min_w_0())
                        .child(text),
                );
            }
            body = body.child(
                entry.child(
                    row()
                        .child(
                            button(cx, format!("user-edit-{id}"), "Edit", move |d, w, cx| {
                                d.edit_user(Some(edit.clone()), w, cx)
                            })
                            .ghost(),
                        )
                        .child(
                            button(cx, format!("user-remove-{id}"), "Delete", move |d, _, _| {
                                d.editor = Some(Editor::Confirm(
                                    name.clone(),
                                    Action::DeleteUser { id, revision },
                                ));
                                d.error.clear();
                            })
                            .ghost()
                            .disabled(id == p.current),
                        )
                        .child(
                            button(
                                cx,
                                format!("user-access-{id}"),
                                "Effective access",
                                move |d, w, cx| {
                                    d.query.inspect = Some(id);
                                    d.editor = Some(Editor::Access(inspect.clone()));
                                    d.load(None, w, cx);
                                },
                            )
                            .ghost(),
                        ),
                ),
            );
        }
        if p.users.is_empty() {
            body = body.child("No users match these filters. Try another username, email or role.");
        }
        body = body.child(self.pages(cx)).child(
            button(cx, "email-setup", "Email setup", |d, _, _| d.mail = !d.mail)
                .icon(if self.mail {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .ghost(),
        );
        if self.mail {
            let m = &p.mail;
            let state = |configured: bool| {
                if configured {
                    "Configured"
                } else {
                    "Not configured"
                }
            };
            body=body.child(heading(format!("Inbound updates · {}",state(m.inbound_domain.is_some()&&m.inbound_mx_host.is_some()))))
                .child(format!("Add MX {} 10 {}. The target needs a DNS-only A record and inbound TCP port 25. This is for item replies, not mailboxes for the parent domain.",m.inbound_domain.as_deref().unwrap_or("updates.<hostname>"),m.inbound_mx_host.as_deref().unwrap_or("<DNS-only hostname>")))
                .child(heading(format!("Outbound notifications · {}",state(m.outbound_domain.is_some()))))
                .child(format!("Sending does not require an MX record. Use your SMTP relay’s exact SPF (TXT), DKIM (TXT or CNAME), and DMARC (TXT at _dmarc.{}) records. Do not add a second SPF record if one exists.",m.outbound_domain.as_deref().unwrap_or("<sending domain>")))
                .child("Use the email address assigned in Users for notification delivery and replies.");
        }
        body
    }
    fn share(&mut self, id: Option<Uuid>) {
        let url = self.services.board_link(Uuid::nil());
        let prefix = url.split_once("/boards/").map_or("", |(prefix, _)| prefix);
        if self.query.users {
            self.editor = Some(Editor::Share(format!(
                "{prefix}/admin/{}",
                if self.query.ownership {
                    "directory/board-ownership"
                } else if self.query.permissions {
                    "permissions/overview"
                } else if self.sessions {
                    "security/sessions"
                } else {
                    "directory/users"
                }
            )));
            self.notice.clear();
            return;
        }
        self.editor = Some(Editor::Share(format!(
            "{prefix}/teams{}",
            id.map(|id| format!("/{id}")).unwrap_or_default()
        )));
        self.notice.clear();
    }
    fn can_write(&self) -> bool {
        matches!(self.page.role.as_str(), "owner" | "member")
    }
    fn teams_page(
        &self,
        narrow: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("directory-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(self.teams(narrow, window, cx))
    }

    fn teams_header(&self, cx: &Context<Self>) -> AnyElement {
        let p = &self.page;
        let header = col()
            .p_4()
            .gap_3()
            .w_full()
            .child(
                button(cx, "new-team", "+ New team", |d, w, cx| {
                    d.load(None, w, cx);
                    d.edit_team(
                        Action::CreateTeam {
                            id: Uuid::new_v4(),
                            name: String::new(),
                            avatar: None,
                            members: vec![],
                        },
                        w,
                        cx,
                    )
                })
                .ghost()
                .disabled(!self.can_write() || self.submitted),
            )
            .child(Input::new(&self.search))
            .child(
                Checkbox::new("mine")
                    .label("My teams")
                    .checked(self.query.mine)
                    .disabled(self.busy)
                    .on_click(cx.listener(|d, checked, w, cx| {
                        d.query.mine = *checked;
                        d.query.offset = 0;
                        d.load(None, w, cx)
                    })),
            )
            .child(
                button(
                    cx,
                    "all-teams",
                    format!("All teams                       {}", p.total),
                    |d, w, cx| {
                        d.query.mine = false;
                        d.query.deleted = false;
                        d.query.offset = 0;
                        d.select(None, w, cx)
                    },
                )
                .ghost(),
            );
        let weak = cx.weak_entity();
        let measured = self.teams_header_height;
        header
            .on_prepaint(move |bounds, _, cx| {
                let height = f32::from(bounds.size.height);
                if measured.is_none_or(|current| (current - height).abs() > 0.5) {
                    let _ = weak.update(cx, |view, cx| {
                        if view
                            .teams_header_height
                            .is_none_or(|current| (current - height).abs() > 0.5)
                        {
                            view.teams_header_height = Some(height);
                            cx.notify();
                        }
                    });
                }
            })
            .into_any_element()
    }

    fn teams_footer(&self, cx: &Context<Self>) -> AnyElement {
        let mut footer = col().gap_3();
        footer = footer.child(self.pages(cx));
        if self.page.role == "owner" {
            footer = footer.child(
                button(
                    cx,
                    "deleted-teams",
                    if self.query.deleted {
                        "Show active teams"
                    } else {
                        "Deleted teams"
                    },
                    |d, w, cx| {
                        d.query.deleted = !d.query.deleted;
                        d.query.offset = 0;
                        d.query.mine = false;
                        d.select(None, w, cx)
                    },
                )
                .ghost(),
            );
        }
        let weak = cx.weak_entity();
        let measured = self.teams_footer_height;
        div()
            .w_full()
            .px(px(16.))
            .pb(px(16.))
            .child(footer)
            .on_prepaint(move |bounds, _, cx| {
                let height = f32::from(bounds.size.height);
                if measured.is_none_or(|current| (current - height).abs() > 0.5) {
                    let _ = weak.update(cx, |view, cx| {
                        if view
                            .teams_footer_height
                            .is_none_or(|current| (current - height).abs() > 0.5)
                        {
                            view.teams_footer_height = Some(height);
                            cx.notify();
                        }
                    });
                }
            })
            .into_any_element()
    }

    fn teams_nav(&self, cx: &Context<Self>) -> AnyElement {
        let mut rows: Vec<(TeamNavRow, f32)> = Vec::new();
        rows.push((
            TeamNavRow::Header,
            self.teams_header_height.unwrap_or(220.) + 12.,
        ));
        for index in 0..self.page.teams.len() {
            rows.push((TeamNavRow::Team(index), 32. + 12.));
        }
        rows.push((TeamNavRow::Footer, self.teams_footer_height.unwrap_or(90.)));
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            rows.iter()
                .map(|(_, height)| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let kinds: Rc<Vec<TeamNavRow>> = Rc::new(rows.iter().map(|(kind, _)| *kind).collect());
        v_virtual_list(
            cx.entity(),
            "directory-teams-nav-list",
            sizes,
            move |this, visible, _window, cx| {
                visible
                    .filter_map(|index| {
                        let kind = *kinds.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content: AnyElement = match kind {
                            TeamNavRow::Header => this.teams_header(cx),
                            TeamNavRow::Footer => this.teams_footer(cx),
                            TeamNavRow::Team(index) => {
                                let team = this.page.teams.get(index)?;
                                let id = team.id;
                                div()
                                    .w_full()
                                    .px(px(16.))
                                    .child(
                                        button(
                                            cx,
                                            format!("team-{id}"),
                                            format!("{}   {}", team.name, team.count),
                                            move |d, w, cx| d.select(Some(id), w, cx),
                                        )
                                        .child(avatar(team.avatar.as_deref(), 28.))
                                        .when(this.query.team == Some(id), |b| b.primary())
                                        .when(this.query.team != Some(id), |b| b.ghost())
                                        .w_full(),
                                    )
                                    .into_any_element()
                            }
                        };
                        Some(div().w_full().h(height).child(content).into_any_element())
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.teams_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full()
        .into_any_element()
    }

    fn teams(&self, narrow: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let nav = div()
            .flex()
            .flex_col()
            .min_h_0()
            .h_full()
            .bg(cx.theme().muted)
            .when(!narrow, |c| c.w(px(324.)).flex_shrink_0())
            .when(narrow, |c| c.w_full())
            .child(self.teams_nav(cx));
        let detail = div()
            .id("teams-detail-scroll")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(self.detail_list(narrow, window, cx));
        div()
            .flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .when(!narrow || self.query.team.is_none(), |body| body.child(nav))
            .when(!narrow || self.query.team.is_some(), |body| {
                body.child(detail)
            })
    }

    fn detail_signature(&self, narrow: bool, window: &Window, cx: &App) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.query.team.hash(&mut h);
        self.content.hash(&mut h);
        self.menu.hash(&mut h);
        narrow.hash(&mut h);
        self.can_write().hash(&mut h);
        self.page.role.hash(&mut h);
        self.page.current.hash(&mut h);
        self.loading.hash(&mut h);
        self.page.boards.len().hash(&mut h);
        let filter = self.filter.read(cx).value().trim().to_lowercase();
        filter.hash(&mut h);
        if let Some(detail) = self.page.detail.as_ref() {
            detail.team.id.hash(&mut h);
            detail.team.revision.hash(&mut h);
            detail.team.deleted.hash(&mut h);
            detail.team.owner.hash(&mut h);
            detail.team.count.hash(&mut h);
            detail.team.name.hash(&mut h);
            detail.boards.len().hash(&mut h);
            detail.members.len().hash(&mut h);
            detail.requests.len().hash(&mut h);
            for member in &detail.members {
                member.owner.hash(&mut h);
                member.role.hash(&mut h);
            }
        }
        f32::from(window.viewport_size().width)
            .to_bits()
            .hash(&mut h);
        h.finish()
    }

    fn detail_rows(&self, cx: &App) -> Vec<DetailRow> {
        let Some(id) = self.query.team else {
            return vec![DetailRow::EmptySelection];
        };
        let mut rows = vec![DetailRow::Back];
        let Some(detail) = self.page.detail.as_ref().filter(|d| d.team.id == id) else {
            if !self.loading {
                rows.push(DetailRow::Unavailable);
            }
            return rows;
        };
        let team = &detail.team;
        rows.push(DetailRow::Prefix);
        if team.deleted {
            rows.push(DetailRow::Deleted);
            return rows;
        }
        let manager =
            self.can_write() && (team.owner || self.page.role == "owner") && !team.deleted;
        if self.content {
            if detail.boards.is_empty() {
                rows.push(DetailRow::ContentEmpty);
            }
            for index in 0..detail.boards.len() {
                rows.push(DetailRow::Board(index));
            }
            if manager {
                rows.push(DetailRow::AddHeading);
                for (index, board) in self.page.boards.iter().enumerate() {
                    if !detail.boards.iter().any(|other| other.id == board.id) {
                        rows.push(DetailRow::Subscribe(index));
                    }
                }
            }
            rows.push(DetailRow::ContentNote);
        } else {
            let actor = self.page.current;
            let last = detail.requests.iter().find(|request| request.user == actor);
            rows.push(DetailRow::UsersToolbar);
            if !team.member && last.is_some_and(|request| request.state != "pending") {
                rows.push(DetailRow::LastRequest);
            }
            let owners = detail.members.iter().filter(|member| member.owner).count();
            rows.push(DetailRow::MemberHeader);
            let mut found = false;
            for (index, member) in detail.members.iter().enumerate() {
                if self.matches(member, cx) {
                    found = true;
                    rows.push(DetailRow::Member(index));
                }
            }
            if !found {
                rows.push(DetailRow::NoMembers);
            }
            if owners == 1 {
                rows.push(DetailRow::LastOwnerNote);
            }
            if detail
                .requests
                .iter()
                .any(|request| request.state == "pending")
            {
                rows.push(DetailRow::RequestsHeading);
                for (index, request) in detail.requests.iter().enumerate() {
                    if request.state == "pending" {
                        rows.push(DetailRow::Request(index));
                    }
                }
            }
        }
        rows
    }

    fn detail_list(&self, narrow: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.detail_rows(cx);
        let signature = self.detail_signature(narrow, window, cx);
        let cache = self.detail_row_heights.clone();
        cache
            .borrow_mut()
            .retain(|(cached_signature, _), _| *cached_signature == signature);
        let heights: Vec<f32> = rows
            .iter()
            .map(|row| {
                let measured = cache
                    .borrow()
                    .get(&(signature, row.code()))
                    .copied()
                    .unwrap_or_else(|| row.fallback());
                measured + row.trailing_gap()
            })
            .collect();
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let rows = Rc::new(rows);
        let cache_in = cache.clone();

        v_virtual_list(
            cx.entity(),
            "directory-team-detail-list",
            sizes,
            move |this, visible, _window, cx| {
                visible
                    .filter_map(|index| {
                        let kind = *rows.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let detail = this.current_detail();
                        let content: AnyElement = match kind {
                            DetailRow::Back => button(cx, "teams-back", "← All teams", |d, w, cx| {
                                d.select(None, w, cx)
                            })
                            .ghost()
                            .into_any_element(),
                            DetailRow::EmptySelection => col()
                                .gap_2()
                                .child(heading("Your account teams"))
                                .child(
                                    "Select a team to see its users and content, or create a new team.",
                                )
                                .into_any_element(),
                            DetailRow::Unavailable => div()
                                .child("This team is unavailable or deleted. Reload the teams directory.")
                                .into_any_element(),
                            DetailRow::Prefix => match detail {
                                Some(detail) => this.detail_prefix(detail, narrow, cx),
                                None => div().into_any_element(),
                            },
                            DetailRow::Deleted => match detail {
                                Some(detail) => this.detail_deleted_block(detail, cx),
                                None => div().into_any_element(),
                            },
                            DetailRow::ContentEmpty => col()
                                .gap_4()
                                .child(heading("No content yet"))
                                .child(
                                    "This team is not directly subscribed to any board, doc, dashboard or workspace.",
                                )
                                .into_any_element(),
                            DetailRow::Board(index) => match detail {
                                Some(detail) => this.detail_board_row(detail, index, cx),
                                None => div().into_any_element(),
                            },
                            DetailRow::AddHeading => div()
                                .child(heading("Add subscription"))
                                .into_any_element(),
                            DetailRow::Subscribe(index) => {
                                let Some(board) = this.page.boards.get(index) else {
                                    return Some(div().into_any_element());
                                };
                                let team_id = this.query.team?;
                                let Some(detail) = detail else {
                                    return Some(div().into_any_element());
                                };
                                let revision = detail.team.revision;
                                let board_id = board.id;
                                button(
                                    cx,
                                    format!("subscribe-{board_id}"),
                                    format!("+ {} · {}", board.name, board.workspace),
                                    move |d, w, cx| {
                                        d.edit_team(
                                            Action::ChangeTeam {
                                                id: team_id,
                                                revision,
                                                change: Change::Subscribe {
                                                    board: board_id,
                                                    subscribed: true,
                                                },
                                            },
                                            w,
                                            cx,
                                        )
                                    },
                                )
                                .ghost()
                                .into_any_element()
                            }
                            DetailRow::ContentNote => div()
                                .child(
                                    "Only board subscriptions are supported. Subscribing does not grant access.",
                                )
                                .into_any_element(),
                            DetailRow::UsersToolbar => match detail {
                                Some(detail) => this.detail_users_toolbar(detail, cx),
                                None => div().into_any_element(),
                            },
                            DetailRow::LastRequest => match detail {
                                Some(detail) => {
                                    let actor = this.page.current;
                                    let last = detail
                                        .requests
                                        .iter()
                                        .find(|request| request.user == actor);
                                    match last.filter(|request| request.state != "pending") {
                                        Some(request) => div()
                                            .child(format!(
                                                "Your last membership request was {}.",
                                                request.state
                                            ))
                                            .into_any_element(),
                                        None => div().into_any_element(),
                                    }
                                }
                                None => div().into_any_element(),
                            },
                            DetailRow::MemberHeader => row()
                                .font_weight(FontWeight::SEMIBOLD)
                                .children(
                                    ["Name", "Email", "Title"]
                                        .map(|label| div().flex_1().child(label)),
                                )
                                .into_any_element(),
                            DetailRow::Member(index) => match detail {
                                Some(detail) => this.detail_member_row(detail, index, cx),
                                None => div().into_any_element(),
                            },
                            DetailRow::NoMembers => {
                                div().child("No users match this search.").into_any_element()
                            }
                            DetailRow::LastOwnerNote => div()
                                .child(
                                    "The last team owner cannot be removed or demoted. Make another member an owner first.",
                                )
                                .into_any_element(),
                            DetailRow::RequestsHeading => div()
                                .child(heading("Membership requests"))
                                .into_any_element(),
                            DetailRow::Request(index) => match detail {
                                Some(detail) => this.detail_request_row(detail, index, cx),
                                None => div().into_any_element(),
                            },
                        };
                        let key = (signature, kind.code());
                        let weak = cx.weak_entity();
                        let cache = cache_in.clone();
                        let content = div()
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
        .track_scroll(&self.teams_detail_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full()
        .px(px(16.))
        .pt(px(16.))
        .pb(px(16.))
        .into_any_element()
    }

    fn detail_prefix(&self, detail: &TeamDetail, narrow: bool, cx: &Context<Self>) -> AnyElement {
        let t = &detail.team;
        let id = t.id;
        let revision = t.revision;
        let manager = self.can_write() && (t.owner || self.page.role == "owner") && !t.deleted;
        let change = move |change| Action::ChangeTeam {
            id,
            revision,
            change,
        };
        let name = t.name.clone();
        let image = t.avatar.clone();
        let edit = change(Change::Edit {
            name: name.clone(),
            avatar: image.clone(),
        });
        let edit_avatar = edit.clone();
        let mut panel = col()
            .gap_4()
            .child(
                div()
                    .h(px(if narrow { 60. } else { 180. }))
                    .bg(cx.theme().muted),
            )
            .child(
                row()
                    .child(
                        div()
                            .id("edit-team-avatar")
                            .when(manager, |v| {
                                v.cursor_pointer().on_click(cx.listener(move |d, _, w, cx| {
                                    d.edit_team(edit_avatar.clone(), w, cx)
                                }))
                            })
                            .child(
                                avatar(t.avatar.as_deref(), if narrow { 56. } else { 96. })
                                    .mt(px(-42.))
                                    .bg(cx.theme().background)
                                    .border_1()
                                    .border_color(cx.theme().border),
                            ),
                    )
                    .child(
                        col()
                            .flex_1()
                            .child(
                                heading(t.name.clone())
                                    .id("rename-team")
                                    .when(manager, |v| {
                                        v.cursor_pointer().on_click(cx.listener(
                                            move |d, _, w, cx| d.edit_team(edit.clone(), w, cx),
                                        ))
                                    }),
                            )
                            .child(format!(
                                "{} {}",
                                t.count,
                                if t.count == 1 { "member" } else { "members" }
                            )),
                    )
                    .child(button(cx, "share-team", "Share", move |d, _, _| {
                        d.share(Some(id))
                    }))
                    .when(manager, |r| {
                        r.child(button(cx, "team-menu", "•••", |d, _, _| d.menu = !d.menu).ghost())
                    }),
            );
        if self.menu && manager {
            panel = panel.child(
                row()
                    .child(button(cx, "edit-team", "Edit team", move |d, w, cx| {
                        d.edit_team(
                            change(Change::Edit {
                                name: name.clone(),
                                avatar: image.clone(),
                            }),
                            w,
                            cx,
                        )
                    }))
                    .child(
                        button(cx, "claim-team", "Claim ownership", move |d, w, cx| {
                            d.edit_team(change(Change::Claim), w, cx)
                        })
                        .disabled(!t.owner),
                    )
                    .child(button(cx, "delete-team", "Delete team", move |d, w, cx| {
                        d.edit_team(change(Change::Delete), w, cx)
                    })),
            );
        }
        panel = panel.child(
            row()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    button(
                        cx,
                        "team-users",
                        format!("Users: {}", t.count),
                        |d, _, _| d.content = false,
                    )
                    .ghost()
                    .when(!self.content, |b| {
                        b.border_b_2().border_color(cx.theme().primary)
                    }),
                )
                .child(
                    button(
                        cx,
                        "team-content",
                        format!("Content: {}", detail.boards.len()),
                        |d, _, _| d.content = true,
                    )
                    .ghost()
                    .when(self.content, |b| {
                        b.border_b_2().border_color(cx.theme().primary)
                    }),
                ),
        );
        panel.into_any_element()
    }

    fn detail_deleted_block(&self, detail: &TeamDetail, cx: &Context<Self>) -> AnyElement {
        let t = &detail.team;
        let id = t.id;
        let revision = t.revision;
        col()
            .gap_4()
            .child("Existing assignments, update references, memberships and subscriptions are retained.")
            .child(
                button(cx, "team-restore", "Restore team", move |d, w, cx| {
                    d.edit_team(
                        Action::ChangeTeam {
                            id,
                            revision,
                            change: Change::Restore,
                        },
                        w,
                        cx,
                    )
                })
                .primary()
                .disabled(self.page.role != "owner"),
            )
            .into_any_element()
    }

    fn detail_users_toolbar(&self, detail: &TeamDetail, cx: &Context<Self>) -> AnyElement {
        let t = &detail.team;
        let id = t.id;
        let manager = self.can_write() && (t.owner || self.page.role == "owner") && !t.deleted;
        let actor = self.page.current;
        let last = detail.requests.iter().find(|request| request.user == actor);
        row()
            .child(
                div()
                    .flex_1()
                    .min_w(px(160.))
                    .child(Input::new(&self.filter)),
            )
            .when(manager, |r| {
                r.child(
                    button(cx, "team-add", "+ Add users", |d, w, cx| {
                        d.load(None, w, cx);
                        d.editor = Some(Editor::Add);
                        d.add_search.update(cx, |s, cx| {
                            s.set_value("", w, cx);
                            s.focus(w, cx)
                        });
                    })
                    .primary(),
                )
            })
            .when(
                self.can_write() && !t.member && !last.is_some_and(|r| r.state == "pending"),
                |r| {
                    r.child(
                        button(cx, "request-join", "Request to join", move |d, w, cx| {
                            let action = Action::RequestJoin {
                                team: id,
                                request: Uuid::new_v4(),
                            };
                            d.draft = Some(action.clone());
                            d.persist(cx);
                            d.load(Some(action), w, cx);
                        })
                        .ghost(),
                    )
                },
            )
            .into_any_element()
    }

    fn detail_board_row(
        &self,
        detail: &TeamDetail,
        index: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(board) = detail.boards.get(index) else {
            return div().into_any_element();
        };
        let t = &detail.team;
        let id = t.id;
        let revision = t.revision;
        let manager = self.can_write() && (t.owner || self.page.role == "owner") && !t.deleted;
        let board_id = board.id;
        row()
            .child(
                button(
                    cx,
                    format!("open-board-{board_id}"),
                    format!("{} · {}", board.name, board.workspace),
                    move |d, w, cx| {
                        let owner = d.owner.clone();
                        cx.defer_in(w, move |_, w, cx| {
                            _ = owner.update(cx, |v, cx| {
                                v.dismiss_directory(cx);
                                v.desktop.settings_open = false;
                                cx.emit(WorkspaceEvent::TeamsChanged(None));
                                v.navigate(Some(BoardDestination::board(board_id)), w, cx);
                            });
                        });
                    },
                )
                .ghost(),
            )
            .when(manager, |r| {
                r.child(button(
                    cx,
                    format!("remove-board-{board_id}"),
                    "Remove subscription",
                    move |d, w, cx| {
                        d.edit_team(
                            Action::ChangeTeam {
                                id,
                                revision,
                                change: Change::Subscribe {
                                    board: board_id,
                                    subscribed: false,
                                },
                            },
                            w,
                            cx,
                        )
                    },
                ))
            })
            .into_any_element()
    }

    fn detail_member_row(
        &self,
        detail: &TeamDetail,
        index: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(member) = detail.members.get(index) else {
            return div().into_any_element();
        };
        let t = &detail.team;
        let id = t.id;
        let revision = t.revision;
        let manager = self.can_write() && (t.owner || self.page.role == "owner") && !t.deleted;
        let actor = self.page.current;
        let owners = detail.members.iter().filter(|member| member.owner).count();
        let uid = member.id;
        let owner = member.owner;
        let last_owner = owner && owners <= 1;
        let change = move |change| Action::ChangeTeam {
            id,
            revision,
            change,
        };
        let border = cx.theme().border;
        col()
            .border_t_1()
            .border_color(border)
            .pt_2()
            .child(
                row()
                    .child(avatar(member.avatar.as_deref(), 26.))
                    .child(div().flex_1().child(format!(
                        "{}{}",
                        member.name,
                        if owner { " (owner)" } else { "" }
                    )))
                    .child(div().flex_1().child(member.email.clone()))
                    .child(div().flex_1().child(member.title.clone())),
            )
            .child(
                row()
                    .when(manager, |r| {
                        r.child(
                            button(
                                cx,
                                format!("owner-{uid}"),
                                if owner {
                                    "Remove team ownership"
                                } else {
                                    "Make team owner"
                                },
                                move |d, w, cx| {
                                    d.edit_team(
                                        change(if owner {
                                            Change::Demote(uid)
                                        } else {
                                            Change::Promote(uid)
                                        }),
                                        w,
                                        cx,
                                    )
                                },
                            )
                            .ghost()
                            .disabled(
                                last_owner
                                    || (!owner
                                        && matches!(member.role.as_str(), "viewer" | "guest")),
                            ),
                        )
                    })
                    .when(manager || actor == uid && self.can_write(), |r| {
                        r.child(
                            button(
                                cx,
                                format!("remove-{uid}"),
                                if actor == uid {
                                    "Leave team"
                                } else {
                                    "Remove from team"
                                },
                                move |d, w, cx| d.edit_team(change(Change::Remove(uid)), w, cx),
                            )
                            .ghost()
                            .disabled(last_owner),
                        )
                    }),
            )
            .into_any_element()
    }

    fn detail_request_row(
        &self,
        detail: &TeamDetail,
        index: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(request) = detail.requests.get(index) else {
            return div().into_any_element();
        };
        let t = &detail.team;
        let id = t.id;
        let revision = t.revision;
        let manager = self.can_write() && (t.owner || self.page.role == "owner") && !t.deleted;
        let actor = self.page.current;
        let key = request.id;
        let mut line = row().child(format!(
            "{} · {} · {}",
            request.name, request.state, request.created
        ));
        if request.state == "pending" {
            for (decision, label) in [
                (JoinDecision::Approve, "Approve"),
                (JoinDecision::Reject, "Reject"),
                (JoinDecision::Cancel, "Cancel request"),
            ] {
                if if matches!(decision, JoinDecision::Cancel) {
                    request.user == actor
                } else {
                    manager
                } {
                    line = line.child(button(
                        cx,
                        format!("{label}-{key}"),
                        label,
                        move |d, w, cx| {
                            d.edit_team(
                                Action::ResolveJoin {
                                    team: id,
                                    revision,
                                    request: key,
                                    decision,
                                },
                                w,
                                cx,
                            )
                        },
                    ));
                }
            }
        }
        line.into_any_element()
    }

    fn current_detail(&self) -> Option<&TeamDetail> {
        let id = self.query.team?;
        self.page
            .detail
            .as_ref()
            .filter(|detail| detail.team.id == id)
    }

    fn matches(&self, p: &TeamPerson, cx: &App) -> bool {
        let filter = self.filter.read(cx).value().trim().to_lowercase();
        p.name.to_lowercase().contains(&filter) || p.email.to_lowercase().contains(&filter)
    }
}

fn action_name(action: &Action, page: &DirectoryPage) -> String {
    let name = |id: &Uuid| {
        page.people
            .iter()
            .find(|p| p.id == *id)
            .map_or_else(|| id.to_string(), |p| p.name.clone())
    };
    match action {
        Action::ChangeTeam { change, .. } => match change {
            Change::Add(id) => format!("Add {}", name(id)),
            Change::Remove(id) => format!("Remove {} from team", name(id)),
            Change::Promote(id) => format!("Make {} a team owner", name(id)),
            Change::Demote(id) => format!("Remove ownership from {}", name(id)),
            Change::Claim => "Become the only team owner".into(),
            Change::Subscribe { board, subscribed } => format!(
                "{} subscription {} {}",
                if *subscribed { "Add" } else { "Remove" },
                if *subscribed { "to" } else { "from" },
                page.boards
                    .iter()
                    .find(|b| b.id == *board)
                    .map_or_else(|| board.to_string(), |b| b.name.clone())
            ),
            Change::Delete => "Delete team".into(),
            Change::Restore => "Restore team".into(),
            Change::Edit { .. } => "Edit team".into(),
        },
        Action::RequestJoin { .. } => "Request to join".into(),
        Action::ResolveJoin { decision, .. } => match decision {
            JoinDecision::Approve => "Approve request",
            JoinDecision::Reject => "Reject request",
            JoinDecision::Cancel => "Cancel request",
        }
        .into(),
        _ => "New team".into(),
    }
}

pub(crate) fn avatar(value: Option<&str>, size: f32) -> Div {
    let circle = div()
        .size(px(size))
        .rounded_full()
        .overflow_hidden()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();
    let Some(data) = value
        .and_then(|v| v.strip_prefix("data:image/png;base64,"))
        .filter(|s| {
            s.len() <= 174764
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c))
        })
    else {
        return circle.child(gpui_kit::assets::IconName::Users);
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{size}" height="{size}"><defs><clipPath id="circle"><circle cx="50%" cy="50%" r="50%"/></clipPath></defs><image clip-path="url(#circle)" width="{size}" height="{size}" preserveAspectRatio="xMidYMid slice" xlink:href="data:image/png;base64,{data}"/></svg>"#
    );
    circle.child(
        gpui_kit::img(std::sync::Arc::new(gpui_kit::Image::from_bytes(
            gpui_kit::ImageFormat::Svg,
            svg.into_bytes(),
        )))
        .size_full(),
    )
}
pub(super) fn picture(bytes: &[u8]) -> Result<String, String> {
    const ERR: &str = "This picture could not be decoded. Choose another image.";
    if bytes.is_empty() || bytes.len() > 5 * 1024 * 1024 {
        return Err("Choose a picture no larger than 5 MiB.".into());
    }
    let format = image::guess_format(bytes).map_err(|_| ERR)?;
    if !matches!(
        format,
        image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP
    ) {
        return Err(
            "Choose a PNG, JPEG or WebP picture. SVG and external image URLs are not supported."
                .into(),
        );
    }
    let (width, height) = image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
        .into_dimensions()
        .map_err(|_| ERR)?;
    if width > 16384 || height > 16384 || width * height > 32_000_000 {
        return Err("This picture is too large to decode safely.".into());
    }
    let original = image::load_from_memory_with_format(bytes, format).map_err(|_| ERR)?;
    for limit in [256, 192, 128] {
        let mut png = std::io::Cursor::new(Vec::new());
        let bound = limit.min(width.max(height));
        original
            .resize(bound, bound, image::imageops::FilterType::Triangle)
            .to_rgba8()
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|_| ERR)?;
        if png.get_ref().len() > 128 * 1024 {
            continue;
        }
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut url = String::from("data:image/png;base64,");
        for part in png.get_ref().chunks(3) {
            let n = u32::from_be_bytes([
                0,
                part[0],
                part.get(1).copied().unwrap_or_default(),
                part.get(2).copied().unwrap_or_default(),
            ]);
            for index in 0..4 {
                url.push(if index > part.len() {
                    '='
                } else {
                    ALPHABET[((n >> (18 - index * 6)) & 63) as usize] as char
                });
            }
        }
        return Ok(url);
    }
    Err("This picture is still too large after resizing. Choose a simpler or smaller image.".into())
}
impl Directory {
    fn set_avatar(&mut self, value: Option<String>, cx: &mut Context<Self>) {
        if let Some(
            Action::CreateTeam { avatar, .. }
            | Action::ChangeTeam {
                change: Change::Edit { avatar, .. },
                ..
            },
        ) = &mut self.draft
        {
            *avatar = value;
            self.error.clear();
            self.persist(cx);
        }
    }
    fn pick(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        let selected = self.session.pick_team_avatar(cx);
        cx.spawn(async move |this, cx| {
            let result = async {
                let Some(file) = selected.await?.and_then(|v| v.into_iter().next()) else {
                    return Ok(None);
                };
                if file.size() > 5 * 1024 * 1024 {
                    return Err("Choose a picture no larger than 5 MiB.".to_string());
                }
                picture(&file.read_with_limit(5 * 1024 * 1024).await?).map(Some)
            }
            .await;
            _ = this.update(cx, |d, cx| {
                d.busy = false;
                match result {
                    Ok(Some(url)) => d.set_avatar(Some(url), cx),
                    Err(message) => d.error = message,
                    _ => (),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn people(&self, create: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let search = if create {
            &self.filter
        } else {
            &self.add_search
        };
        let body = col().child(Input::new(search).aria_label(if create {
            "Search by name or email"
        } else {
            "Search people to add"
        }));
        if !create {
            if self.loading {
                return body.child("Loading eligible users…");
            }
            if !self.error.is_empty() {
                return body.child(button(cx, "retry-people", "Retry people", |d, w, cx| {
                    d.load(None, w, cx)
                }));
            }
        }
        let query = search.read(cx).value().trim().to_lowercase();
        let mut visible: Vec<usize> = Vec::new();
        for (index, person) in self.page.people.iter().enumerate() {
            if !(person.name.to_lowercase().contains(&query)
                || person.email.to_lowercase().contains(&query))
            {
                continue;
            }
            if create {
                visible.push(index);
            } else if let Some(detail) = &self.page.detail
                && !detail.members.iter().any(|member| member.id == person.id)
            {
                visible.push(index);
            }
        }
        let bounds_width = f32::from(self.people_scroll.bounds().size.width);
        let mut width = if bounds_width > 0. { bounds_width } else { 0. };
        if width <= 0. {
            width = (f32::from(window.viewport_size().width).min(540.) - 32.).max(120.);
            cx.notify();
        }
        let mut kinds: Vec<PeopleRow> = Vec::new();
        let mut heights: Vec<f32> = Vec::new();
        for (position, index) in visible.iter().enumerate() {
            let person = &self.page.people[*index];
            let last = position + 1 == visible.len();
            let gap = if last { 0. } else { 8. };
            if create {
                let mut label = format!("{}   {}", person.name, person.email);
                if person.id == self.page.current {
                    label.push_str(" (you, team owner)");
                }
                let lines = directory_text_lines(
                    window,
                    &label,
                    14.,
                    FontWeight::NORMAL,
                    (width - 24.).max(20.),
                );
                kinds.push(PeopleRow::Create(*index));
                heights.push((18f32).max(lines as f32 * 17.5) + gap);
            } else {
                let button_width =
                    20. + directory_text_width(window, "Add", 14., FontWeight::NORMAL);
                let col_width = (width - button_width - 8.).max(20.);
                let name_lines =
                    directory_text_lines(window, &person.name, 14., FontWeight::NORMAL, col_width);
                let role_lines = directory_text_lines(
                    window,
                    role_name(&person.role),
                    12.,
                    FontWeight::NORMAL,
                    col_width,
                );
                let content =
                    (name_lines as f32 * 23. + role_lines as f32 * 19.).max(32.) + 16. + 1.;
                kinds.push(PeopleRow::Add(*index));
                heights.push(content + gap);
            }
        }
        if visible.is_empty() {
            let note = if create {
                "No users match this search."
            } else {
                "No eligible users match."
            };
            let lines = directory_text_lines(window, note, 14., FontWeight::NORMAL, width);
            kinds.push(PeopleRow::Empty);
            heights.push(lines as f32 * 23.);
        }
        let total: f32 = heights.iter().sum();
        let list_height = total.min(320.);
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let rows = Rc::new(kinds);
        let list = v_virtual_list(
            cx.entity(),
            "directory-people-virtual-list",
            sizes,
            move |this, visible_range, _window, cx| {
                visible_range
                    .filter_map(|index| {
                        let people_row = rows.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content: AnyElement = match people_row {
                            PeopleRow::Empty => div()
                                .child(if create {
                                    "No users match this search."
                                } else {
                                    "No eligible users match."
                                })
                                .into_any_element(),
                            PeopleRow::Create(index) => {
                                let person = this.page.people.get(*index)?;
                                let uid = person.id;
                                let actor = uid == this.page.current;
                                let mut label = format!("{}   {}", person.name, person.email);
                                if actor {
                                    label.push_str(" (you, team owner)");
                                }
                                let checked = actor
                                    || matches!(&this.draft, Some(Action::CreateTeam { members, .. }) if members.contains(&uid));
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .child(
                                        Checkbox::new(SharedString::from(format!(
                                            "new-member-{uid}"
                                        )))
                                        .label(label)
                                        .checked(checked)
                                        .on_click(cx.listener(move |d, checked: &bool, _, cx| {
                                            if let Some(Action::CreateTeam { members, .. }) =
                                                &mut d.draft
                                            {
                                                members.retain(|m| *m != uid);
                                                if *checked {
                                                    members.push(uid);
                                                }
                                                d.persist(cx);
                                                cx.notify();
                                            }
                                        }))
                                        .disabled(actor || this.submitted || this.busy),
                                    )
                                    .into_any_element()
                            }
                            PeopleRow::Add(index) => {
                                let person = this.page.people.get(*index)?;
                                let uid = person.id;
                                let Some(detail) = &this.page.detail else {
                                    return Some(div().into_any_element());
                                };
                                let id = detail.team.id;
                                let revision = detail.team.revision;
                                let border = cx.theme().border;
                                row()
                                    .flex_shrink_0()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(border)
                                    .child(
                                        col().flex_1().gap_0().child(person.name.clone()).child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(role_name(&person.role)),
                                        ),
                                    )
                                    .child(
                                        button(
                                            cx,
                                            format!("add-member-{uid}"),
                                            "Add",
                                            move |d, w, cx| {
                                                d.edit_team(
                                                    Action::ChangeTeam {
                                                        id,
                                                        revision,
                                                        change: Change::Add(uid),
                                                    },
                                                    w,
                                                    cx,
                                                )
                                            },
                                        )
                                        .accessibility_label(format!("Add {}", person.name))
                                        .ghost(),
                                    )
                                    .into_any_element()
                            }
                        };
                        Some(div().w_full().h(height).child(content).into_any_element())
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.people_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .w_full()
        .h(px(list_height));
        body.child(
            div()
                .id("directory-people-list")
                .max_h(px(320.))
                .child(list),
        )
    }

    fn dialog(&self, editor: &Editor, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut body = col().p_4().gap_3();
        let mut submit = Some("Save");
        match editor {
            Editor::User(u) => {
                let own = u.as_ref().is_some_and(|u| u.id == self.page.current);
                let password_label = match u {
                    None => "Password",
                    Some(u) if u.needs_password => "Set password to allow sign-in",
                    _ => "New password (leave blank to keep)",
                };
                body = body
                    .child(heading(if u.is_some() {
                        "Edit user"
                    } else {
                        "Create user"
                    }))
                    .child("Username")
                    .child(Input::new(&self.name))
                    .child("Login email (optional)")
                    .child(Input::new(&self.email))
                    .child(password_label)
                    .child(Input::new(&self.password))
                    .child("Role")
                    .child(self.roles(true, own, cx))
                    .child(
                        Checkbox::new("user-disabled")
                            .label("Disabled")
                            .checked(!self.active)
                            .on_click(cx.listener(|d, checked: &bool, _, cx| {
                                d.active = !*checked;
                                cx.notify();
                            }))
                            .disabled(own || self.busy),
                    );
                if own {
                    body =
                        body.child("Another admin must change your role or disable your account.");
                }
                if u.as_ref().is_some_and(|u| u.reset_requested) {
                    body=body.child("A password reset was requested. Set a new password to clear the request and end existing sessions.");
                }
            }
            Editor::Team => {
                let create = matches!(self.draft, Some(Action::CreateTeam { .. }));
                let image = match &self.draft {
                    Some(
                        Action::CreateTeam { avatar, .. }
                        | Action::ChangeTeam {
                            change: Change::Edit { avatar, .. },
                            ..
                        },
                    ) => avatar.as_deref(),
                    _ => None,
                };
                body = body
                    .child(heading(if create {
                        "Create a new team"
                    } else {
                        "Edit team"
                    }))
                    .child("Team name")
                    .child(Input::new(&self.name).disabled(self.busy || self.submitted))
                    .child(
                        row()
                            .child(avatar(image, 48.))
                            .child(button(cx, "team-image", "Team image", |d, _, cx| {
                                if !d.submitted {
                                    d.pick(cx)
                                }
                            }))
                            .child(
                                button(cx, "remove-image", "Remove image", |d, _, cx| {
                                    d.set_avatar(None, cx)
                                })
                                .disabled(image.is_none() || self.submitted),
                            ),
                    );
                if create {
                    submit = Some("Create");
                    if self.submitted {
                        body = body
                            .child(
                                "Your exact submitted draft and team identity are kept for retry.",
                            )
                            .child(button(
                                cx,
                                "review-create",
                                "Review create outcome",
                                |d, w, cx| d.review_creation(w, cx),
                            ));
                    }
                    body = body
                        .child("You will be the first team owner.")
                        .child(self.people(true, window, cx));
                }
            }
            Editor::Add => {
                submit = None;
                body = body
                    .child(heading("Add users"))
                    .child(self.people(false, window, cx));
            }
            Editor::Share(link) => {
                let copy = link.clone();
                submit = None;
                body = body
                    .child(heading(if self.query.ownership{"Share board ownership link"}else if self.query.permissions{"Share role permissions link"}else if self.sessions{"Share sessions link"}else if self.query.users{"Share users link"}else if link.ends_with("/teams") {
                        "Share teams"
                    } else {
                        "Share team"
                    }))
                    .child(link.clone()).when(self.query.users,|c|c.child("Only administrators can open this page. Sharing the link does not grant access."))
                    .child(
                        button(cx, "copy-team-link", "Copy link", move |d, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            d.notice = "Link copied".into();
                        })
                        .primary(),
                    )
                    .child(self.notice.clone());
            }
            Editor::Access(name) => {
                submit = None;
                body = body.child(heading(format!("Effective access · {name}")));
                if self.loading {
                    body = body.child("Loading…");
                } else {
                    body = body.children(self.page.access.iter().cloned());
                }
            }
            Editor::Confirm(name, Action::EndSessions { .. }) => {
                submit = Some("End all sessions");
                body=body.child(heading("End all sessions?")).child(format!("End every existing sign-in for {name}? They can sign in again with their current password."));
            }
            Editor::Confirm(name, Action::DeleteUser { .. }) => {
                submit = Some("Delete user");
                body = body
                    .child(heading("Delete user?"))
                    .child(format!("Delete {name} and end their sessions?"));
            }
            Editor::Confirm(label, action) => {
                submit = Some("Confirm");
                body = body.child(heading(label.clone()));
                body=body.child(match action{
                    Action::ChangeTeam{change:Change::Delete,..}=>"Delete this account team? Existing assignments, update references, memberships and subscriptions remain. The team stops new mentions and notification targeting. Saved assignment automations referencing it may reject later writes until reviewed, disabled or retargeted. Boards and user profiles are not deleted. An administrator can restore this team.",
                    Action::ChangeTeam{change:Change::Claim,..}=>"Become the only team owner? Every other owner will remain a member but lose team ownership.",
                    _=>"Confirm this change?"
                });
            }
        }
        let conflict = self.query.users && self.error.starts_with("CONFLICT:");
        if matches!(editor, Editor::Team | Editor::Confirm(..))
            && let Some((_, revision)) = self.revision()
        {
            body = body.child(format!("Based on team revision {revision}."));
            if !self.error.is_empty() {
                body = body
                    .child("Your intended action and original revision are unchanged.")
                    .child(
                        button(cx, "team-review", "Review latest team", |d, _, cx| {
                            d.review_latest(cx)
                        })
                        .disabled(self.busy),
                    );
                submit = Some("Retry original action");
            }
            if let Some(latest) = &self.review {
                body=body.child(format!("Latest saved team: {}, revision {}, {} members. Review its current users/content before retrying.",latest.name,latest.revision,latest.count))
                    .child(button(cx,"team-rebase","Keep this action and retry against reviewed revision",|d,w,cx|d.retry_reviewed(w,cx)).disabled(self.busy));
            }
        }
        if !self.error.is_empty() {
            body = body.child(self.error.clone());
        }
        let mut footer = row().justify_end().child(
            button(
                cx,
                "directory-cancel",
                if conflict && self.query.users {
                    "Discard draft and reload users"
                } else if submit.is_none() {
                    "Close"
                } else {
                    "Cancel"
                },
                move |d, w, cx| {
                    d.dismiss(w, cx);
                    d.error.clear();
                    if conflict {
                        d.load(None, w, cx);
                    }
                },
            )
            .disabled(self.busy),
        );
        if let Some(label) = submit {
            footer = footer.child(
                button(
                    cx,
                    "directory-save",
                    if self.busy && self.sessions {
                        "Ending sessions…"
                    } else if self.busy {
                        "Saving…"
                    } else {
                        label
                    },
                    |d, w, cx| d.save(w, cx),
                )
                .primary()
                .disabled(self.busy || conflict),
            );
        }
        body.child(footer)
    }
}

impl Directory {
    fn admin_sidebar(&self, compact: bool, w: &Window, cx: &Context<Self>) -> impl IntoElement {
        let mut nav = col()
            .id("admin-sidebar")
            .when(!compact, |v| {
                v.h_full()
                    .w((w.viewport_size().width * 0.21).clamp(px(220.), px(288.)))
            })
            .when(compact, |v| {
                v.w_full().max_h(w.viewport_size().height * 0.52 - px(52.))
            })
            .flex_shrink_0()
            .p_4()
            .gap_0()
            .overflow_y_scroll()
            .bg(cx.theme().muted)
            .border_r_1()
            .border_color(cx.theme().border)
            .text_sm()
            .text_color(cx.theme().foreground)
            .when(!compact, |nav| {
                nav.child(
                    button(
                        cx,
                        if self.sidebar_open {
                            "admin-back"
                        } else {
                            "close-directory"
                        },
                        "Back",
                        |d, w, cx| d.back(w, cx),
                    )
                    .icon(IconName::ArrowLeft)
                    .ghost()
                    .justify_start(),
                )
                .child(heading("Administration").px_2().py_4())
            });
        for (label, icon, items) in [
            (
                "General",
                IconName::Settings,
                &["Profile", "User defaults", "Account imports"][..],
            ),
            ("Customization", IconName::Settings2, &["Boards"]),
            ("Directory", IconName::Users, &["Users", "Board ownership"]),
            ("Security", IconName::Lock, &["Sessions", "Admin history"]),
            ("Usage stats", IconName::ChartPie, &["Basic stats"]),
            ("Tidy up", IconName::Archive, &["Board cleanup"]),
            ("Permissions", IconName::Shield, &["Role permissions"]),
        ] {
            let expanded = self.expanded == label;
            nav = nav.child(
                button(
                    cx,
                    format!("admin-section-{label}"),
                    label,
                    move |d, _, _| d.expanded = if expanded { "" } else { label },
                )
                .ghost()
                .icon(icon)
                .w_full()
                .h(px(if compact { 42. } else { 35. }))
                .justify_start()
                .child(div().flex_1())
                .child(if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                }),
            );
            if expanded {
                for &item in items {
                    let sessions = item == "Sessions";
                    let permissions = item == "Role permissions";
                    let ownership = item == "Board ownership";
                    let available = ownership || permissions || sessions || item == "Users";
                    let current = available
                        && sessions == self.sessions
                        && ownership == self.query.ownership
                        && permissions == self.query.permissions;
                    nav = nav.child(
                        div().pl_6().child(
                            button(cx, format!("admin-page-{item}"), item, move |d, w, cx| {
                                d.sidebar_open = false;
                                if !current && available {
                                    let owner = d.owner.clone();
                                    cx.defer_in(w, move |_, w, cx| {
                                        _ = owner.update(cx, |v, cx| {
                                            if ownership {
                                                v.open_ownership(w, cx)
                                            } else if permissions {
                                                v.open_permissions(w, cx)
                                            } else if sessions {
                                                v.open_sessions(w, cx)
                                            } else {
                                                v.open_users(w, cx)
                                            }
                                        });
                                    });
                                }
                            })
                            .ghost()
                            .disabled(!available)
                            .w_full()
                            .h(px(if compact { 42. } else { 35. }))
                            .justify_start()
                            .when(current, |b| {
                                b.bg(cx.theme().accent)
                                    .border_l_2()
                                    .border_color(cx.theme().primary)
                            }),
                        ),
                    );
                }
            }
        }
        nav
    }
}

impl Render for Directory {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let users = self.query.users;
        let narrow = self.mobile || w.viewport_size().width <= px(if users { 760. } else { 850. });
        let admin = users && self.page.role == "owner";
        let sidebar = admin && !narrow;
        let (top, bottom) = self.owner.upgrade().map_or((px(0.), px(0.)), |owner| {
            let workspace = owner.read(cx);
            (workspace.safe_top, workspace.safe_bottom)
        });
        let title = if self.query.ownership {
            "Board ownership"
        } else if self.query.permissions {
            "Role permissions"
        } else if self.sessions {
            "Sessions"
        } else if users {
            "Users"
        } else {
            "Teams"
        };
        let mut panel = col()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_sm()
            .when(admin && narrow, |p| {
                p.child(
                    row()
                        .px_2()
                        .py_2()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            button(cx, "admin-back", "Back", |d, w, cx| d.back(w, cx))
                                .icon(IconName::ArrowLeft)
                                .ghost(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Administration"),
                        )
                        .child(
                            button(cx, "admin-switch", "Sections", |d, _, _| {
                                d.sidebar_open = !d.sidebar_open
                            })
                            .ghost(),
                        ),
                )
                .when(self.sidebar_open, |p| {
                    p.child(self.admin_sidebar(true, w, cx))
                })
            })
            .child(
                row()
                    .when(narrow, |r| r.gap_1().px_2().pt_5().pb_2())
                    .when(!narrow, |r| r.px_4().py_3())
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        col()
                            .when(narrow, |c| c.w_full().flex_shrink_0())
                            .when(!narrow, |c| c.flex_1())
                            .when(users, |c| {
                                c.child(div().text_color(cx.theme().muted_foreground).child(
                                    if self.query.permissions {
                                        "Administration / Permissions"
                                    } else if self.sessions {
                                        "Administration / Security"
                                    } else {
                                        "Administration / Directory"
                                    },
                                ))
                            })
                            .child(heading(title))
                            .when(!users && !narrow, |b| {
                                b.child(
                            "Organize your account users into teams and assign them to content.",
                        )
                            }),
                    )
                    .when(
                        admin && !self.sessions && !self.query.permissions && !self.query.ownership,
                        |r| {
                            r.child(
                                button(cx, "manage-teams", "Manage teams", |d, w, cx| {
                                    let owner = d.owner.clone();
                                    cx.defer_in(w, move |_, w, cx| {
                                        _ = owner.update(cx, |v, cx| {
                                            let parent = v.directory.take();
                                            v.open_teams(None, w, cx);
                                            if let Some(child) = &v.directory {
                                                child.update(cx, |d, _| d.parent = parent);
                                            }
                                        });
                                    });
                                })
                                .icon(gpui_kit::assets::IconName::Users),
                            )
                        },
                    )
                    .when(!users || self.page.role == "owner", |r| {
                        r.child(button(cx, "share-teams", "Share", |d, _, _| d.share(None)))
                    })
                    .when(!sidebar && !(admin && narrow), |r| {
                        r.child(
                            button(cx, "close-directory", "×", |d, w, cx| {
                                d.query.team = None;
                                d.back(w, cx)
                            })
                            .ghost()
                            .accessibility_label(if users { "Close users" } else { "Close teams" }),
                        )
                    }),
            );
        if self.loading {
            panel = panel.child(if self.query.ownership {
                "Loading accounts…"
            } else if self.query.permissions {
                "Loading role permissions…"
            } else if self.sessions {
                "Loading sessions…"
            } else if users {
                "Loading users…"
            } else {
                "Loading teams…"
            });
        }
        if self.editor.is_none() {
            if !self.error.is_empty() {
                panel = panel.child(row().px_4().child(self.error.clone()).child(button(
                    cx,
                    "directory-retry",
                    if self.query.ownership && self.error == ownership::DENIED {
                        "Check access again"
                    } else if self.query.ownership || self.sessions || self.query.permissions {
                        "Retry"
                    } else if users {
                        "Reload users"
                    } else {
                        "Retry teams"
                    },
                    |d, w, cx| d.load(None, w, cx),
                )));
            }
            if !self.notice.is_empty() {
                panel = panel.child(div().px_4().child(self.notice.clone()));
            }
            if self.storage_error {
                panel = panel.child(
                    "Team drafts could not be saved. Keep this window open to retain your changes.",
                );
            }
            if let Some(action) = &self.draft {
                let action = action.clone();
                panel = panel.child(
                    row()
                        .px_4()
                        .child(format!(
                            "Saved draft · {}",
                            action_name(&action, &self.page)
                        ))
                        .child(button(cx, "resume-team", "Resume", move |d, w, cx| {
                            d.edit_team(action.clone(), w, cx)
                        }))
                        .child(button(cx, "discard-team", "Discard", |d, _, cx| {
                            d.submitted = false;
                            d.draft = None;
                            d.persist(cx);
                        })),
                );
            }
        }
        if users && self.sessions {
            panel = panel.child(self.session_list(w, cx));
        } else if users && self.users_virtual() {
            panel = panel.child(self.users_list(w, cx));
        } else if !users {
            panel = panel.child(self.teams_page(narrow, w, cx));
        } else {
            panel = panel.child(
                div()
                    .id("directory-body")
                    .track_scroll(&self.body_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(self.users(cx)),
            );
        }
        let mut layer = div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(if self.mobile {
                cx.theme().background
            } else {
                cx.theme().overlay
            })
            .when(self.mobile, |b| b.pt(top).pb(bottom))
            .when(!narrow && !users, |b| b.p_8())
            .when(!narrow && users, |b| b.pt(px(48.)))
            .child(
                div()
                    .flex()
                    .size_full()
                    .min_w_0()
                    .when(sidebar, |b| b.child(self.admin_sidebar(false, w, cx)))
                    .child(panel.flex_1().min_w_0().when(sidebar, |p| p.px_6().pt_4())),
            );
        if let Some(editor) = &self.editor {
            layer = layer.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(cx.theme().overlay)
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_3()
                    .when(self.mobile, |b| b.pt(top + px(12.)).pb(bottom + px(12.)))
                    .child(
                        div()
                            .id("directory-editor")
                            .role(Role::Dialog)
                            .max_h_full()
                            .w_full()
                            .max_w(px(540.))
                            .rounded_lg()
                            .bg(cx.theme().background)
                            .text_color(cx.theme().foreground)
                            .text_sm()
                            .overflow_y_scroll()
                            .child(self.dialog(editor, w, cx)),
                    ),
            );
        }
        div()
            .id("directory")
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .role(Role::Dialog)
            .aria_label(title)
            .on_key_down(cx.listener(|d, e: &gpui_kit::KeyDownEvent, w, cx| {
                if matches!(e.keystroke.key.as_str(), "escape" | "browserback") {
                    d.back(w, cx);
                    cx.stop_propagation();
                }
            }))
            .child(layer)
    }
}
