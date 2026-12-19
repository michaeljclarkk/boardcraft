use super::*;
use crate::groups::OpenView;
use boardcraft_client::{
    BoardIntegration, BoardSummary, HomeData, HomeDestination, HomeWorkspace, InboxNotification,
    MainTableRead, SaveBoardIntegration, SavedView, SearchScopeChoice, ThemePalette, ViewFilters,
    WorkspaceAsset, WorkspaceCollaborator,
};
use gpui_kit::{
    AnyWindowHandle, Bounds, InputEvent, MouseButton, ScrollDelta, TestAppContext, TouchEvent,
    TouchId, TouchPhase, WindowBounds, WindowOptions, point, px, size,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

struct Services;

impl WorkspaceTransport for Services {
    fn directory(
        &self,
        request: boardcraft_client::teams::DirectoryRequest,
    ) -> WorkspaceFuture<boardcraft_client::teams::DirectoryPage> {
        use boardcraft_client::teams::*;
        Box::pin(async move {
            let mut page = DirectoryPage {
                role: "owner".into(),
                current: Uuid::from_u128(601),
                ..Default::default()
            };
            if request.query.ownership {
                let source = OwnershipAccount {
                    id: Uuid::from_u128(601),
                    username: "Source".into(),
                    disabled: true,
                };
                let recipient = OwnershipAccount {
                    id: Uuid::from_u128(602),
                    username: "Recipient".into(),
                    disabled: false,
                };
                let mut data = OwnershipPage::default();
                match request.action {
                    Some(DirectoryAction::Ownership(OwnershipAction::Preview {
                        current_owner_id,
                        recipient_id,
                        after,
                    })) => {
                        assert_eq!(current_owner_id, Some(source.id));
                        assert_eq!(recipient_id, recipient.id);
                        assert_eq!(after, None);
                        data.boards = vec![OwnershipBoard {
                            board_id: Uuid::from_u128(603),
                            revision: 12,
                            name: None,
                        }];
                    }
                    Some(DirectoryAction::Ownership(OwnershipAction::Add {
                        selection, ..
                    })) => {
                        assert_eq!(selection, vec![(Uuid::from_u128(603), 12)]);
                        data.result = Some((0, 1));
                    }
                    _ => {
                        data.sources = vec![source];
                        data.recipients = vec![recipient];
                    }
                }
                page.ownership = Some(data);
                return Ok(page);
            }
            match request.action {
                Some(DirectoryAction::SaveUser { username, .. }) if username.trim().is_empty() => {
                    page.error = Some("Enter a username".into())
                }
                Some(DirectoryAction::ApiKey { operation, .. }) => {
                    page.key = Some(KeyStatus {
                        revision: 1,
                        prefix: Some("test".into()),
                        secret: (operation == KeyOperation::Reveal).then(|| "test-only-key".into()),
                        ..Default::default()
                    });
                }
                Some(DirectoryAction::WorkspaceAccess { id, change }) => {
                    let editing = matches!(
                        change,
                        WorkspaceChange::Create { .. } | WorkspaceChange::Rename { .. }
                    );
                    let recovery = matches!(change, WorkspaceChange::Recovery);
                    let entry = WorkspaceEntry {
                        id: if recovery { Uuid::from_u128(1) } else { id },
                        name: match &change {
                            WorkspaceChange::Create { name }
                            | WorkspaceChange::Rename { name, .. } => name.clone(),
                            _ => "Review".into(),
                        },
                        revision: 2,
                        active: !recovery && !matches!(change, WorkspaceChange::Delete { .. }),
                        archived: recovery,
                        open: true,
                    };
                    if editing && entry.name == "Taken" {
                        page.error = Some("Name already used".into());
                    }
                    page.workspaces.push(entry);
                    let account = Uuid::from_u128(602);
                    let joined = matches!(change, WorkspaceChange::Member { account: id, joined: true } if id == account);
                    page.sharing = Some(WorkspaceSharing {
                        creator: page.current,
                        members: if joined { vec![account] } else { vec![] },
                        ..Default::default()
                    });
                    page.people = [page.current, account]
                        .into_iter()
                        .map(|id| TeamPerson {
                            id,
                            name: if id == account { "Member" } else { "Creator" }.into(),
                            email: String::new(),
                            title: String::new(),
                            role: "member".into(),
                            avatar: None,
                            owner: id == page.current,
                        })
                        .collect();
                }
                Some(DirectoryAction::CreateTeam { name, .. }) if name.trim().is_empty() => {
                    page.error = Some("Enter a team name".into())
                }
                _ => (),
            }
            Ok(page)
        })
    }
    fn list_boards(&self) -> WorkspaceFuture<Vec<BoardRecord>> {
        Box::pin(async {
            Ok(vec![BoardRecord {
                id: Uuid::from_u128(201),
                workspace_id: Uuid::from_u128(1),
                name: "Review".into(),
                ..BoardRecord::default()
            }])
        })
    }
    fn notifications(&self) -> WorkspaceFuture<NotificationInbox> {
        Box::pin(async {
            Ok(NotificationInbox {
                has_more: false,
                unread: 1,
                notifications: vec![InboxNotification {
                    sender_name: String::new(),
                    excerpt: None,
                    push_eligible: false,
                    dont_miss_root: None,
                    id: Uuid::from_u128(900),
                    board_id: Uuid::from_u128(201),
                    item_id: Uuid::from_u128(61),
                    automation_id: None,
                    kind: "automation".into(),
                    title: "Review ready".into(),
                    message: "Changed".into(),
                    board_name: "Review".into(),
                    item_name: "Review".into(),
                    automation_name: None,
                    created_at: "2026-11-28T11:00:00Z".into(),
                    created_at_iso: "2026-11-28T11:00:00Z".into(),
                    read_at: None,
                    seen_at: None,
                }],
            })
        })
    }
    fn notification_action(&self, _: NotificationAction) -> WorkspaceFuture<()> {
        Box::pin(async { Ok(()) })
    }
    fn mark_seen(&self, _: Vec<Uuid>) -> WorkspaceFuture<()> {
        Box::pin(async { Ok(()) })
    }
    fn board_log(&self, _: Uuid, _: BoardLogQuery) -> WorkspaceFuture<BoardLogPage> {
        Box::pin(async {
            Ok(BoardLogPage {
                entries: vec![boardcraft_client::BoardLogEntry {
                    id: "950".into(),
                    item_id: Some(Uuid::from_u128(59)),
                    item_name: "Review".into(),
                    actor_name: "Review".into(),
                    occurred_at: "2026-12-04T03:00:00Z".into(),
                    description: "Changed Status".into(),
                    field: "Status".into(),
                    before: "Working on it".into(),
                    after: "Done".into(),
                    revision: 3,
                    ..Default::default()
                }],
                ..Default::default()
            })
        })
    }
    fn people(&self, _: String) -> WorkspaceFuture<Vec<DirectoryUser>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn board_link(&self, board: Uuid) -> String {
        format!("http://127.0.0.1:4321/web/boards/{board}")
    }
}

#[derive(Default)]
struct AuxiliaryState {
    create_board_requests: RefCell<Vec<CreateBoard>>,
    created_board: RefCell<Option<BoardSummary>>,
    create_board_pending: RefCell<Option<futures::channel::oneshot::Receiver<EditError>>>,
    notifications_calls: Cell<usize>,
    notifications_failures: Cell<usize>,
    mark_seen_calls: Cell<usize>,
    mark_seen_failures: Cell<usize>,
    include_unseen_notifications: Cell<bool>,
    search_calls: Cell<usize>,
    search_failures: Cell<usize>,
    last_search: RefCell<GlobalSearchInput>,
    reject_notifications: Cell<bool>,
    home_calls: Cell<usize>,
    home_failures: Cell<usize>,
    workspace_details_failure: Cell<Option<EditError>>,
    include_workspace_template: bool,
    favorite_calls: Cell<usize>,
    favorite_failures: Cell<usize>,
    favorite: Cell<bool>,
    multiple_workspaces: bool,
    extra_workspaces: bool,
    archived_workspace: bool,
    change_type_record: RefCell<Option<BoardRecord>>,
    integrations: RefCell<Vec<BoardIntegration>>,
    saved_integrations: RefCell<Vec<SaveBoardIntegration>>,
    record_calls: Cell<usize>,
    activity_rows: Cell<usize>,
    activity_calls: Cell<usize>,
    conflicts: Cell<usize>,
}

#[derive(Clone)]
struct AuxiliaryServices {
    state: Rc<AuxiliaryState>,
}

impl AuxiliaryServices {
    fn new(state: Rc<AuxiliaryState>) -> Self {
        Self { state }
    }
}

impl WorkspaceTransport for AuxiliaryServices {
    fn list_boards(&self) -> WorkspaceFuture<Vec<BoardRecord>> {
        let multiple = self.state.multiple_workspaces;
        let extra = self.state.extra_workspaces;
        let template = self.state.include_workspace_template;
        let created = self.state.created_board.borrow().clone();
        Box::pin(async move {
            let mut boards = vec![BoardRecord {
                id: Uuid::from_u128(201),
                workspace_id: Uuid::from_u128(1),
                name: "Review".into(),
                ..BoardRecord::default()
            }];
            if multiple {
                boards.push(BoardRecord {
                    id: Uuid::from_u128(202),
                    workspace_id: Uuid::from_u128(2),
                    name: "Review".into(),
                    ..BoardRecord::default()
                });
            }
            if template {
                boards.push(BoardRecord {
                    id: Uuid::from_u128(203),
                    workspace_id: Uuid::from_u128(1),
                    name: "Artwork template".into(),
                    is_template: true,
                    access_type: "main".into(),
                    ..BoardRecord::default()
                });
            }
            if extra {
                boards.push(BoardRecord {
                    id: Uuid::from_u128(211),
                    workspace_id: Uuid::from_u128(11),
                    name: "Review".into(),
                    ..BoardRecord::default()
                });
            }
            boards.extend(created.map(|board| BoardRecord {
                id: board.id,
                workspace_id: board.workspace_id,
                name: board.name,
                ..BoardRecord::default()
            }));
            Ok(boards)
        })
    }

    fn create_board(&self, input: CreateBoard) -> WorkspaceFuture<BoardSummary> {
        self.state
            .create_board_requests
            .borrow_mut()
            .push(input.clone());
        let pending = self.state.create_board_pending.borrow_mut().take();
        let state = self.state.clone();
        Box::pin(async move {
            if let Some(pending) = pending {
                return Err(pending.await.unwrap());
            }
            let board = BoardSummary {
                id: input.id,
                workspace_id: input.workspace_id,
                name: input.name,
            };
            state.created_board.replace(Some(board.clone()));
            Ok(board)
        })
    }

    fn workspace_details(&self, workspace: Uuid) -> WorkspaceFuture<WorkspaceDetails> {
        let state = self.state.clone();
        Box::pin(async move {
            if let Some(error) = state.workspace_details_failure.take() {
                return Err(error);
            }
            let asset = |id, is_template| WorkspaceAsset {
                board_id: Uuid::from_u128(id),
                creator: Some("Alex".into()),
                created_at: Some("2026-11-28T10:30:00Z".into()),
                modified_at: None,
                folder: Some("Project planning".into()),
                is_template,
                favorite: is_template,
            };
            Ok(if workspace == Uuid::from_u128(1) {
                WorkspaceDetails {
                    assets: vec![asset(201, false), asset(203, true), asset(205, false)],
                    collaborators: Some(vec![WorkspaceCollaborator {
                        name: "Alex".into(),
                        title: Some("Designer".into()),
                        email: None,
                        owner: true,
                    }]),
                }
            } else {
                WorkspaceDetails {
                    assets: vec![asset(202, false)],
                    collaborators: None,
                }
            })
        })
    }

    fn notifications(&self) -> WorkspaceFuture<NotificationInbox> {
        let state = self.state.clone();
        Box::pin(async move {
            state
                .notifications_calls
                .set(state.notifications_calls.get() + 1);
            if state.reject_notifications.get() {
                return Err(EditError::SessionRejected);
            }
            let failures = state.notifications_failures.get();
            if failures > 0 {
                state.notifications_failures.set(failures - 1);
                return Err(EditError::Transport);
            }
            let notifications = if state.include_unseen_notifications.get() {
                vec![InboxNotification {
                    sender_name: String::new(),
                    excerpt: None,
                    push_eligible: false,
                    dont_miss_root: None,
                    id: Uuid::from_u128(901),
                    board_id: Uuid::from_u128(201),
                    item_id: Uuid::from_u128(61),
                    automation_id: None,
                    kind: "automation".into(),
                    title: "Review ready".into(),
                    message: "Changed".into(),
                    board_name: "Review".into(),
                    item_name: "Review".into(),
                    automation_name: None,
                    created_at: "2026-11-28T11:00:00Z".into(),
                    created_at_iso: "2026-11-28T11:00:00Z".into(),
                    read_at: None,
                    seen_at: None,
                }]
            } else {
                Vec::new()
            };
            Ok(NotificationInbox {
                has_more: false,
                unread: notifications.len() as i64,
                notifications,
            })
        })
    }

    fn notification_action(&self, _: NotificationAction) -> WorkspaceFuture<()> {
        Box::pin(async { Ok(()) })
    }

    fn mark_seen(&self, _: Vec<Uuid>) -> WorkspaceFuture<()> {
        let state = self.state.clone();
        Box::pin(async move {
            state.mark_seen_calls.set(state.mark_seen_calls.get() + 1);
            let failures = state.mark_seen_failures.get();
            if failures > 0 {
                state.mark_seen_failures.set(failures - 1);
                Err(EditError::Transport)
            } else {
                Ok(())
            }
        })
    }

    fn board_log(&self, _: Uuid, query: BoardLogQuery) -> WorkspaceFuture<BoardLogPage> {
        let state = self.state.clone();
        Box::pin(async move {
            if query.tab != "viewers" {
                state.activity_calls.set(state.activity_calls.get() + 1);
            }
            let total = state.activity_rows.get();
            let offset = query.offset as usize;
            let end = total.min(offset + 50);
            Ok(BoardLogPage {
                entries: (offset..end)
                    .map(|index| boardcraft_client::BoardLogEntry {
                        id: index.to_string(),
                        actor_name: "Review".into(),
                        field: "Status".into(),
                        before: "Working on it".into(),
                        after: "Done".into(),
                        ..Default::default()
                    })
                    .collect(),
                has_more: end < total,
                ..Default::default()
            })
        })
    }

    fn people(&self, _: String) -> WorkspaceFuture<Vec<DirectoryUser>> {
        let state = self.state.clone();
        Box::pin(async move {
            Ok(if state.change_type_record.borrow().is_some() {
                vec![DirectoryUser {
                    id: Uuid::from_u128(701),
                    username: "Review".into(),
                    email: "review@example.invalid".into(),
                    role: "Member".into(),
                    active: true,
                    teams: Vec::new(),
                }]
            } else {
                Vec::new()
            })
        })
    }

    /// The board's own record. The Change type editor reads it on open so its
    /// access type, revision and subscriber preselect never depend on which
    /// catalogue field (or how old a list entry) it was opened from.
    fn board_record(&self, board: Uuid) -> WorkspaceFuture<BoardRecord> {
        let state = self.state.clone();
        Box::pin(async move {
            state.record_calls.set(state.record_calls.get() + 1);
            state
                .change_type_record
                .borrow()
                .clone()
                .filter(|record| record.id == board)
                .ok_or(EditError::Missing)
        })
    }

    fn integrations(&self, _: Uuid) -> WorkspaceFuture<Vec<BoardIntegration>> {
        let state = self.state.clone();
        Box::pin(async move { Ok(state.integrations.borrow().clone()) })
    }

    fn save_integration(
        &self,
        board: Uuid,
        input: SaveBoardIntegration,
    ) -> WorkspaceFuture<BoardIntegration> {
        let state = self.state.clone();
        Box::pin(async move {
            let stored = state.integrations.borrow().clone();
            let existing = stored.iter().find(|row| row.id == input.id);
            if existing.map_or(input.revision != 0, |row| row.revision != input.revision) {
                return Err(EditError::Conflict);
            }
            if input.enabled && input.token.is_none() && !existing.is_some_and(|row| row.has_token)
            {
                return Err(EditError::InvalidDraft);
            }
            let entry = BoardIntegration {
                id: input.id,
                board_id: board,
                revision: existing.map_or(1, |row| row.revision + 1),
                name: input.name.clone(),
                kind: input.kind.clone(),
                group_id: input.group_id.clone(),
                phone_column_id: input.phone_column_id,
                reported_by_column_id: input.reported_by_column_id,
                message_column_id: input.message_column_id,
                enabled: input.enabled,
                has_token: input.token.is_some() || existing.is_some_and(|row| row.has_token),
                actor_id: Uuid::from_u128(601),
                created_by: Uuid::from_u128(601),
            };
            state.saved_integrations.borrow_mut().push(input.clone());
            let mut rows = state.integrations.borrow_mut();
            rows.retain(|row| row.id != entry.id);
            rows.insert(0, entry.clone());
            Ok(entry)
        })
    }

    fn search_home(&self) -> WorkspaceFuture<SearchHome> {
        Box::pin(async {
            let board = Uuid::from_u128(201);
            Ok(SearchHome {
                boards: vec![SearchScopeChoice {
                    id: board.to_string(),
                    name: "Review".into(),
                    board_id: Some(board),
                    workspace_id: Some(Uuid::from_u128(1)),
                }],
                ..SearchHome::default()
            })
        })
    }

    fn global_search(&self, input: GlobalSearchInput) -> WorkspaceFuture<GlobalSearchPage> {
        let state = self.state.clone();
        Box::pin(async move {
            state.search_calls.set(state.search_calls.get() + 1);
            *state.last_search.borrow_mut() = input.clone();
            let failures = state.search_failures.get();
            if failures > 0 {
                state.search_failures.set(failures - 1);
                Err(EditError::Transport)
            } else {
                let quick = input.mode == SearchMode::Quick;
                let results = (!input.query.is_empty())
                    .then(|| GlobalSearchResult {
                        key: "review".into(),
                        kind: if quick {
                            SearchResultKind::Board
                        } else {
                            SearchResultKind::Item
                        },
                        board_id: Some(Uuid::from_u128(201)),
                        item_id: (!quick).then(|| Uuid::from_u128(61)),
                        title: "Review".into(),
                        ..Default::default()
                    })
                    .into_iter()
                    .collect::<Vec<_>>();
                Ok(GlobalSearchPage {
                    total_count: results.len(),
                    results,
                    ..Default::default()
                })
            }
        })
    }

    fn home(&self, _appearance: &str) -> WorkspaceFuture<HomeData> {
        let state = self.state.clone();
        Box::pin(async move {
            state.home_calls.set(state.home_calls.get() + 1);
            let failures = state.home_failures.get();
            if failures > 0 {
                state.home_failures.set(failures - 1);
                return Err(EditError::Transport);
            }
            let favorite = state.favorite.get();
            let review = HomeDestination {
                board_id: Uuid::from_u128(202),
                name: "Review".into(),
                workspace_name: if state.multiple_workspaces {
                    "Projects"
                } else {
                    "boardcraft"
                }
                .into(),
                favorite,
            };
            let mut workspaces = vec![HomeWorkspace {
                id: Uuid::from_u128(1),
                name: "boardcraft".into(),
                state: "active".into(),
            }];
            if state.multiple_workspaces {
                workspaces.push(HomeWorkspace {
                    id: Uuid::from_u128(2),
                    name: "Projects".into(),
                    state: "active".into(),
                });
            }
            if state.extra_workspaces {
                workspaces.extend((3..=10).map(|id| HomeWorkspace {
                    id: Uuid::from_u128(id),
                    name: format!("Workspace {id}"),
                    state: "active".into(),
                }));
                workspaces.push(HomeWorkspace {
                    id: Uuid::from_u128(11),
                    name: "Remote Research".into(),
                    state: "active".into(),
                });
            }
            if state.archived_workspace {
                workspaces.push(HomeWorkspace {
                    id: Uuid::from_u128(12),
                    name: "Archived research".into(),
                    state: "archived".into(),
                });
            }
            Ok(HomeData {
                person_name: "The Owner".into(),
                can_create_board: true,
                unread: 2,
                favorites: favorite.then(|| review.clone()).into_iter().collect(),
                recent: vec![review],
                workspaces,
                theme: ThemePalette {
                    mode: "dark".into(),
                    background: "#181B22".into(),
                    home_background: "#1C1F25".into(),
                    surface: "#25262A".into(),
                    raised: "#34363B".into(),
                    foreground: "#F1F3F6".into(),
                    secondary: "#B7BBC5".into(),
                    accent: "#0073EA".into(),
                    selected: "#133774".into(),
                    outline: "#5F626A".into(),
                    link: "#86B7FF".into(),
                    favorites: "#6866FF".into(),
                    favorite_star: "#FFD600".into(),
                    art: "#5554C6".into(),
                    art_panel: "#F1F2F6".into(),
                    art_row: "#CED1D8".into(),
                    art_green: "#00C875".into(),
                    art_amber: "#FDCA00".into(),
                    art_red: "#F55B7D".into(),
                },
            })
        })
    }

    fn set_board_favorite(&self, _: Uuid, favorite: bool) -> WorkspaceFuture<()> {
        let state = self.state.clone();
        Box::pin(async move {
            state.favorite_calls.set(state.favorite_calls.get() + 1);
            let failures = state.favorite_failures.get();
            if failures > 0 {
                state.favorite_failures.set(failures - 1);
                return Err(EditError::Transport);
            }
            state.favorite.set(favorite);
            Ok(())
        })
    }

    fn board_link(&self, board: Uuid) -> String {
        format!("http://127.0.0.1:4321/web/boards/{board}")
    }

    fn server_label(&self) -> String {
        "127.0.0.1:5085".into()
    }

    fn theme(&self, _: &str, appearance: &str) -> WorkspaceFuture<boardcraft_client::ThemeState> {
        let palette = ThemePalette::for_preference("dark", appearance);
        Box::pin(async move {
            Ok(ThemeState {
                preference: "dark".into(),
                palette,
            })
        })
    }

    fn set_theme_preference(
        &self,
        _: &str,
        preference: &str,
        appearance: &str,
    ) -> WorkspaceFuture<boardcraft_client::ThemeState> {
        let preference = preference.to_owned();
        let palette = ThemePalette::for_preference(&preference, appearance);
        Box::pin(async move {
            Ok(ThemeState {
                preference,
                palette,
            })
        })
    }

    fn personal_profile(&self) -> WorkspaceFuture<boardcraft_client::PersonalProfile> {
        Box::pin(async {
            Ok(boardcraft_client::PersonalProfile {
                revision: 0,
                id: "0b3d8b5e-8f5f-4b6c-9c0f-2f1b7a6d4c11".into(),
                name: "The Owner".into(),
                email: Some("owner@example.test".into()),
                role: "owner".into(),
                title: None,
                phone: None,
                mobile_phone: None,
                location: None,
                birthday: None,
                work_anniversary: None,
                avatar_data_url: None,
            })
        })
    }

    fn pal_settings(
        &self,
        edit: boardcraft_client::PalEdit,
    ) -> WorkspaceFuture<boardcraft_client::PalSettings> {
        use boardcraft_client::{PalEdit, PalPersonal, PalProvider, PalSettings};
        Box::pin(async move {
            let personal = match edit {
                PalEdit::Personal(mut value) => {
                    value.revision += 1;
                    value
                }
                _ => PalPersonal {
                    name: "Pal".into(),
                    personality: "Short replies".into(),
                    default_personality: "Explain your reasoning".into(),
                    owner_id: "0b3d8b5e-8f5f-4b6c-9c0f-2f1b7a6d4c11".into(),
                    ..Default::default()
                },
            };
            Ok(PalSettings {
                personal,
                providers: vec![PalProvider {
                    provider: "OPEN_AI".into(),
                    ..Default::default()
                }],
                ..Default::default()
            })
        })
    }

    fn personal_settings(
        &self,
        edit: Option<boardcraft_client::PersonalEdit>,
    ) -> WorkspaceFuture<boardcraft_client::PersonalSettings> {
        use boardcraft_client::{PersonalEdit as Edit, PersonalSettings};
        let state = self.state.clone();
        Box::pin(async move {
            let mut user = PersonalSettings {
                id: "0b3d8b5e-8f5f-4b6c-9c0f-2f1b7a6d4c11".into(),
                name: "The Owner".into(),
                email: Some("owner@example.test".into()),
                current_year: 2026,
                email_status: "Notification delivery is not configured in this build.".into(),
                ..Default::default()
            };
            if let Some(edit) = edit {
                match edit {
                    Edit::WorkingStatus {
                        expected_revision,
                        working_status,
                    } => {
                        user.revision = expected_revision + 1;
                        user.effective_working_status = working_status.kind.clone();
                        user.working_status = working_status;
                    }
                    Edit::Channels {
                        expected_revision,
                        email,
                        notification_preferences,
                        notification_channels,
                    } => {
                        let conflicts = state.conflicts.get();
                        if conflicts > 0 {
                            state.conflicts.set(conflicts - 1);
                            return Err(EditError::Conflict);
                        }
                        user.revision = expected_revision + 1;
                        user.email = email;
                        user.notification_preferences = notification_preferences;
                        user.notification_channels = notification_channels;
                    }
                    Edit::Profile {
                        expected_revision,
                        name,
                        email,
                        profile,
                    } => {
                        if state.conflicts.get() > 0 {
                            state.conflicts.set(state.conflicts.get() - 1);
                            return Err(EditError::Conflict);
                        }
                        user.revision = expected_revision + 1;
                        user.name = name;
                        user.email = email;
                        user.profile = profile;
                    }
                    other => panic!("Unexpected personal edit {other:?}"),
                }
            }
            Ok(user)
        })
    }
}
pub(super) struct Visit {
    pub(super) workspace: Entity<Workspace>,
    rejected: usize,
    _events: Subscription,
}
impl Render for Visit {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.workspace.clone()
    }
}

fn read() -> MainTableRead {
    let groups = serde_json::from_value(serde_json::json!([{
        "id":"work", "name":"Work", "colour":"#579bfc", "revision":1, "collapsed":true,
        "items":[
            {"id":Uuid::from_u128(59),"title":"Review","revision":1},
            {"id":Uuid::from_u128(61),"title":"Review","revision":1}
        ]
    }]))
    .unwrap();
    MainTableRead::from_response(groups, 1, 1, true, true).unwrap()
}

fn read_open() -> MainTableRead {
    let groups = serde_json::from_value(serde_json::json!([{
        "id":"work", "name":"Work", "colour":"#579bfc", "revision":1, "collapsed":false,
        "items":[
            {"id":Uuid::from_u128(59),"title":"Review","revision":1},
            {"id":Uuid::from_u128(61),"title":"Review","revision":1}
        ]
    }]))
    .unwrap();
    MainTableRead::from_response(groups, 1, 1, true, true).unwrap()
}

pub(super) fn visit(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Visit>) {
    visit_with(cx, Session::with_snapshot_for_tests(read()), None)
}

#[gpui_kit::test]
#[ignore = "Requires the live Software Development fixture on local port 5098"]
fn live_main_table_frame_times(cx: &mut TestAppContext) {
    use crate::session::NativeSessionTransport;
    use boardcraft_client::{Credentials, EditClient};
    use gpui_kit::{ScrollDelta, ScrollEvent, ScrollSource, point};
    use std::{env, time::Instant};

    let board = Uuid::parse_str("7ca3ea3a-bce2-4770-ba04-12820d6764f1").unwrap();
    let client = EditClient::sign_in(
        5098,
        Credentials {
            identifier: env::var("BOARDCRAFT_ADMIN_USERNAME").expect("local admin username"),
            password: env::var("BOARDCRAFT_ADMIN_PASSWORD").expect("local admin password"),
        },
    )
    .expect("sign into the local fixture");
    let row_count: usize = client
        .read_main_table_structure(board)
        .expect("live board structure")
        .groups()
        .iter()
        .map(|group| group.item_count())
        .sum();
    let row_id = |offset| {
        let page = client
            .read_main_table_window(board, offset, 1)
            .expect("read the expected row");
        page.items[0].id
    };
    let first_row = row_id(0);
    let last_row = row_id(row_count - 1);
    let executor = cx.update(|cx| cx.background_executor().clone());
    let transport = Rc::new(NativeSessionTransport::new(client.clone(), executor));
    let (window, visit) = visit_open(
        cx,
        Session::new(transport.clone()),
        UiPresentation::Desktop,
        None,
        transport,
    );
    cx.simulate_window_resize(window, size(px(1920.), px(1032.)));
    let workspace = cx.update(|cx| visit.read(cx).workspace.clone());
    let started = Instant::now();
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |view, cx| {
            view.navigate(Some(BoardDestination::board(board)), w, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    let table = cx
        .update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let table = workspace.read(cx).table.clone().expect("live table");
            assert_eq!(table.read(cx).row_window_position(0).0, Some(first_row));
            table
        })
        .unwrap();
    println!("board_open_us,{}", started.elapsed().as_micros());

    let frame = |cx: &mut TestAppContext, phase: &str, sample: usize, delta: f32| {
        let before = cx.update(|cx| table.read(cx).row_window_position(0).1);
        Table::take_board_bands_timing();
        let started = Instant::now();
        cx.update_window(window, |_, w, cx| {
            let position = w.find("content-scroll").bounds().center();
            w.dispatch_event(
                ScrollEvent {
                    position,
                    delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
                    modifiers: Default::default(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                }
                .to_platform_input(),
                cx,
            );
        })
        .unwrap();
        let draw = cx
            .update_window(window, |_, w, cx| {
                let started = Instant::now();
                w.draw(cx).clear(cx);
                started.elapsed()
            })
            .unwrap();
        let input_and_draw = started.elapsed();
        let (bands, plans) = Table::take_board_bands_timing();
        let after = cx.update(|cx| table.read(cx).row_window_position(0).1);
        assert_ne!(after, before, "{phase} sample {sample} must scroll");
        println!(
            "{phase},{sample},{},{},{},{plans}",
            input_and_draw.as_micros(),
            draw.as_micros(),
            bands.as_micros()
        );
    };

    println!("phase,sample,input_and_draw_us,explicit_draw_us,board_bands_us,board_bands_count");
    for sample in 0..32 {
        frame(
            cx,
            "loaded",
            sample,
            if sample % 2 == 0 { -144. } else { 144. },
        );
    }
    cx.update(|cx| {
        workspace.update(cx, |view, _| {
            // attach_table installs the Table observer before the event subscriptions.
            drop(view.events.remove(0));
        });
    });
    for sample in 0..32 {
        frame(
            cx,
            "loaded_without_workspace_notify",
            sample,
            if sample % 2 == 0 { -144. } else { 144. },
        );
    }
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |view, cx| view.attach_table(&table, w, cx));
    })
    .unwrap();

    cx.update(|cx| assert_eq!(table.read(cx).row_window_position(row_count - 1).0, None));
    frame(cx, "unloaded", 0, -1_000_000.);
    let offset = (row_count - 1) / 48 * 48;
    let requested = Instant::now();
    let bottom = client
        .read_main_table_window(board, offset, row_count - offset)
        .expect("read the final page");
    println!("bottom_page_fetch_us,{}", requested.elapsed().as_micros());
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |table, cx| table.complete_window_in_test(bottom, w, cx));
    })
    .unwrap();
    cx.update_window(window, |_, w, cx| {
        let started = Instant::now();
        w.draw(cx).clear(cx);
        println!("bottom_populated_draw_us,{}", started.elapsed().as_micros());
        assert_eq!(
            table.read(cx).row_window_position(row_count - 1).0,
            Some(last_row)
        );
    })
    .unwrap();
    cx.update(|cx| table.update(cx, |table, _| table.cancel_row_windows()));
    client.logout().expect("end the test session");
}

fn visit_with(
    cx: &mut TestAppContext,
    session: Session,
    destination: Option<BoardDestination>,
) -> (AnyWindowHandle, Entity<Visit>) {
    visit_with_services(cx, session, destination, Rc::new(Services))
}

fn visit_with_services(
    cx: &mut TestAppContext,
    session: Session,
    destination: Option<BoardDestination>,
    services: Rc<dyn WorkspaceTransport>,
) -> (AnyWindowHandle, Entity<Visit>) {
    visit_with_presentation(cx, session, destination, services, UiPresentation::Desktop)
}

fn visit_with_presentation(
    cx: &mut TestAppContext,
    session: Session,
    destination: Option<BoardDestination>,
    services: Rc<dyn WorkspaceTransport>,
    presentation: UiPresentation,
) -> (AnyWindowHandle, Entity<Visit>) {
    let destination = destination.or_else(|| Some(BoardDestination::board(Uuid::from_u128(201))));
    visit_open(cx, session, presentation, destination, services)
}

/// One mount without the test helper's default board, so a mobile launch can
/// reach its own landing page.
fn visit_open(
    cx: &mut TestAppContext,
    session: Session,
    presentation: UiPresentation,
    destination: Option<BoardDestination>,
    services: Rc<dyn WorkspaceTransport>,
) -> (AnyWindowHandle, Entity<Visit>) {
    visit_open_sized(cx, session, presentation, destination, services, 1000.)
}

fn visit_open_sized(
    cx: &mut TestAppContext,
    session: Session,
    presentation: UiPresentation,
    destination: Option<BoardDestination>,
    services: Rc<dyn WorkspaceTransport>,
    height: f32,
) -> (AnyWindowHandle, Entity<Visit>) {
    cx.update(gpui_kit::init);
    let pair = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(1000.), px(height)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    let previous_password = cx.new(|cx| InputState::new(window, cx).masked(true));
                    previous_password.update(cx, |input, cx| input.focus(window, cx));
                    let workspace = cx.new(|cx| {
                        Workspace::new(session, services, presentation, destination, window, cx)
                    });
                    let events = cx.subscribe(&workspace, |visit: &mut Visit, _, event, _| {
                        if matches!(event, WorkspaceEvent::SessionRejected) {
                            visit.rejected += 1;
                        }
                    });
                    Visit {
                        workspace,
                        rejected: 0,
                        _events: events,
                    }
                })
            },
        )
        .unwrap()
    });
    cx.run_until_parked();
    pair
}

#[gpui_kit::test]
fn theme_save_repaints_mobile_home_and_only_system_follows_platform(cx: &mut TestAppContext) {
    let system_light = Rc::new(Cell::new(false));
    let session = Session::with_snapshot_for_tests(read()).with_platform_appearance({
        let system_light = system_light.clone();
        move || Some(system_light.get())
    });
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (_, visit) = visit_open(cx, session, UiPresentation::Mobile, None, services);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update(|cx| {
        workspace.update(cx, |view, cx| {
            assert!(matches!(view.page, Page::Home));
            view.select_theme("night".into(), cx);
        });
    });
    cx.run_until_parked();

    system_light.set(true);
    cx.update(|cx| {
        workspace.update(cx, |view, cx| {
            view.platform_appearance_changed(cx);
            let dusk = ThemePalette::for_preference("night", "light");
            assert_eq!(view.settings.theme_label(), "Dusk");
            assert_eq!(view.home.as_ref().unwrap().theme, dusk);
            assert_eq!(cx.theme().background, home::parse(&dusk.background));
            view.select_theme("system".into(), cx);
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let state = workspace.read(cx).settings.theme.as_ref().unwrap();
        assert_eq!(state.preference, "system");
        assert_eq!(state.palette.mode, "light");
        assert_eq!(
            cx.theme().background,
            home::parse(&state.palette.background)
        );
    });
    system_light.set(false);
    cx.update(|cx| {
        workspace.update(cx, |view, cx| {
            view.platform_appearance_changed(cx);
            let state = view.settings.theme.as_ref().unwrap();
            assert_eq!(state.preference, "system");
            assert_eq!(state.palette.mode, "dark");
            assert_eq!(view.home.as_ref().unwrap().theme, state.palette);
            assert_eq!(
                cx.theme().background,
                home::parse(&state.palette.background)
            );
        });
    });
}

fn visit_home(
    cx: &mut TestAppContext,
    services: Rc<dyn WorkspaceTransport>,
) -> (AnyWindowHandle, Entity<Visit>) {
    visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Mobile,
        None,
        services,
    )
}

#[test]
fn home_greeting_and_initials_follow_the_greeting_rules() {
    assert_eq!(home::greeting_label(Some(0)), "Rise and shine,");
    assert_eq!(home::greeting_label(Some(11)), "Rise and shine,");
    assert_eq!(home::greeting_label(Some(12)), "Good afternoon,");
    assert_eq!(home::greeting_label(Some(17)), "Good afternoon,");
    assert_eq!(home::greeting_label(Some(18)), "Good evening,");
    assert_eq!(home::greeting_label(Some(23)), "Good evening,");
    assert_eq!(home::greeting_label(None), "Rise and shine,");
    assert_eq!(home::initials("The Owner"), "TO");
    assert_eq!(home::initials("Reference"), "R");
    assert_eq!(home::initials("Alex · Owner"), "AO");
    assert_eq!(home::initials("  alice   bob  carol "), "AC");
    assert_eq!(home::initials(""), "T");
}

#[gpui_kit::test]
fn pasted_workspace_chat_link_reopens_the_shared_conversation(cx: &mut TestAppContext) {
    use gpui_kit::EntityInputHandler;
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (window, visit) = visit_home(cx, services);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let id = Uuid::from_u128(201);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("mobile-tab-chats", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        let view = workspace.read(cx);
        let link = view.session.workspace_chat_link(id);
        assert_eq!(view.workspace_chat_link_id(&link), Some(id));
        assert_eq!(
            view.workspace_chat_link_id(&format!("boardcraft://chats/workspaces/{id}")),
            Some(id)
        );
        for invalid in [
            format!("http://other.example{link}"),
            format!("{link}/extra"),
            view.session.workspace_chat_link(Uuid::nil()),
        ] {
            assert_eq!(view.workspace_chat_link_id(&invalid), None);
        }
        view.chats.search.clone().update(cx, |input, cx| {
            input.replace_text_in_range(None, &link, window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let view = workspace.read(cx);
        assert!(matches!(view.page, Page::Chats));
        assert_eq!(view.chats.id, Some(id));
        assert!(view.chats.search.read(cx).value().is_empty());
    });
}

#[gpui_kit::test]
fn mobile_launch_without_a_destination_opens_home_and_its_tab_bar(cx: &mut TestAppContext) {
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (window, visit) = visit_home(cx, services);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Home));
        assert!(window.try_find("mobile-home").is_some());
        assert!(window.try_find("mobile-home-name").is_some());
        assert!(window.try_find("mobile-tab-home").is_some());
        assert!(window.try_find("mobile-tab-notifications").is_some());
        assert!(window.try_find("mobile-tab-chats").is_some());
        assert!(window.try_find("back-to-board").is_none());
        window.click("mobile-tab-notifications", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
        assert!(window.try_find("mobile-tab-bar").is_some());
        assert!(window.try_find("back-to-board").is_none());
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(matches!(workspace.page, Page::Home));
        assert!(workspace.destination.is_none());
    });
}

#[gpui_kit::test]
fn home_profile_opens_app_settings_and_its_real_pages(cx: &mut TestAppContext) {
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (window, visit) = visit_open_sized(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Mobile,
        None,
        services,
        1600.,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("mobile-home-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let view = workspace.read(cx);
        assert!(matches!(view.page, Page::AppSettings));
        assert_eq!(view.settings.section, SettingsSection::Main);
        assert!(window.try_find("mobile-app-settings").is_some());
        assert!(
            window
                .try_find("mobile-app-settings-connection-label")
                .is_some()
        );
        assert!(window.try_find("mobile-app-account").is_some());
        assert!(window.try_find("mobile-app-notifications").is_some());
        assert!(window.try_find("mobile-app-language").is_some());
        assert!(window.try_find("mobile-app-theme").is_some());
        assert!(window.try_find("mobile-app-privacy").is_some());
        assert!(window.try_find("mobile-tab-bar").is_none());
        // The account page is the product's display-only page.
        window.click("mobile-app-account", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            workspace.read(cx).settings.section,
            SettingsSection::Account
        );
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(workspace.read(cx).settings.section, SettingsSection::Main);
    });
    // Theme opens the product's bottom sheet and the choice is persisted.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("mobile-app-theme", cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_sheet(cx));
        window.click("mobile-theme-light", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!window.has_active_sheet(cx));
        let view = workspace.read(cx);
        assert_eq!(
            view.settings
                .theme
                .as_ref()
                .map(|theme| theme.preference.as_str()),
            Some("light")
        );
        window.click("mobile-app-notifications", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let view = workspace.read(cx);
        assert_eq!(view.settings.section, SettingsSection::Notifications);
        assert!(view.settings.accepted.is_some());
        assert!(
            window
                .try_find("mobile-notification-email-enabled")
                .is_some()
        );
        assert!(
            window
                .try_find("mobile-notification-push-enabled")
                .is_some()
        );
        window.scroll(
            "mobile-notification-settings-scroll",
            ScrollDelta::Pixels(point(px(0.), px(-1_000_000.))),
            cx,
        );
        window.render_frame(cx);
        window.click("mobile-notification-settings-save", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let view = workspace.read(cx);
        assert_eq!(
            view.settings.notifications_message.as_str(),
            "Preferences saved"
        );
        assert_eq!(
            view.settings
                .accepted
                .as_ref()
                .map(|accepted| accepted.revision),
            Some(1)
        );
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(workspace.read(cx).settings.section, SettingsSection::Main);
    });
    cx.update_window(window, |_, window, cx| {
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        assert!(matches!(workspace.read(cx).page, Page::Home));
    });
}

#[gpui_kit::test]
fn personal_mobile_pal_resets_and_saves_without_retaining_key_inputs(cx: &mut TestAppContext) {
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (window, visit) = visit_open_sized(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Mobile,
        None,
        services,
        1600.,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("mobile-home-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("mobile-app-pal", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("pal-name").value(), Some("Pal"));
        assert_eq!(workspace.read(cx).settings.section.path(), Some("sidekick"));
        w.click("pal-reset", cx);
        w.render_frame(cx);
        w.click("pal-save", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let pal = workspace.read(cx).settings.pal.as_ref().unwrap().clone();
        pal.update(cx, |pal, cx| {
            pal.check_saved_and_concealed(w, cx);
        });
        w.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| assert!(workspace.read(cx).settings.pal.is_none()));
}

#[gpui_kit::test]
fn personal_mobile_profile_commits_the_selected_name_on_enter(cx: &mut TestAppContext) {
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (window, visit) = visit_open_sized(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Mobile,
        None,
        services,
        1600.,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("mobile-home-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("mobile-app-view-profile", cx);
        w.render_frame(cx);
        w.click("profile-edit-Name", cx);
        w.render_frame(cx);
        w.input("New display name", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let settings = &workspace.read(cx).settings;
        let user = settings.personal.user.as_ref().unwrap();
        assert_eq!(user.revision, 1);
        assert_eq!(user.name, "New display name");
        assert_eq!(user.email.as_deref(), Some("owner@example.test"));
        assert!(settings.personal.retained.fields.is_empty());
        assert_eq!(settings.profile.as_ref().unwrap().name, user.name);
    });
}

#[gpui_kit::test]
fn personal_field_conflicts_and_escape_preserve_other_drafts(cx: &mut TestAppContext) {
    use crate::settings::personal::Field;
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState {
        conflicts: Cell::new(2),
        ..Default::default()
    })));
    let (window, visit) = visit_open_sized(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Mobile,
        None,
        services,
        2000.,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("mobile-home-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("mobile-app-view-profile", cx);
    })
    .unwrap();
    for (id, value) in [
        ("profile-edit-Name", "Draft name"),
        ("profile-edit-Phone", "555 0100"),
    ] {
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
            w.render_frame(cx);
            w.input(value, cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("profile-edit-Name", cx);
        w.render_frame(cx);
        w.input("Cancelled", cx);
        w.press("escape", cx);
        w.render_frame(cx);
        let p = &workspace.read(cx).settings.personal;
        assert_eq!(p.retained.fields[&Field::Name].value, "Draft name");
        assert_eq!(p.retained.fields[&Field::Phone].value, "555 0100");
        w.click("personal-review-Name", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("personal-keep-Name", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let p = &workspace.read(cx).settings.personal;
        assert_eq!(p.user.as_ref().unwrap().name, "Draft name");
        assert!(!p.retained.fields.contains_key(&Field::Name));
        assert_eq!(p.retained.fields[&Field::Phone].revision, 0);
    });
}

#[gpui_kit::test]
fn desktop_launch_without_a_destination_stays_on_the_board_list(cx: &mut TestAppContext) {
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Desktop,
        None,
        services,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::List));
        #[cfg(target_os = "windows")]
        assert!(window.try_find("desktop-frame-rate").is_none());
        #[cfg(not(target_os = "windows"))]
        assert!(
            window
                .find("desktop-frame-rate")
                .value()
                .is_some_and(|value| value.ends_with(" rendered frames per second"))
        );
        assert!(window.try_find("mobile-home").is_none());
        assert!(window.try_find("mobile-tab-bar").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn desktop_workspace_switcher_opens_the_directory_and_board_content(cx: &mut TestAppContext) {
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Desktop,
        None,
        services,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("workspace-switcher-trigger", cx);
        window.render_frame(cx);
        window.click("browse-all-workspaces", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::WorkspaceDirectory));
        window.click(format!("directory-workspace-{}", Uuid::from_u128(1)), cx);
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::ManageWorkspace));
        window.click("workspace-tab-Recents", cx);
        window.render_frame(cx);
        window.click("workspace-tab-Content", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(format!("workspace-asset-{}", Uuid::from_u128(201)), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).displayed_board(),
            Some(Uuid::from_u128(201))
        )
    });
}

#[gpui_kit::test]
fn new_board_keeps_the_selected_workspace_and_retries_the_same_id(cx: &mut TestAppContext) {
    let state = Rc::new(AuxiliaryState {
        multiple_workspaces: true,
        ..Default::default()
    });
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Desktop,
        None,
        Rc::new(AuxiliaryServices::new(state.clone())),
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let workspace_id = Uuid::from_u128(2);
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |view, cx| view.manage_workspace(workspace_id, w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    let open_dialog = |label: &'static str, cx: &mut TestAppContext| {
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("workspace-add-content", cx);
            w.render_frame(cx);
            let button = w.find_by_label(label);
            let menu = button
                .path()
                .iter()
                .rev()
                .find(|id| matches!(id, gpui_kit::ElementId::View(_)))
                .unwrap()
                .clone();
            w.within(menu)
                .click(button.path().last().unwrap().clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    open_dialog("Import data", cx);
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("new-board-create").label(),
            Some("Create and import")
        );
        w.click("new-board-cancel", cx);
    })
    .unwrap();
    cx.run_until_parked();
    open_dialog("New board", cx);
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("new-board-name").focused(), Some(true));
        w.input("   ", cx);
        w.render_frame(cx);
        assert_eq!(w.find("new-board-create").disabled(), Some(true));
        w.press("enter", cx);
        w.click("new-board-cancel", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(state.create_board_requests.borrow().is_empty());
    open_dialog("New board", cx);
    let (respond, pending) = futures::channel::oneshot::channel();
    state.create_board_pending.replace(Some(pending));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("new-board-name").value(), Some(""));
        w.input("  Proofs  ", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("new-board-create").label(), Some("Saving…"));
        assert_eq!(w.find("new-board-cancel").disabled(), Some(true));
        w.press("escape", cx);
        assert!(workspace.read(cx).new_board.is_some());
    })
    .unwrap();
    respond.send(EditError::Transport).unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("new-board-error").role(), Some(Role::Alert));
        assert_eq!(w.find("new-board-name").value(), Some("  Proofs  "));
        w.click("new-board-create", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let requests = state.create_board_requests.borrow();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].workspace_id, workspace_id);
    assert_eq!(requests[0].id, requests[1].id);
    assert_eq!(requests[1].name, "Proofs");
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("new-board-name").is_none());
        assert_eq!(workspace.read(cx).displayed_board(), Some(requests[0].id));
        assert!(w.try_find(format!("board-{}", requests[0].id)).is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn desktop_workspace_details_retry_filter_and_hide_restricted_collaborators(
    cx: &mut TestAppContext,
) {
    let state = Rc::new(AuxiliaryState {
        workspace_details_failure: Cell::new(Some(EditError::PermissionDenied)),
        multiple_workspaces: true,
        include_workspace_template: true,
        ..Default::default()
    });
    let (window, _) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Desktop,
        None,
        Rc::new(AuxiliaryServices::new(state)),
    );
    let review = format!("workspace-asset-{}", Uuid::from_u128(201));
    let template = format!("workspace-asset-{}", Uuid::from_u128(203));
    let shared = format!("workspace-asset-{}", Uuid::from_u128(202));
    let unauthorized = format!("workspace-asset-{}", Uuid::from_u128(205));
    let open_workspace = |cx: &mut TestAppContext, id| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("workspace-switcher-trigger", cx);
            window.render_frame(cx);
            window.click("browse-all-workspaces", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(format!("directory-workspace-{}", Uuid::from_u128(id)), cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    open_workspace(cx, 1);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("workspace-tab-Collaborators").is_none());
        assert!(window.try_find(review.clone()).is_none());
        window.click("refresh-workspace-details", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("refresh-workspace-details").is_none());
        let review_row = window.find(review.clone()).bounds();
        let template_row = window.find(template.clone()).bounds();
        assert!(review_row.origin.y < template_row.origin.y);
        assert!(window.try_find(unauthorized).is_none());
        window.click("workspace-tab-Collaborators", cx);
        window.render_frame(cx);
        assert!(window.find("workspace-collaborators-scroll").visible());
        window.click("workspace-tab-Content", cx);
        window.render_frame(cx);
        window.click("workspace-asset-search", cx);
        window.input("ArTwOrK", cx);
        assert!(window.try_find(review.clone()).is_none());
        assert!(window.find(template.clone()).visible());
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.click("workspace-asset-filters", cx);
        window.render_frame(cx);
        window.click("workspace-asset-filter", cx);
        window.render_frame(cx);
        window.press("down", cx);
        window.press("down", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(review.clone()).is_none());
        assert!(window.find(template.clone()).visible());
    })
    .unwrap();
    open_workspace(cx, 2);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(review).is_none());
        assert!(window.try_find(template).is_none());
        assert!(window.find(shared).visible());
        assert!(window.try_find("workspace-asset-filter").is_none());
        assert!(window.try_find("workspace-tab-Collaborators").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn desktop_profile_retains_the_board_and_conflicted_notification_draft(cx: &mut TestAppContext) {
    let service = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState {
        conflicts: Cell::new(1),
        ..Default::default()
    })));
    let board = Uuid::from_u128(201);
    let destination = BoardDestination::board(board);
    let (window, visit) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        Some(destination),
        service,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let destination = cx.read(|cx| workspace.read(cx).destination().unwrap());
    assert!(destination.view_id.is_some());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            workspace
                .read(cx)
                .settings
                .theme
                .as_ref()
                .unwrap()
                .preference,
            "dark"
        );
        window.click("desktop-account", cx);
        window.render_frame(cx);
        window.click("desktop-my-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let view = workspace.read(cx);
        assert_eq!(view.destination(), Some(destination));
        assert_eq!(view.displayed_board(), Some(board));
        assert_eq!(view.settings.section, SettingsSection::Profile);
        assert_eq!(view.settings.profile.as_ref().unwrap().name, "The Owner");
        assert!(window.try_find("mobile-app-settings").is_none());
        window.click("desktop-profile-notifications", cx);
        window.render_frame(cx);
        window.click("desktop-notification-push-enabled", cx);
        window.render_frame(cx);
        window.click("desktop-notification-save", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let view = workspace.read(cx);
        assert!(
            view.settings
                .notifications_message
                .contains("changed elsewhere")
        );
        assert!(!view.settings.draft.push_enabled);
        assert_eq!(view.settings.accepted.as_ref().unwrap().revision, 0);
        window.press("escape", cx);
        window.render_frame(cx);
        window.click("settings-keep-draft", cx);
        window.render_frame(cx);
        assert!(!workspace.read(cx).settings_visible());
        assert!(!workspace.read(cx).settings.draft.push_enabled);
        window.click("desktop-account", cx);
        window.render_frame(cx);
        window.click("desktop-notification-settings", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!workspace.read(cx).settings.draft.push_enabled);
        window.click("desktop-notification-save", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        let view = workspace.read(cx);
        assert_eq!(view.settings.accepted.as_ref().unwrap().revision, 1);
        assert_eq!(&view.settings.notifications_message, "Preferences saved");
        window.render_frame(cx);
        window.click("desktop-profile-close", cx);
        window.render_frame(cx);
        assert!(!workspace.read(cx).settings_visible());
        assert_eq!(workspace.read(cx).destination(), Some(destination));
    })
    .unwrap();
}

#[gpui_kit::test]
fn home_favorite_failure_keeps_the_loaded_list_and_retries_the_same_toggle(
    cx: &mut TestAppContext,
) {
    let state = Rc::new(AuxiliaryState {
        favorite_failures: Cell::new(1),
        ..Default::default()
    });
    let services = Rc::new(AuxiliaryServices::new(state.clone()));
    let (window, visit) = visit_home(cx, services);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Home));
        window.click(format!("home-star-{}", Uuid::from_u128(202)), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let workspace = workspace.read(cx);
        assert!(matches!(workspace.page, Page::Home));
        assert_eq!(
            workspace
                .home
                .as_ref()
                .expect("loaded list is kept")
                .recent
                .len(),
            1
        );
        assert_eq!(
            workspace.home_message,
            "Favorites could not be updated. Check your connection and try again."
        );
        assert_eq!(
            workspace.home_failed_favorite,
            Some((Uuid::from_u128(202), true))
        );
        assert!(window.try_find("home-retry").is_some());
        window.click("home-retry", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let workspace = workspace.read(cx);
        assert!(workspace.home_message.is_empty());
        assert!(workspace.home_failed_favorite.is_none());
        assert!(!workspace.home_saving_favorite);
        assert_eq!(workspace.home.as_ref().unwrap().favorites.len(), 1);
        assert_eq!(state.favorite_calls.get(), 2);
        assert!(
            window
                .try_find(format!("home-favorite-{}", Uuid::from_u128(202)))
                .is_some()
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn notification_transport_failure_stays_in_inbox_and_retry_repeats_the_read(
    cx: &mut TestAppContext,
) {
    let state = Rc::new(AuxiliaryState {
        notifications_failures: Cell::new(1),
        ..Default::default()
    });
    let services = Rc::new(AuxiliaryServices::new(state.clone()));
    let (window, visit) =
        visit_with_services(cx, Session::with_snapshot_for_tests(read()), None, services);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("notifications", cx);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
        assert_eq!(
            workspace.read(cx).message,
            "Could not load notifications. Try again."
        );
        assert!(window.try_find("notifications-retry").is_some());
        window.click("notifications-retry", cx);
        assert!(workspace.read(cx).pending);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
        assert!(!workspace.read(cx).pending);
        assert!(workspace.read(cx).message.is_empty());
        assert_eq!(state.notifications_calls.get(), 2);
        assert!(window.try_find("notifications-retry").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn mark_seen_failure_is_visible_in_inbox_and_retry_reloads_notifications(cx: &mut TestAppContext) {
    let state = Rc::new(AuxiliaryState {
        mark_seen_failures: Cell::new(1),
        include_unseen_notifications: Cell::new(true),
        ..Default::default()
    });
    let services = Rc::new(AuxiliaryServices::new(state.clone()));
    let (window, visit) =
        visit_with_services(cx, Session::with_snapshot_for_tests(read()), None, services);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("notifications", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
        assert_eq!(
            workspace.read(cx).message,
            "Could not load notifications. Try again."
        );
        assert_eq!(state.notifications_calls.get(), 1);
        assert_eq!(state.mark_seen_calls.get(), 1);
        assert!(window.try_find("notifications-retry").is_some());
        window.click("notifications-retry", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
        assert!(workspace.read(cx).message.is_empty());
        assert_eq!(state.notifications_calls.get(), 2);
        assert_eq!(state.mark_seen_calls.get(), 2);
    })
    .unwrap();
}

#[test]
fn search_file_target_checks_each_identity_before_reading_bytes() {
    let (board, column, item, file) = (
        Uuid::from_u128(1),
        Uuid::from_u128(2),
        Uuid::from_u128(3),
        Uuid::from_u128(4),
    );
    let mut result = GlobalSearchResult {
        kind: SearchResultKind::File,
        board_id: Some(board),
        item_id: Some(item),
        file_id: Some(file),
        href: format!("/navigation/files/{board}/{column}/{item}/{file}"),
        ..Default::default()
    };
    assert_eq!(
        search_file_target(&result),
        Some((board, Some(column), item, file))
    );
    result.href = format!("/navigation/item-files/{board}/{item}/{file}");
    assert_eq!(search_file_target(&result), Some((board, None, item, file)));
    result.href.push_str("/other");
    assert_eq!(search_file_target(&result), None);
    result.href = format!("/navigation/files/{board}/{column}/{item}/{file}");
    result.item_id = Some(board);
    assert_eq!(search_file_target(&result), None);
}

#[gpui_kit::test]
fn search_address_restores_filters_and_reloads_on_a_remote_rename(cx: &mut TestAppContext) {
    let state = Rc::new(AuxiliaryState::default());
    let (window, visit) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(AuxiliaryServices::new(state.clone())),
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let board = Uuid::from_u128(202);
    let input = boardcraft_client::parse_search_path(&format!(
        "/web/search?q=Review%20notes&boards={board}&types=ITEM&archived=true"
    ));
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |view, cx| view.open_search_address(input, w, cx));
        w.render_frame(cx);
        assert_eq!(w.find("global-search-query").value(), Some("Review notes"));
    })
    .unwrap();
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    let calls = state.search_calls.get();
    assert!(calls > 0);
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |view, cx| {
            view.receive_change(
                ChangeEvent {
                    board_id: board,
                    item_id: Uuid::from_u128(61),
                    seq: 1,
                    kind: ChangeKind::ItemRenamed,
                    cell: None,
                },
                w,
                cx,
            )
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert!(state.search_calls.get() > calls);
    let input = state.last_search.borrow();
    assert_eq!(input.query, "Review notes");
    assert_eq!(input.types, [SearchResultKind::Item]);
    assert_eq!(input.board_ids, [board]);
    assert!(input.include_archived);
}

#[gpui_kit::test]
fn search_update_opens_exact_reply_and_history_returns_to_query(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let origin = cx.read(|cx| workspace.read(cx).destination.unwrap());
    let item = Uuid::from_u128(61);
    let reply = Uuid::from_u128(87);
    let events = Rc::new(RefCell::new(Vec::new()));
    let _subscription = cx.update(|cx| {
        let events = events.clone();
        cx.subscribe(&workspace, move |_, event: &WorkspaceEvent, _| {
            if let WorkspaceEvent::LinkedItemChanged { item, focus, .. } = event {
                events.borrow_mut().push((*item, focus.post_id));
            }
        })
    });
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |view, cx| {
            view.open_global_search(SearchMode::Classic, Some("Review".into()), w, cx);
            view.open_global_search_result(
                &GlobalSearchResult {
                    kind: SearchResultKind::Update,
                    board_id: Some(origin.board_id),
                    item_id: Some(item),
                    post_id: Some(reply),
                    post_is_reply: true,
                    parent_post_id: Some(Uuid::from_u128(86)),
                    ..Default::default()
                },
                w,
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(events.borrow().first(), Some(&(Some(item), Some(reply))));
        workspace.update(cx, |view, cx| view.navigate_history(Some(origin), w, cx));
        w.render_frame(cx);
        assert!(workspace.read(cx).global_search_open);
        assert!(workspace.read(cx).item_screen.is_none());
        assert_eq!(w.find("global-search-query").value(), Some("Review"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn desktop_search_retries_and_ctrl_k_opens_quick_search(cx: &mut TestAppContext) {
    let state = Rc::new(AuxiliaryState {
        search_failures: Cell::new(1),
        ..Default::default()
    });
    let services = Rc::new(AuxiliaryServices::new(state.clone()));
    let (window, visit) =
        visit_with_services(cx, Session::with_snapshot_for_tests(read()), None, services);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("desktop-search-trigger", cx);
        window.render_frame(cx);
        assert!(workspace.read(cx).global_search_open);
        assert_eq!(
            workspace.read(cx).global_search.read(cx).mode(),
            SearchMode::Classic
        );
        window.click("search-tab-People", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(workspace.read(cx).global_search_open);
        assert!(window.try_find("global-search-retry").is_some());
        window.click("global-search-retry", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(workspace.read(cx).global_search_open);
        assert_eq!(state.search_calls.get(), 2);
        assert!(window.try_find("global-search-retry").is_none());
        window.click("add-global-search-filter", cx);
        window.render_frame(cx);
        window.click("choose-search-Board", cx);
        window.render_frame(cx);
        let board = Uuid::from_u128(201);
        window.click(
            gpui_kit::SharedString::from(format!("search-scope-Board-{board}")),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(state.last_search.borrow().board_ids, [Uuid::from_u128(201)]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(workspace.read(cx).global_search_open);
        window.click("finish-global-search-filter", cx);
        window.render_frame(cx);
        window.click("close-search-everything", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!workspace.read(cx).global_search_open);
        window.key_down("ctrl-k", false, cx);
        window.render_frame(cx);
        assert_eq!(
            workspace.read(cx).global_search.read(cx).mode(),
            SearchMode::Quick
        );
        assert!(window.try_find("open-search-everything").is_some());
        window.click("quick-search-Board", cx);
        window.input("Review", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("open-search-result-review", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            workspace.read(cx).displayed_board(),
            Some(Uuid::from_u128(201))
        );
        assert!(!workspace.read(cx).global_search_open);
        assert!(workspace.update(cx, |view, cx| view.back(window, cx)));
        window.render_frame(cx);
        assert!(workspace.read(cx).global_search_open);
        assert_eq!(window.find("global-search-query").value(), Some("Review"));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(state.last_search.borrow().query, "Review");
    assert_eq!(state.last_search.borrow().types, [SearchResultKind::Board]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.key_down("escape", false, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!cx.read(|cx| workspace.read(cx).global_search_open));
}

#[gpui_kit::test]
fn mobile_search_everything_opens_exact_item_and_returns_through_quick_search(
    cx: &mut TestAppContext,
) {
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (window, visit) = visit_home(cx, services);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        tap_home_control(window, "mobile-home-recent-browse", cx);
        window.render_frame(cx);
        window.click("mobile-search-input", cx);
        window.input("Review", cx);
        window.render_frame(cx);
        window.click("mobile-search-everything", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(workspace.read(cx).global_search_open);
        assert_eq!(window.find("global-search-query").value(), Some("Review"));
    })
    .unwrap();
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("open-search-result-review", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Item));
        assert_eq!(
            workspace
                .read(cx)
                .item_screen
                .as_ref()
                .map(|item| item.read(cx).item()),
            Some(Uuid::from_u128(61))
        );
        assert!(workspace.update(cx, |view, cx| view.back(window, cx)));
        window.render_frame(cx);
        assert!(workspace.read(cx).global_search_open);
        assert_eq!(window.find("global-search-query").value(), Some("Review"));
        window.click("search-mobile-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!workspace.read(cx).global_search_open);
        assert!(matches!(workspace.read(cx).page, Page::QuickSearch));
        assert_eq!(window.find("mobile-search-input").value(), Some("Review"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn auxiliary_session_rejection_emits_event_without_generic_failure_page(cx: &mut TestAppContext) {
    let state = Rc::new(AuxiliaryState {
        reject_notifications: Cell::new(true),
        ..Default::default()
    });
    let services = Rc::new(AuxiliaryServices::new(state));
    let (window, visit) =
        visit_with_services(cx, Session::with_snapshot_for_tests(read()), None, services);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("notifications", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(visit.read(cx).rejected, 1);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
        assert!(window.try_find("notifications-retry").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn mobile_board_actions_open_automations_directly(cx: &mut TestAppContext) {
    let (window, _) = visit_with_presentation(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(Services),
        UiPresentation::Mobile,
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.simulate_window_resize(window, size(px(390.), px(844.)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        tap_home_control(w, "mobile-board-more", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let actions = w.find_by_label("Board actions").bounds().center();
        w.dispatch_event(touch(TouchPhase::Started, actions).to_platform_input(), cx);
        w.dispatch_event(touch(TouchPhase::Ended, actions).to_platform_input(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let button = w.find("mobile-board-actions-automations");
        assert_eq!(button.label(), Some("Automations"));
        assert!(
            button.bounds().center().y
                < w.find("mobile-board-actions-activity").bounds().center().y
        );
        tap_home_control(w, "mobile-board-actions-automations", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("mobile-board-actions-automations").is_none());
        assert!(w.find("automation-panel").visible());
        assert!(w.try_find("automation-history").is_none());
        tap_home_control(w, "automation-tab-history", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("automation-history").visible());
        tap_home_control(w, "close-automation-panel", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("automation-panel").is_none());
        assert!(w.find("mobile-board-more").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn mobile_board_actions_open_the_shared_group_editor_first(cx: &mut TestAppContext) {
    let (window, _) = visit_with_presentation(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(Services),
        UiPresentation::Mobile,
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.simulate_window_resize(window, size(px(390.), px(844.)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        tap_home_control(w, "mobile-board-more", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let actions = w.find_by_label("Board actions").bounds().center();
        w.dispatch_event(touch(TouchPhase::Started, actions).to_platform_input(), cx);
        w.dispatch_event(touch(TouchPhase::Ended, actions).to_platform_input(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let id = "mobile-board-actions-add-group";
        let add = w.find(id);
        let import = w.find("mobile-board-actions-import-items");
        assert_eq!(add.label(), Some("Add group"));
        assert!(add.bounds().center().y < import.bounds().center().y);
        assert_ne!(add.disabled(), Some(true));
        tap_home_control(w, id, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("mobile-board-actions-add-group").is_none());
        assert_eq!(w.find("group-name").value(), Some("New group"));
        assert_eq!(w.find("group-name").focused(), Some(true));
        assert_eq!(w.find("confirm").label(), Some("Save group"));
        tap_home_control(w, "cancel", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("group-name").is_none());
        assert!(w.try_find("mobile-board-more").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_header_compact_desktop_keeps_activity_and_share(cx: &mut TestAppContext) {
    let (window, _) = visit_with(cx, Session::with_snapshot_for_tests(read()), None);
    cx.simulate_window_resize(window, size(px(700.), px(720.)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("board-automate").is_none());
        assert!(w.try_find("board-integrate").is_none());
        assert!(w.try_find("mobile-board-more").is_none());
        assert!(w.find("board-activity").visible());
        assert!(w.find("share").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_header_actions_open_automation_and_activity(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, visit) = visit_with(cx, Session::with_snapshot_for_tests(read()), None);
    cx.simulate_window_resize(window, size(px(1440.), px(900.)));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let centers = [
            "board-integrate",
            "board-automate",
            "board-activity",
            "share",
        ]
        .map(|id| w.within("board-header").find(id).bounds().center().x);
        assert!(centers.windows(2).all(|pair| pair[0] < pair[1]));
        w.click("board-automate", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("automation-panel").visible());
        w.click("close-automation-panel", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("board-automate").focused(), Some(true));
        w.click("board-activity", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let workspace = visit.read(cx).workspace.read(cx);
        assert!(matches!(workspace.page, Page::Activity));
        assert_eq!(workspace.activity.page.entries.len(), 1);
    })
    .unwrap();
}

#[gpui_kit::test]
fn mobile_board_share_dismisses_before_navigating_back(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let destination = BoardDestination::view(Uuid::from_u128(201), Some(Uuid::from_u128(701)));
    let (window, visit) = visit_with_presentation(
        cx,
        Session::with_snapshot_and_views_for_tests(read_open(), saved_view_deletion_views()),
        Some(destination),
        Rc::new(Services),
        UiPresentation::Mobile,
    );
    cx.simulate_window_resize(window, size(px(390.), px(844.)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        tap_home_control(w, "mobile-board-more", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let share = w
            .within("popup-menu")
            .find_by_label("Share")
            .bounds()
            .center();
        w.dispatch_event(touch(TouchPhase::Started, share).to_platform_input(), cx);
        w.dispatch_event(touch(TouchPhase::Ended, share).to_platform_input(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.has_active_dialog(cx));
        assert!(w.find("copy-link").visible());
        assert!(w.find("copy-current-view").visible());
        assert_eq!(w.find("board-share-url").focused(), Some(false));
        let workspace = visit.read(cx).workspace.clone();
        assert!(workspace.update(cx, |s, cx| s.back(w, cx)));
        w.render_frame(cx);
        assert!(!w.has_active_dialog(cx));
        assert_eq!(workspace.read(cx).destination, Some(destination));
        assert!(w.find("mobile-board-more").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_share_serializes_copy_and_moves_feedback_between_links(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (finish, pending) = futures::channel::oneshot::channel::<bool>();
    let pending = std::cell::RefCell::new(Some(pending));
    let session =
        Session::with_snapshot_and_views_for_tests(read_open(), saved_view_deletion_views())
            .with_async_text_clipboard_writer(move |_| {
                let result = pending.borrow_mut().take();
                Box::pin(async move {
                    match result {
                        Some(result) => result.await.unwrap(),
                        None => true,
                    }
                })
            });
    let (window, _) = visit_with(
        cx,
        session,
        Some(BoardDestination::view(
            Uuid::from_u128(201),
            Some(Uuid::from_u128(701)),
        )),
    );
    cx.simulate_window_resize(window, size(px(1280.), px(900.)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("share", cx);
        w.render_frame(cx);
        w.click("copy-current-view", cx);
        w.render_frame(cx);
        assert_eq!(w.find("copy-link").disabled(), Some(true));
        assert_eq!(w.find("copy-current-view").disabled(), Some(true));
    })
    .unwrap();
    finish.send(false).unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("copy-current-view-error").visible());
        assert_eq!(w.find("current-view-url").focused(), Some(true));
        w.click("copy-link", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("copy-current-view-error").is_none());
        assert!(w.find("copy-link-status").visible());
        w.click("copy-current-view", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("copy-link-status").is_none());
        assert!(w.find("copy-current-view-status").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_tools_activity_log_opens_the_shared_board_history(cx: &mut TestAppContext) {
    let (window, visit) = visit_with(
        cx,
        Session::with_snapshot_for_tests(read()),
        Some(BoardDestination::board(Uuid::from_u128(201))),
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.simulate_window_resize(window, size(px(1920.), px(1032.)));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("board-tools-menu", cx);
        let activity = w
            .within("popup-menu")
            .find_by_label("Activity log")
            .bounds()
            .center();
        w.pointer_down(activity, MouseButton::Left, cx);
        w.pointer_up(activity, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let view = workspace.read(cx);
        assert!(matches!(view.page, Page::Activity));
        assert_eq!(view.activity.page.entries.len(), 1);
        assert_eq!(
            view.activity_target.as_ref().map(|(_, item, _)| *item),
            Some(None)
        );
        let painted = gpui_kit::base::test_support::texts(w);
        for (slot, value) in [("previous-value", "Working on it"), ("new-value", "Done")] {
            assert!(
                painted.iter().any(|text| {
                    text.visible()
                        && text.text() == value
                        && text
                            .path()
                            .contains(&gpui_kit::ElementId::from("activity-950"))
                        && text.path().contains(&gpui_kit::ElementId::from(slot))
                }),
                "Missing {slot} text {value}"
            );
        }
        w.click("activity-viewers", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(workspace.read(cx).activity.query.tab, "viewers");
        assert!(w.try_find("activity-export").is_none());
        w.click("activity-updates", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(workspace.read(cx).activity.query.tab, "updates");
        w.click("activity-tab", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("activity-ai", cx);
        w.render_frame(cx);
        assert!(workspace.read(cx).activity.query.ai_only);
        w.click("activity-filter", cx);
        w.render_frame(cx);
        w.click("activity-clear", cx);
        w.render_frame(cx);
        assert_eq!(workspace.read(cx).activity.query, BoardLogQuery::default());
        w.click("board-log-automation", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("automation-history").is_some());
        w.click("close-automation-panel", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("automation-history").is_none());
        assert!(matches!(workspace.read(cx).page, Page::Activity));
        assert!(workspace.update(cx, |workspace, cx| workspace.back(w, cx)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert!(w.try_find("activity-log").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn mobile_board_actions_open_the_existing_archived_items_inventory(cx: &mut TestAppContext) {
    use boardcraft_client::{ArchiveRead, ColumnTable, UserPresentation};

    let item = Uuid::from_u128(77);
    let inventory = serde_json::from_value::<ArchiveRead>(serde_json::json!({
        "board_revision":1,"can_manage":true,"total":1,"has_more":false,
        "items":[{"id":item,"title":"Archived sketch","group_name":"Work","revision":2,
            "state":1,"effective_state":1,"restorable":true,"group_active":true}],
        "groups":[],"next_group_offset":null
    }))
    .unwrap()
    .checked(false, None)
    .unwrap();
    let (window, visit) = visit_with_presentation(
        cx,
        Session::with_root_audit_for_tests(
            read(),
            ColumnTable {
                actor_id: Uuid::from_u128(601),
                user_presentation: UserPresentation::default(),
                board_revision: 1,
                can_manage: true,
                columns: Vec::new(),
                hidden_columns: Vec::new(),
                cells: Vec::new(),
            },
            item,
            true,
            inventory,
        ),
        None,
        Rc::new(Services),
        UiPresentation::Mobile,
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.simulate_window_resize(window, size(px(390.), px(844.)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        tap_home_control(w, "mobile-board-more", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let actions = w.find_by_label("Board actions").bounds().center();
        w.dispatch_event(touch(TouchPhase::Started, actions).to_platform_input(), cx);
        w.dispatch_event(touch(TouchPhase::Ended, actions).to_platform_input(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("mobile-board-actions-archived").label(),
            Some("Archived & deleted content")
        );
        tap_home_control(w, "mobile-board-actions-archived", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find(format!("restore-{item}")).label(),
            Some("Restore item")
        );
        assert_eq!(
            w.find("recovery-search").label(),
            Some("Search archived or deleted items")
        );
        assert!(w.try_find("mobile-board-actions-archived").is_none());
        let top = w.find("recovery-search").bounds().top();
        workspace.update(cx, |workspace, cx| {
            workspace.set_keyboard_occlusion(300., cx)
        });
        w.render_frame(cx);
        assert_eq!(w.find("recovery-search").bounds().top(), top);
        assert!(
            w.find(format!("restore-{item}")).bounds().bottom()
                <= w.viewport_size().height - px(300.)
        );
        workspace.update(cx, |workspace, cx| workspace.set_keyboard_occlusion(0., cx));
        workspace.update(cx, |workspace, cx| assert!(workspace.back(w, cx)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert!(w.try_find("recovery-search").is_none());
        assert!(w.try_find("mobile-board-more").is_some());
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |table, cx| table.open_archived_content(w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("recovery-search").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn time_tracking_history_takes_focus_and_dismisses_before_board_search(cx: &mut TestAppContext) {
    use boardcraft_client::ColumnTable;

    let item = Uuid::from_u128(59);
    let column = Uuid::from_u128(501);
    let trigger = format!("time-tracking-history-{column}-{item}");
    let destination = BoardDestination::board(Uuid::from_u128(201));
    let columns = ColumnTable {
        actor_id: Uuid::from_u128(601),
        user_presentation: Default::default(),
        board_revision: 1,
        can_manage: true,
        columns: vec![
            serde_json::from_value(serde_json::json!({
                "id": column, "title": "Time tracking", "kind": "time_tracking",
                "position": 1, "width": 160, "revision": 1
            }))
            .unwrap(),
        ],
        hidden_columns: Vec::new(),
        cells: Vec::new(),
    };
    let (window, visit) = visit_with(
        cx,
        Session::with_column_snapshot_for_tests(read_open(), columns),
        Some(destination),
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let destination = cx.read(|cx| workspace.read(cx).destination().unwrap());
    assert!(destination.view_id.is_some());
    let search_focus = cx
        .update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("board-search-input", cx);
            w.input("Review", cx);
            w.render_frame(cx);
            assert_eq!(w.find("board-search-input").focused(), Some(true));
            let search_focus = w.focused(cx).unwrap();
            w.click(trigger.clone(), cx);
            search_focus
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("time-session-add").focused(), Some(true));
        assert_eq!(w.find("board-search-input").focused(), Some(false));
        w.click("time-session-add", cx);
        w.click("time-session-cancel", cx);
        w.render_frame(cx);
        assert_eq!(w.find("time-session-add").focused(), Some(true));
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("time-session-add").is_none());
        assert_eq!(w.find("board-search-input").focused(), Some(true));
        w.click(trigger, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("time-session-add").focused(), Some(true));
        // Native accessibility may return focus behind the open dialog.
        search_focus.focus(w, cx);
        w.render_frame(cx);
        assert_eq!(w.find("board-search-input").focused(), Some(true));
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("time-session-add").is_none());
        assert_eq!(workspace.read(cx).destination(), Some(destination));
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(w.find("board-search-input").value(), Some("Review"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn mobile_board_chrome_keeps_back_title_overflow_and_omits_desktop_tools(cx: &mut TestAppContext) {
    let (window, visit) = visit_with_presentation(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(Services),
        UiPresentation::Mobile,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let (page_is_board, is_touch) = cx.read(|cx| {
        let workspace = workspace.read(cx);
        (
            matches!(workspace.page, Page::Board),
            workspace.presentation.is_touch(),
        )
    });
    assert!(page_is_board);
    assert!(is_touch);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("mobile-board-back").is_some());
        assert!(window.try_find("mobile-board-more").is_some());
        assert!(window.try_find("notifications").is_none());
        assert!(window.try_find("desktop-frame-rate").is_none());
        assert!(window.try_find("people").is_none());
        assert!(window.try_find("logout").is_none());
        assert!(window.try_find("board-link-input").is_none());
        // The phone shows the view picker and add-view button instead of the
        // desktop tab strip and item/filter/views/automate toolbar.
        assert!(window.try_find("mobile-view-row").is_some());
        assert_eq!(window.find("mobile-view-name").label(), Some("Main table"));
        assert!(window.try_find("mobile-add-view").is_some());
        assert!(window.try_find("board-views").is_none());
        assert!(window.try_find("new-item").is_none());
        assert!(window.try_find("board-filter").is_none());
        assert!(window.try_find("board-automate").is_none());
        assert!(window.try_find("board-header-actions").is_none());
        assert_eq!(
            window.find("mobile-quick-find").placeholder(),
            Some("Quick find")
        );
        window.click("mobile-quick-find", cx);
        window.input("tues", cx);
        let original = window.find("mobile-quick-find").bounds().bottom();
        workspace.update(cx, |s, cx| {
            s.set_keyboard_occlusion(245., cx);
            s.set_safe_area(0., 24., cx);
        });
        window.render_frame(cx);
        let raised = window.find("mobile-quick-find").bounds().bottom();
        assert_eq!(raised, original - px(245.));
        assert_eq!(window.find("mobile-quick-find").focused(), Some(true));
        assert!(
            window.find("mobile-find-cancel").bounds().bottom()
                <= window.viewport_size().height - px(245.)
        );
        workspace.update(cx, |s, cx| s.set_keyboard_occlusion(0., cx));
        window.render_frame(cx);
        assert_eq!(
            window.find("mobile-quick-find").bounds().bottom(),
            original - px(24.)
        );
        assert_eq!(window.find("mobile-quick-find").value(), Some("tues"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn mobile_notifications_filters_searches_and_keeps_the_desktop_inbox(cx: &mut TestAppContext) {
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState {
        include_unseen_notifications: Cell::new(true),
        ..Default::default()
    })));
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Mobile,
        None,
        services,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("mobile-tab-notifications", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
        assert!(workspace.read(cx).inbox.is_some());
        assert_eq!(
            workspace
                .read(cx)
                .inbox
                .as_ref()
                .unwrap()
                .notifications
                .len(),
            1
        );
        assert_eq!(workspace.read(cx).inbox_filter, NotificationFilter::All);
        assert!(window.try_find("mobile-notifications-header").is_some());
        assert!(window.try_find("mobile-notifications-chip-all").is_some());
        assert!(
            window
                .try_find("mobile-notifications-chip-unread")
                .is_some()
        );
        assert!(
            window
                .try_find("mobile-notifications-chip-mentions")
                .is_some()
        );
        assert!(
            window
                .try_find("mobile-notifications-chip-assignments")
                .is_some()
        );
        assert!(
            window
                .try_find("mobile-notification-open-00000000-0000-0000-0000-000000000385")
                .is_some()
        );
        // The desktop inbox keeps its own controls off the phone page.
        assert!(window.try_find("notification-read-all").is_none());
        assert!(window.try_find("notification-read-900").is_none());

        window.click("mobile-notifications-chip-mentions", cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("mobile-notification-open-00000000-0000-0000-0000-000000000385")
                .is_none()
        );
        assert!(window.try_find("mobile-notifications-empty").is_some());
        window.click("mobile-notifications-chip-all", cx);
        window.click("mobile-notifications-start-search", cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("mobile-notifications-search").is_some());
        window.input("Sketch", cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("mobile-notification-open-00000000-0000-0000-0000-000000000385")
                .is_none()
        );
        assert!(window.try_find("mobile-notifications-empty").is_some());
        window.click("mobile-notifications-clear-search", cx);
        window.input("Review", cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("mobile-notification-open-00000000-0000-0000-0000-000000000385")
                .is_some()
        );
        window.click("mobile-notifications-cancel-search", cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("mobile-notifications-search").is_none());
        assert!(window.try_find("mobile-notifications-header").is_some());
        assert!(
            window
                .try_find("mobile-notification-open-00000000-0000-0000-0000-000000000385")
                .is_some()
        );
        window.click(
            "mobile-notification-open-00000000-0000-0000-0000-000000000385",
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Item));
        assert!(workspace.read(cx).item_screen.is_some());
        window.click("mobile-item-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
        assert!(
            window
                .try_find("mobile-notification-open-00000000-0000-0000-0000-000000000385")
                .is_some()
        );
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Home));
        assert!(window.try_find("mobile-tab-notifications").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn linked_preview_board_destination_uses_shared_workspace_navigation(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let target = Uuid::from_u128(202);
    cx.update_window(window, |_, _, cx| {
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |_, cx| cx.emit(OpenBoard(target)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            workspace.read(cx).destination,
            Some(BoardDestination::view(
                target,
                workspace
                    .read(cx)
                    .table
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .canonical_main_view_id(cx)
            ))
        );
        assert!(workspace.read(cx).pending_item.is_none());
    })
    .unwrap();
}

#[test]
fn browser_route_matches_board_paths() {
    let board = Uuid::from_u128(201);
    let view = Uuid::from_u128(301);
    let board_only = BoardDestination::board(board);
    let with_view = BoardDestination::view(board, Some(view));
    assert_eq!(board_only.web_path(), format!("/web/boards/{board}"));
    assert_eq!(
        with_view.web_path(),
        format!("/web/boards/{board}/views/{view}")
    );
    assert_eq!(
        BoardDestination::parse_web_path(&board_only.web_path()),
        Some(board_only)
    );
    assert_eq!(
        BoardDestination::parse_web_path(&with_view.web_path()),
        Some(with_view)
    );
    assert_eq!(BoardDestination::parse_web_path("/web/"), None);
    assert_eq!(
        BoardDestination::parse_web_path(&format!("/boards/{board}")),
        None
    );
    assert_eq!(
        BoardDestination::parse_web_path(&format!("/web/boards/{board}/views/not-a-uuid")),
        None
    );
    assert_eq!(
        BoardDestination::parse_web_path(&format!("/web/boards/{board}/views/{view}/extra")),
        None
    );
}

#[gpui_kit::test]
fn mirror_link_opens_and_closes_the_same_board_item_panel_on_desktop_and_mobile(
    cx: &mut TestAppContext,
) {
    let board = Uuid::from_u128(201);
    let item = Uuid::from_u128(61);
    for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
        let (window, visit) = visit_with_presentation(
            cx,
            Session::with_snapshot_for_tests(read()),
            None,
            Rc::new(Services),
            presentation,
        );
        let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
        let original_table = cx.read(|cx| workspace.read(cx).table.clone().unwrap());
        let touch = presentation.is_touch();
        cx.update_window(window, |_, w, cx| {
            if !touch {
                w.resize(gpui_kit::size(px(1600.), px(1000.)));
                w.bounds_changed(cx);
            }
            original_table.update(cx, |_, cx| {
                cx.emit(OpenLinkedItem {
                    board,
                    item,
                    title: "Linked review".into(),
                })
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let view = workspace.read(cx);
            assert_eq!(view.table.as_ref(), Some(&original_table));
            let screen = view.item_screen.as_ref().unwrap().read(cx);
            assert_eq!((screen.board(), screen.item()), (board, item));
            assert!(w.try_find("board-selection-bar").is_none());
            if touch {
                assert!(matches!(view.page, Page::Item));
                assert_eq!(w.find("mobile-item-name").label(), Some("Linked review"));
                w.click("mobile-item-back", cx);
            } else {
                assert!(matches!(view.page, Page::Board));
                assert_eq!(w.find("desktop-item-title").label(), Some("Linked review"));
                assert_eq!(
                    w.find("desktop-my-work-item-close").label(),
                    Some("Close item")
                );
                assert_eq!(w.find("desktop-my-work-item").bounds().size.width, px(700.));
                w.click("item-pane-resize", cx);
                w.press("home", cx);
                w.render_frame(cx);
                assert_eq!(w.find("desktop-my-work-item").bounds().size.width, px(570.));
                w.press("left", cx);
                w.render_frame(cx);
                assert_eq!(w.find("desktop-my-work-item").bounds().size.width, px(590.));
                w.click("desktop-my-work-item-close", cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let view = workspace.read(cx);
            assert!(matches!(view.page, Page::Board));
            assert!(view.item_screen.is_none());
            assert_eq!(view.table.as_ref(), Some(&original_table));
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn map_item_details_return_to_the_retained_saved_view_on_desktop_and_mobile(
    cx: &mut TestAppContext,
) {
    let board = Uuid::from_u128(201);
    let view = Uuid::from_u128(305);
    let item = Uuid::from_u128(61);
    let destination = BoardDestination::view(board, Some(view));
    for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
        let mut settings = boardcraft_client::ViewSettings::default();
        settings.location_column_id = Some(Uuid::from_u128(306));
        let saved = SavedView {
            board_id: Uuid::from_u128(201),
            position: 1,
            is_main: false,
            issues: Vec::new(),
            id: view,
            name: "CRM Map".into(),
            filter: String::new(),
            shared: true,
            owner: Uuid::from_u128(1),
            filters: ViewFilters::default(),
            kind: boardcraft_client::ViewKind::Map,
            settings: Some(settings),
            revision: 1,
        };
        let report = serde_json::from_value(serde_json::json!({
            "board_id": board,
            "view_id": view,
            "view_revision": 1,
            "matched_items": 1,
            "points": [{
                "id": item,
                "name": "Mapped review",
                "address": "Demo Brisbane, Queensland",
                "latitude": "-27.470500",
                "longitude": "153.026000"
            }],
            "issues": []
        }))
        .unwrap();
        let opened = Rc::new(RefCell::new(Vec::new()));
        let captured = opened.clone();
        let (window, visit) = visit_with_presentation(
            cx,
            Session::with_map_snapshot_for_tests(read(), saved, report).with_external_url_opener(
                move |url, target| {
                    captured.borrow_mut().push((url.to_owned(), target));
                },
            ),
            Some(destination),
            Rc::new(Services),
            presentation,
        );
        let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
        if presentation.is_touch() {
            cx.update(|cx| cx.set_reduce_motion(true));
            cx.simulate_window_resize(window, size(px(390.), px(844.)));
            cx.update_window(window, |_, _, cx| {
                workspace.update(cx, |view, cx| view.set_safe_area(24., 24., cx));
            })
            .unwrap();
            cx.run_until_parked();
        }
        let original_table = cx.read(|cx| workspace.read(cx).table.clone().unwrap());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("board-map-view").is_some());
            if presentation.is_touch() {
                let header = w.find("mobile-board-top-bar").bounds();
                let back = w.find("mobile-board-back").bounds();
                let more = w.find("mobile-board-more").bounds();
                let row = w.find("mobile-view-row").bounds();
                assert_eq!(header.size.height, px(24. + 64.));
                assert_eq!(back.size, size(px(44.), px(44.)));
                assert_eq!(more.size, back.size);
                assert_eq!(back.center().y, header.top() + px(24. + 32.));
                assert_eq!(more.center().y, back.center().y);
                assert_eq!(row.top(), header.bottom());
            }
            w.scroll(
                "content-scroll",
                ScrollDelta::Pixels(point(px(0.), px(-1_000_000.))),
                cx,
            );
            w.render_frame(cx);
            w.click("map-location-details", cx);
            w.render_frame(cx);
            assert_eq!(w.find("map-location-details").expanded(), Some(true));
            if !presentation.is_touch() {
                for modifiers in [
                    gpui_kit::Modifiers {
                        control: true,
                        ..Default::default()
                    },
                    gpui_kit::Modifiers {
                        platform: true,
                        ..Default::default()
                    },
                    gpui_kit::Modifiers {
                        shift: true,
                        ..Default::default()
                    },
                ] {
                    w.click_with_modifiers(format!("map-item-{item}"), modifiers, cx);
                }
                w.click_with_options(
                    format!("map-item-{item}"),
                    gpui_kit::test::ClickOptions::new().with_button(MouseButton::Middle),
                    cx,
                );
                assert_eq!(workspace.read(cx).destination, Some(destination));
                assert_eq!(workspace.read(cx).table.as_ref(), Some(&original_table));
            }
            w.click(format!("map-item-{item}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(workspace.read(cx).destination, Some(destination));
            assert_eq!(workspace.read(cx).table.as_ref(), Some(&original_table));
            assert_eq!(
                opened.borrow().as_slice(),
                if presentation.is_touch() {
                    vec![]
                } else {
                    vec![
                        (
                            format!("http://127.0.0.1:4321/web/boards/{board}/pulses/{item}"),
                            session::ExternalUrlTarget::NewWindow
                        );
                        4
                    ]
                }
                .as_slice(),
                "modified links open the board item route without a saved-view segment"
            );
            if presentation.is_touch() {
                w.click("mobile-item-back", cx);
            } else {
                w.click("desktop-my-work-item-close", cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let workspace = workspace.read(cx);
            assert_eq!(workspace.destination, Some(destination));
            assert_eq!(workspace.table.as_ref(), Some(&original_table));
            assert!(presentation.is_touch() || workspace.item_screen.is_none());
            assert!(w.try_find("mobile-item-back").is_none());
            assert!(matches!(workspace.page, Page::Board));
            assert!(w.try_find("board-map-view").is_some());
            assert_eq!(w.find("map-location-details").expanded(), Some(true));
        })
        .unwrap();
        if presentation.is_touch() {
            cx.update_window(window, |_, w, cx| {
                w.scroll(
                    "content-scroll",
                    ScrollDelta::Pixels(point(px(0.), px(1_000_000.))),
                    cx,
                );
                w.render_frame(cx);
                w.click("map-settings", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert!(w.try_find("map-native-settings-sheet").is_some());
                w.click("mobile-views-open", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert!(w.try_find("native-view-catalogue").is_some());
                let main = workspace
                    .read(cx)
                    .table
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .canonical_main_view_id(cx)
                    .unwrap();
                assert!(w.try_find(format!("open-view-{main}")).is_some());
                // The retained native Filters remain mounted below the picker.
                assert!(w.try_find("map-native-settings-sheet").is_some());
                w.click("close-views", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert!(w.try_find("native-view-catalogue").is_none());
                assert!(w.try_find("map-native-settings-sheet").is_some());
                workspace.update(cx, |view, cx| {
                    // A board opened from Everything still owns its return route.
                    // Outside modal focus must dismiss this overlay before that route.
                    view.global_search_return = true;
                    view.focus.focus(w, cx);
                });
                w.press("escape", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                let view = workspace.read(cx);
                assert!(matches!(view.page, Page::Board));
                assert!(view.global_search_return);
                assert_eq!(view.destination, Some(destination));
                assert_eq!(view.table.as_ref(), Some(&original_table));
                assert!(w.try_find("map-native-settings-sheet").is_none());
            })
            .unwrap();
            cx.update_window(window, |_, w, cx| {
                w.click("map-settings", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert!(w.try_find("map-native-settings-sheet").is_some());
                w.click("mobile-board-back", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                let view = workspace.read(cx);
                assert!(matches!(view.page, Page::Board));
                assert!(view.global_search_return);
                assert_eq!(view.destination, Some(destination));
                assert_eq!(view.table.as_ref(), Some(&original_table));
                assert!(w.try_find("map-native-settings-sheet").is_none());
            })
            .unwrap();

            // Physical Escape is local to the fullscreen dialog, even when
            // this board still has a search return route.
            cx.update_window(window, |_, w, cx| {
                w.click("map-widget-menu", cx);
                w.press("down", cx);
                w.press("enter", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert!(w.try_find("map-native-fullscreen-sheet").is_some());
                w.press("escape", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert!(w.try_find("map-native-fullscreen-sheet").is_none());
                assert!(matches!(workspace.read(cx).page, Page::Board));
                assert!(workspace.read(cx).global_search_return);
                assert!(!workspace.read(cx).global_search_open);
            })
            .unwrap();

            for header_back in [false, true] {
                cx.update_window(window, |_, w, cx| {
                    workspace.update(cx, |view, _| view.global_search_return = true);
                    w.click("map-widget-menu", cx);
                    w.press("down", cx);
                    w.press("enter", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    assert!(w.try_find("map-native-fullscreen-sheet").is_some());
                    if header_back {
                        w.click("mobile-board-back", cx);
                    } else {
                        // The dock is outside modal focus; system Back must
                        // still take the board's existing return route.
                        w.click("mobile-quick-find", cx);
                        w.press("browserback", cx);
                    }
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    let view = workspace.read(cx);
                    assert!(view.global_search_open);
                    assert!(!view.global_search_return);
                    assert!(matches!(view.page, Page::QuickSearch));
                    assert_eq!(view.destination, None);
                    assert!(w.try_find("map-native-fullscreen-sheet").is_none());
                    workspace.update(cx, |view, cx| {
                        view.close_global_search(w, cx);
                        view.navigate(Some(destination), w, cx);
                    });
                })
                .unwrap();
                cx.run_until_parked();
            }
        }
    }
}

#[gpui_kit::test]
fn item_target_keeps_latest_focus_while_board_loads_and_reuses_the_item(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let destination = BoardDestination::board(Uuid::from_u128(202));
    let item = Uuid::from_u128(61);
    let files = ItemPanelFocus {
        post_id: None,
        tab: Some(ItemPanelTab::Files),
    };
    let events = Rc::new(RefCell::new(Vec::new()));
    let _subscription = cx.update(|cx| {
        let events = events.clone();
        cx.subscribe(&workspace, move |_, event: &WorkspaceEvent, _| {
            if let WorkspaceEvent::LinkedItemChanged { focus, .. } = event {
                events.borrow_mut().push(*focus);
            }
        })
    });
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |view, cx| {
            view.open_board_item_target(destination, item, ItemPanelFocus::default(), window, cx);
            view.open_board_item_target(destination, item, files, window, cx);
            assert!(matches!(view.pending_item, Some(PendingItem::Linked { focus, .. }) if focus == files));
        });
    }).unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(events.borrow().as_slice(), &[files]);
        let retained = workspace.read(cx).item_screen.clone().unwrap();
        let actual_destination = workspace.read(cx).destination.unwrap();
        workspace.update(cx, |view, cx| {
            view.open_board_item_target(
                actual_destination,
                item,
                ItemPanelFocus::default(),
                window,
                cx,
            )
        });
        assert_eq!(workspace.read(cx).item_screen.as_ref().unwrap(), &retained);
        assert_eq!(
            events.borrow().as_slice(),
            &[files],
            "history restoration does not emit a second route mutation"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn mirror_cross_board_link_emits_one_item_destination_and_back_returns_to_the_source(
    cx: &mut TestAppContext,
) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let source = cx.read(|cx| workspace.read(cx).destination().unwrap());
    assert!(source.view_id.is_some());
    let target = BoardDestination::board(Uuid::from_u128(202));
    let item = Uuid::from_u128(61);
    let events = Rc::new(RefCell::new(Vec::new()));
    let _subscription = cx.update(|cx| {
        let events = events.clone();
        cx.subscribe(&workspace, move |_, event: &WorkspaceEvent, _| {
            events.borrow_mut().push(event.clone())
        })
    });
    cx.update_window(window, |_, _, cx| {
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |_, cx| {
            cx.emit(OpenLinkedItem {
                board: target.board_id,
                item,
                title: "Cross-board review".into(),
            })
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let resolved_target = BoardDestination::view(target.board_id,
            workspace.read(cx).table.as_ref().unwrap().read(cx).canonical_main_view_id(cx));
        assert_eq!(workspace.read(cx).destination, Some(resolved_target));
        assert_eq!(w.find("desktop-item-title").label(), Some("Cross-board review"));
        assert!(matches!(events.borrow().as_slice(), [WorkspaceEvent::LinkedItemChanged { destination, item: Some(opened), focus }] if *destination == resolved_target && *opened == item && *focus == ItemPanelFocus::default()));
        workspace.update(cx, |view, cx| view.navigate_history(Some(source), w, cx));
    }).unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(workspace.read(cx).destination, Some(source));
        assert!(w.try_find("desktop-item-title").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn picking_a_saved_view_raises_it_through_the_shared_destination(cx: &mut TestAppContext) {
    let view = Uuid::from_u128(301);
    let (window, visit) = visit_with(
        cx,
        Session::with_snapshot_and_views_for_tests(
            read(),
            vec![SavedView {
                board_id: Uuid::from_u128(201),
                position: 1,
                is_main: false,
                issues: Vec::new(),
                id: view,
                name: "Reviews".into(),
                filter: "Review".into(),
                shared: false,
                owner: Uuid::from_u128(1),
                filters: ViewFilters::default(),
                kind: boardcraft_client::ViewKind::Table,
                settings: None,
                revision: 1,
            }],
        ),
        None,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, _, cx| {
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |_, cx| cx.emit(OpenView(view)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).destination,
            Some(BoardDestination::view(Uuid::from_u128(201), Some(view)))
        );
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            workspace
                .read(cx)
                .table
                .as_ref()
                .unwrap()
                .read(cx)
                .view_label(),
            "Reviews"
        );
    });
}

#[gpui_kit::test]
fn form_results_navigates_to_main_table_and_loads_current_rows(cx: &mut TestAppContext) {
    let board = Uuid::from_u128(201);
    let form_id = Uuid::from_u128(308);
    let form: SavedView = serde_json::from_value(serde_json::json!({
        "id": form_id, "name": "Venue intake", "filter": "", "shared": false,
        "owner": Uuid::from_u128(1), "filters": {}, "kind": "form", "revision": 1,
        "settings": { "form": boardcraft_client::BoardFormDefinition::default() },
        "issues": []
    }))
    .unwrap();
    let form_destination = BoardDestination::view(board, Some(form_id));
    let (window, visit) = visit_with(
        cx,
        Session::with_snapshot_and_views_for_tests(read_open(), vec![form]),
        Some(form_destination),
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let main = cx.read(|cx| {
        workspace
            .read(cx)
            .table
            .as_ref()
            .unwrap()
            .read(cx)
            .canonical_main_view_id(cx)
            .unwrap()
    });
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(workspace.read(cx).destination, Some(form_destination));
        assert_eq!(
            workspace
                .read(cx)
                .table
                .as_ref()
                .unwrap()
                .read(cx)
                .view_label(),
            "Venue intake"
        );
        assert!(w.find("form-results").visible());
        w.click("form-results", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let state = workspace.read(cx);
        assert_eq!(
            state.destination,
            Some(BoardDestination::view(board, Some(main)))
        );
        assert!(matches!(state.page, Page::Board));
        assert_eq!(
            state.table.as_ref().unwrap().read(cx).view_label(),
            "Main table"
        );
        assert!(w.try_find("form-results").is_none());
        for item in [Uuid::from_u128(59), Uuid::from_u128(61)] {
            assert!(w.find(format!("row-{item}")).visible());
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn catalogue_mobile_selection_keeps_identity_search_and_native_close(cx: &mut TestAppContext) {
    let board = Uuid::from_u128(201);
    let active = Uuid::from_u128(708);
    let main = Uuid::from_u128(700);
    let views: Vec<SavedView> = (0..9)
        .map(|n| {
            serde_json::from_value(serde_json::json!({
        "id":Uuid::from_u128(700+n),"board_id":board,"name":if n==0 {"Main table"} else {"Map"},
        "filter":"","shared":true,"owner":Uuid::from_u128(1),"filters":{},
        "kind":if n==0 {"table"} else {"map"},"settings":{},"revision":1,"issues":[],
        "position":n,"is_main":n==0
    })).unwrap()
        })
        .collect();
    let (window, visit) = visit_with_presentation(
        cx,
        Session::with_snapshot_and_views_for_tests(read_open(), views),
        Some(BoardDestination::view(board, Some(active))),
        Rc::new(Services),
        UiPresentation::Mobile,
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.simulate_window_resize(window, size(px(390.), px(860.)));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |workspace, cx| workspace.set_safe_area(24., 24., cx));
        w.render_frame(cx);
        w.click("mobile-views-open", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let panel = w.find("native-view-catalogue").bounds();
        assert_eq!(panel.top(), px(116.));
        assert_eq!(panel.bottom(), px(836.));
        assert_eq!(panel.size.width, px(390.));
        assert_eq!(w.find("view-picker-header").bounds().size.height, px(68.));
        assert!((w.find("view-picker-title").bounds().center().x - px(195.)).abs() < px(1.));
        assert_eq!(w.find("close-views").bounds().size, size(px(48.), px(48.)));
        let search = w.find("view-search").bounds();
        assert_eq!(
            search.top(),
            w.find("view-picker-header").bounds().bottom() + px(12.)
        );
        assert_eq!(search.size.height, px(48.));
        assert!(w.try_find("add-view-Map").is_none());
        w.click("view-search", cx);
        w.input("MAP", cx);
        w.render_frame(cx);
        assert!(w.try_find(format!("open-view-{main}")).is_none());
        for n in 701..=708 {
            assert_eq!(
                w.find(format!("open-view-{}", Uuid::from_u128(n))).label(),
                Some(if n == 708 { "Map, selected" } else { "Map" })
            );
        }
        w.click(format!("open-view-{}", Uuid::from_u128(701)), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            workspace.read(cx).destination(),
            Some(BoardDestination::view(board, Some(Uuid::from_u128(701))))
        );
        assert!(w.try_find("native-view-catalogue").is_none());
        w.click("mobile-views-open", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("view-search").value(), Some(""));
        assert!(w.find(format!("open-view-{main}")).visible());
        w.click("close-views", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("native-view-catalogue").is_none());
        w.click("mobile-views-open", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("native-view-catalogue").is_none());
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            workspace.read(cx).destination(),
            Some(BoardDestination::view(board, Some(Uuid::from_u128(701))))
        );
    })
    .unwrap();
}

#[gpui_kit::test]
async fn catalogue_tab_drag_keeps_the_source_and_tracks_only_the_hovered_insertion_edge(
    cx: &mut TestAppContext,
) {
    let board = Uuid::from_u128(201);
    let views = (0..3)
        .map(|index| {
            serde_json::from_value(serde_json::json!({
        "id":Uuid::from_u128(700+index),"board_id":board,"name":format!("Table {index}"),
        "filter":"","shared":true,"owner":Uuid::from_u128(1),"filters":{},
        "kind":"table","settings":{},"revision":1,"issues":[],"position":index,"is_main":index==0
    })).unwrap()
        })
        .collect();
    let binding = Session::with_snapshot_and_views_for_tests(read_open(), views);
    let executor = cx.background_executor.clone();
    let before = session::read_view_catalog(&binding, board, &executor)
        .await
        .unwrap();
    let (window, _) = visit_with(cx, binding.clone(), Some(BoardDestination::board(board)));
    cx.simulate_window_resize(window, size(px(1200.), px(860.)));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let source_id = Uuid::from_u128(700);
        let target_id = Uuid::from_u128(701);
        let source = w.find(format!("view-tab-{source_id}")).bounds();
        let target = w.find(format!("view-tab-{target_id}")).bounds();
        let start = source.center();
        w.pointer_move(start, None, cx);
        w.pointer_down(start, MouseButton::Left, cx);
        w.pointer_move(start + point(px(3.), px(4.)), Some(MouseButton::Left), cx);
        w.render_frame(cx);
        assert!(
            w.try_find(format!("view-tab-insertion-{source_id}"))
                .is_none(),
            "five pixels does not activate tab dragging"
        );
        w.press("escape", cx);
        w.pointer_move(target.center(), Some(MouseButton::Left), cx);
        w.render_frame(cx);
        assert!(
            w.try_find(format!("view-tab-insertion-{target_id}"))
                .is_none(),
            "Escape cancels the candidate before activation too"
        );
        w.pointer_up(target.center(), MouseButton::Left, cx);
        w.pointer_move(start, None, cx);
        w.pointer_down(start, MouseButton::Left, cx);
        w.pointer_move(start + point(px(6.), px(0.)), Some(MouseButton::Left), cx);
        w.render_frame(cx);
        assert!(
            w.find(format!("view-tab-insertion-{source_id}")).visible(),
            "six pixels activates tab dragging"
        );
        assert!(
            !cx.has_active_drag(),
            "saved tabs never install an SDK drag image"
        );
        assert!(w.try_find("view-tab-drag").is_none());
        assert_eq!(w.find(format!("view-tab-{source_id}")).bounds(), source);
        for after in [false, true] {
            let position = point(
                if after {
                    target.right() - px(4.)
                } else {
                    target.left() + px(4.)
                },
                target.center().y,
            );
            w.pointer_move(position, Some(MouseButton::Left), cx);
            w.render_frame(cx);
            let marker = w.find(format!("view-tab-insertion-{target_id}")).bounds();
            assert_eq!(marker.size.width, px(3.));
            assert!(if after {
                (marker.right() - target.right()).abs() < px(1.)
            } else {
                (marker.left() - target.left()).abs() < px(1.)
            });
            assert!(
                w.try_find(format!("view-tab-insertion-{source_id}"))
                    .is_none()
            );
        }
        w.pointer_move(
            point(target.center().x, target.bottom() + px(50.)),
            Some(MouseButton::Left),
            cx,
        );
        w.render_frame(cx);
        assert!(
            w.try_find(format!("view-tab-insertion-{target_id}"))
                .is_none()
        );
        w.pointer_move(target.center(), Some(MouseButton::Left), cx);
        w.render_frame(cx);
        assert!(w.find(format!("view-tab-insertion-{target_id}")).visible());
        w.press("escape", cx);
        assert!(!cx.has_active_drag());
        w.pointer_up(target.center(), MouseButton::Left, cx);
        w.render_frame(cx);
        assert!(w.try_find("view-tab-drag").is_none());
        assert!(
            w.try_find(format!("view-tab-insertion-{target_id}"))
                .is_none()
        );
    })
    .unwrap();
    cx.run_until_parked();
    let after = session::read_view_catalog(&binding, board, &executor)
        .await
        .unwrap();
    assert_eq!(
        after.board_revision, before.board_revision,
        "Escape does not submit a reorder"
    );
    assert_eq!(
        after.views.iter().map(|view| view.id).collect::<Vec<_>>(),
        before.views.iter().map(|view| view.id).collect::<Vec<_>>()
    );
}

#[gpui_kit::test]
async fn catalogue_tab_pointer_drop_failure_and_outside_cancel_preserve_selection(
    cx: &mut TestAppContext,
) {
    let board = Uuid::from_u128(201);
    let views = (0..3)
        .map(|index| {
            serde_json::from_value(serde_json::json!({
        "id":Uuid::from_u128(700+index),"board_id":board,"name":format!("Table {index}"),
        "filter":"","shared":true,"owner":Uuid::from_u128(1),"filters":{},
        "kind":"table","settings":{},"revision":1,"issues":[],"position":index,"is_main":index==0
    })).unwrap()
        })
        .collect();
    let binding = Session::with_snapshot_and_views_for_tests(read_open(), views);
    let executor = cx.background_executor.clone();
    let before = session::read_view_catalog(&binding, board, &executor)
        .await
        .unwrap();
    let (window, _) = visit_with(cx, binding.clone(), Some(BoardDestination::board(board)));
    cx.simulate_window_resize(window, size(px(1200.), px(860.)));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let source = w
            .find(format!("view-tab-{}", Uuid::from_u128(701)))
            .bounds();
        let outside = source.center() + point(px(20.), px(80.));
        w.pointer_move(source.center(), None, cx);
        w.pointer_down(source.center(), MouseButton::Left, cx);
        w.pointer_move(outside, Some(MouseButton::Left), cx);
        w.pointer_up(outside, MouseButton::Left, cx);
        w.render_frame(cx);
        assert!(
            w.try_find(format!("view-tab-insertion-{}", Uuid::from_u128(701)))
                .is_none()
        );
    })
    .unwrap();
    cx.run_until_parked();
    let canceled = session::read_view_catalog(&binding, board, &executor)
        .await
        .unwrap();
    assert_eq!(canceled.board_revision, before.board_revision);
    assert_eq!(canceled.selection_revision, before.selection_revision);
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let source = w
            .find(format!("view-tab-{}", Uuid::from_u128(702)))
            .bounds();
        let target = w
            .find(format!("view-tab-{}", Uuid::from_u128(700)))
            .bounds();
        w.pointer_move(source.center(), None, cx);
        w.pointer_down(source.center(), MouseButton::Left, cx);
        // Release on the source after an actual drag: the generated click must not select it.
        let held = source.center() + point(px(8.), px(0.));
        w.pointer_move(held, Some(MouseButton::Left), cx);
        w.pointer_up(held, MouseButton::Left, cx);
        w.render_frame(cx);
        w.pointer_down(source.center(), MouseButton::Left, cx);
        let drop = point(target.left() + px(4.), target.center().y);
        w.pointer_move(drop, Some(MouseButton::Left), cx);
        w.pointer_up(drop, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let after = session::read_view_catalog(&binding, board, &executor)
        .await
        .unwrap();
    // This existing fixture rejects reorder writes. The real pointer drop must
    // reach that API error and retain its canonical catalogue and selection.
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("view-operation-error").visible());
        assert_eq!(
            w.find("view-operation-error").label(),
            Some("The request could not be confirmed. Retry uses the same view identity.")
        );
    })
    .unwrap();
    assert_eq!(
        after.views.iter().map(|view| view.id).collect::<Vec<_>>(),
        before.views.iter().map(|view| view.id).collect::<Vec<_>>()
    );
    assert_eq!(after.selected_view_id, before.selected_view_id);
    assert_eq!(
        after.selection_revision, before.selection_revision,
        "drag release does not navigate"
    );
}

#[gpui_kit::test]
async fn catalogue_tab_pointer_edge_scrolls_only_the_clipped_strip(cx: &mut TestAppContext) {
    let board = Uuid::from_u128(201);
    let views = (0..3).map(|index| serde_json::from_value(serde_json::json!({
        "id":Uuid::from_u128(700+index),"board_id":board,"name":if index == 0 {"W".repeat(90)} else {format!("Table {index}")},
        "filter":"","shared":true,"owner":Uuid::from_u128(1),"filters":{},
        "kind":"table","settings":{},"revision":1,"issues":[],"position":index,"is_main":index==0
    })).unwrap()).collect();
    let binding = Session::with_snapshot_and_views_for_tests(read_open(), views);
    let (window, _) = visit_with(cx, binding, Some(BoardDestination::board(board)));
    cx.simulate_window_resize(window, size(px(560.), px(860.)));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let id = Uuid::from_u128(700);
        let source = w.find(format!("view-tab-{id}")).bounds();
        let strip = w.find("board-view-catalogue").bounds();
        assert!(source.size.width > strip.size.width);
        let start = point(strip.left() + px(20.), source.center().y);
        w.pointer_move(start, None, cx);
        w.pointer_down(start, MouseButton::Left, cx);
        let edge = point(strip.right() - px(4.), source.center().y);
        w.pointer_move(edge, Some(MouseButton::Left), cx);
        w.render_frame(cx);
        let activated = w.find(format!("view-tab-{id}")).bounds();
        assert!(w.simulate_next_frame(cx) > 0);
        w.render_frame(cx);
        let moved = w.find(format!("view-tab-{id}")).bounds();
        assert_eq!(
            moved.left(),
            activated.left() - px(8.),
            "ceil((44-4)/5) pixels per frame"
        );
        assert_eq!(
            moved.top(),
            source.top(),
            "drag autoscroll is horizontal only"
        );
        assert!(w.simulate_next_frame(cx) > 0);
        w.render_frame(cx);
        assert_eq!(
            w.find(format!("view-tab-{id}")).bounds().left(),
            moved.left() - px(8.)
        );
        w.press("escape", cx);
        w.render_frame(cx);
        let stopped = w.find(format!("view-tab-{id}")).bounds();
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find(format!("view-tab-{id}")).bounds(), stopped);
        assert!(w.try_find(format!("view-tab-insertion-{id}")).is_none());
        w.pointer_up(edge, MouseButton::Left, cx);
        assert!(w.try_find("all-board-views").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
async fn canonical_catalogue_tabs_keep_overflow_active_and_keyboard_selection(
    cx: &mut TestAppContext,
) {
    let board = Uuid::from_u128(201);
    let views: Vec<SavedView> = (0..9).map(|n| serde_json::from_value(serde_json::json!({
        "id":Uuid::from_u128(700+n),"board_id":board,"name":if n==0 {"Main table".into()} else {format!("Map {n}")},
        "filter":"","shared":true,"owner":Uuid::from_u128(1),"filters":{},
        "kind":if n==0 {"table"} else {"map"},"settings":{},"revision":1,"issues":[],
        "position":n,"is_main":n==0
    })).unwrap()).collect();
    let active = Uuid::from_u128(708);
    let main = Uuid::from_u128(700);
    let binding = Session::with_snapshot_and_views_for_tests(read_open(), views);
    let executor = cx.background_executor.clone();
    let before_click = session::read_view_catalog(&binding, board, &executor)
        .await
        .unwrap();
    assert_eq!(before_click.selected_view_id, main);
    let (window, visit) = visit_with(
        cx,
        binding.clone(),
        Some(BoardDestination::view(board, Some(active))),
    );
    cx.simulate_window_resize(window, size(px(560.), px(860.)));
    cx.run_until_parked();
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let original_screen = cx
        .update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let path = w.find("board-map-view").path().to_vec();
            assert!(
                path.iter()
                    .any(|id| matches!(id, gpui_kit::ElementId::View(_)))
            );
            path
        })
        .unwrap();
    let linked_events = Rc::new(RefCell::new(Vec::new()));
    let _linked_subscription = cx.update(|cx| {
        let events = linked_events.clone();
        cx.subscribe(&workspace, move |_, event: &WorkspaceEvent, _| {
            if matches!(event, WorkspaceEvent::LinkedItemChanged { .. }) {
                events.borrow_mut().push(event.clone());
            }
        })
    });
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find(format!("view-tab-{active}")).visible());
        assert_eq!(w.find(format!("view-tab-{active}")).selected(), Some(true));
        assert!(w.find("all-board-views").visible());
        w.click(format!("view-tab-{active}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let first_click = session::read_view_catalog(&binding, board, &executor)
        .await
        .unwrap();
    assert_eq!(first_click.selected_view_id, active);
    assert!(first_click.selection_revision > before_click.selection_revision);
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            w.find("board-map-view").path(),
            original_screen.as_slice(),
            "the mounted ViewScreen entity identity is retained"
        );
        w.click("board-search-input", cx);
        w.press("secondary-a", cx);
        w.input("Retained catalogue search", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("view-tab-{active}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let second_click = session::read_view_catalog(&binding, board, &executor)
        .await
        .unwrap();
    assert_eq!(second_click.selected_view_id, active);
    assert_eq!(
        second_click.selection_revision,
        first_click.selection_revision + 1
    );
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            w.find("board-map-view").path(),
            original_screen.as_slice(),
            "the mounted ViewScreen entity identity is retained"
        );
        assert_eq!(
            w.find("board-search-input").value(),
            Some("Retained catalogue search")
        );
        w.double_click(format!("view-tab-{active}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let rename_click = session::read_view_catalog(&binding, board, &executor)
        .await
        .unwrap();
    assert_eq!(
        rename_click.selection_revision,
        second_click.selection_revision + 1
    );
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            w.find("board-map-view").path(),
            original_screen.as_slice(),
            "the mounted ViewScreen entity identity is retained"
        );
        assert_eq!(
            w.find("board-search-input").value(),
            Some("Retained catalogue search")
        );
        assert_eq!(w.find("view-inline-rename").focused(), Some(true));
        w.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("view-inline-rename").is_none());
        assert!(w.simulate_next_frame(cx) > 0);
        w.render_frame(cx);
        assert_eq!(
            w.find("board-map-view").path(),
            original_screen.as_slice(),
            "the mounted ViewScreen entity identity is retained"
        );
        assert_eq!(w.find(format!("view-tab-{active}")).focused(), Some(true));
        let selected_focus = w.focused(cx).unwrap();
        for backwards in [false, true] {
            let mut visited = Vec::new();
            loop {
                let focus = w
                    .focused(cx)
                    .expect("Tab traversal retains a focused control");
                if !visited.is_empty() && focus == selected_focus {
                    break;
                }
                assert!(
                    visited.len() < 128,
                    "Tab traversal must return to the selected tab"
                );
                assert!(
                    !visited.contains(&focus),
                    "Tab traversal repeats a control before the selected tab"
                );
                for id in (0..9)
                    .map(|n| Uuid::from_u128(700 + n))
                    .filter(|id| *id != active)
                {
                    if let Some(tab) = w.try_find(format!("view-tab-{id}")) {
                        assert_ne!(
                            tab.focused(),
                            Some(true),
                            "inactive view {id} is excluded from Tab traversal"
                        );
                    }
                }
                visited.push(focus);
                if backwards {
                    w.focus_prev(cx);
                } else {
                    w.focus_next(cx);
                }
                w.render_frame(cx);
            }
            assert_eq!(
                visited
                    .iter()
                    .filter(|focus| **focus == selected_focus)
                    .count(),
                1
            );
        }
        w.press("home", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            workspace.read(cx).destination(),
            Some(BoardDestination::view(board, Some(main)))
        );
        assert!(
            matches!(workspace.read(cx).page, Page::Board),
            "{}",
            workspace.read(cx).message
        );
        assert_eq!(w.find(format!("view-tab-{main}")).selected(), Some(true));
        assert_eq!(w.find(format!("view-tab-{main}")).focused(), Some(true));
        assert!(w.find(format!("row-{}", Uuid::from_u128(59))).visible());
        w.press("right", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let next = Uuid::from_u128(701);
        assert_eq!(
            workspace.read(cx).destination(),
            Some(BoardDestination::view(board, Some(next)))
        );
        assert_eq!(w.find(format!("view-tab-{next}")).focused(), Some(true));
        w.press("left", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            workspace.read(cx).destination(),
            Some(BoardDestination::view(board, Some(main)))
        );
        assert_eq!(w.find(format!("view-tab-{main}")).focused(), Some(true));
        w.press("end", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            workspace.read(cx).destination(),
            Some(BoardDestination::view(board, Some(active)))
        );
        assert!(w.find(format!("view-tab-{active}")).visible());
        assert_eq!(w.find(format!("view-tab-{active}")).focused(), Some(true));
        w.click(format!("view-menu-{active}"), cx);
        w.render_frame(cx);
        let rename = w.find_by_label("Rename view");
        w.click(rename.path().last().unwrap().clone(), cx);
        w.render_frame(cx);
        assert!(w.find("view-inline-rename").visible());
        w.press("secondary-a", cx);
        w.input("Do not save this name", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("view-inline-rename").visible());
        assert_eq!(
            w.find("view-inline-rename").value(),
            Some("Do not save this name")
        );
        // The failed save temporarily disabled the input; return to editing before Escape.
        w.click("view-inline-rename", cx);
        w.render_frame(cx);
        assert_eq!(w.find("view-inline-rename").focused(), Some(true));
        w.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("view-inline-rename").is_none());
        assert!(
            w.simulate_next_frame(cx) > 0,
            "Escape schedules focus after the tab remount"
        );
        w.render_frame(cx);
        assert_eq!(w.find(format!("view-tab-{active}")).label(), Some("Map 8"));
        assert_eq!(
            w.find(format!("view-tab-{active}")).focused(),
            Some(true),
            "Escape restores focus after the original tab remounts"
        );
        w.focus_next(cx);
        w.render_frame(cx);
        assert_ne!(w.find(format!("view-tab-{active}")).focused(), Some(true));
        w.focus_prev(cx);
        w.render_frame(cx);
        assert_eq!(w.find(format!("view-tab-{active}")).focused(), Some(true));
        workspace.update(cx, |workspace, cx| {
            workspace.navigate(Some(BoardDestination::board(board)), w, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            workspace.read(cx).destination(),
            Some(BoardDestination::view(board, Some(active)))
        );
        assert_eq!(w.find(format!("view-tab-{active}")).selected(), Some(true));
        assert!(w.find(format!("view-tab-{active}")).visible());
        workspace.update(cx, |workspace, cx| {
            workspace.open_linked_item_address(
                BoardDestination::board(board),
                Uuid::from_u128(59),
                w,
                cx,
            )
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let workspace = workspace.read(cx);
        assert!(workspace.linked_item_open);
        assert!(matches!(linked_events.borrow().as_slice(),
            [WorkspaceEvent::LinkedItemChanged { destination, item: Some(item), focus }]
                if *destination == BoardDestination::view(board, Some(active)) && *item == Uuid::from_u128(59) && *focus == ItemPanelFocus::default()));
        assert_eq!(
            workspace.destination(),
            Some(BoardDestination::view(board, Some(active)))
        );
        assert_eq!(
            format!(
                "{}/pulses/{}",
                workspace.destination().unwrap().web_path(),
                Uuid::from_u128(59)
            ),
            format!(
                "/web/boards/{board}/views/{active}/pulses/{}",
                Uuid::from_u128(59)
            )
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn deep_linked_view_applies_its_saved_filters(cx: &mut TestAppContext) {
    let view = Uuid::from_u128(302);
    let (window, visit) = visit_with(
        cx,
        Session::with_snapshot_and_views_for_tests(
            read(),
            vec![SavedView {
                board_id: Uuid::from_u128(201),
                position: 1,
                is_main: false,
                issues: Vec::new(),
                id: view,
                name: "Blank".into(),
                filter: String::new(),
                shared: false,
                owner: Uuid::from_u128(1),
                filters: ViewFilters {
                    include_empty_status: true,
                    ..Default::default()
                },
                kind: boardcraft_client::ViewKind::Table,
                settings: None,
                revision: 1,
            }],
        ),
        Some(BoardDestination::view(Uuid::from_u128(201), Some(view))),
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            workspace.read(cx).destination,
            Some(BoardDestination::view(Uuid::from_u128(201), Some(view)))
        );
        assert!(matches!(workspace.read(cx).page, Page::Board));
        let table = workspace.read(cx).table.clone().unwrap();
        assert!(
            table.read(cx).filters().include_empty_status,
            "the deep-linked view's saved filters must reach the shared table"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn saved_view_deletion_stale_missing_cannot_fail_the_next_destination(cx: &mut TestAppContext) {
    let board = Uuid::from_u128(201);
    let main = Uuid::from_u128(700);
    let removed = Uuid::from_u128(701);
    let binding =
        Session::with_snapshot_and_views_for_tests(read_open(), saved_view_deletion_views());
    let (window, visit) = visit_with(
        cx,
        binding,
        Some(BoardDestination::view(board, Some(removed))),
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    for late_catalog in [false, true] {
        cx.update_window(window, |_, w, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.navigate(Some(BoardDestination::view(board, Some(removed))), w, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            workspace.update(cx, |workspace, cx| {
                if late_catalog {
                    workspace.table_access_lost(EditError::Missing, w, cx);
                }
                workspace.navigate(Some(BoardDestination::view(board, Some(main))), w, cx);
                assert!(workspace.pending && matches!(workspace.page, Page::Loading));
                workspace.table_access_lost(EditError::Missing, w, cx);
                assert!(workspace.pending && matches!(workspace.page, Page::Loading));
                assert!(workspace.message.is_empty());
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let state = workspace.read(cx);
            assert!(matches!(state.page, Page::Board));
            assert_eq!(
                state.destination,
                Some(BoardDestination::view(board, Some(main)))
            );
            assert!(
                state.message.is_empty(),
                "neither a replaced report nor an obsolete catalog read leaves a failure footer"
            );
            assert_eq!(w.find(format!("view-tab-{main}")).selected(), Some(true));
        })
        .unwrap();
    }
}

fn saved_view_deletion_views() -> Vec<SavedView> {
    (0..2)
        .map(|index| {
            serde_json::from_value(serde_json::json!({
        "id":Uuid::from_u128(700+index),"board_id":Uuid::from_u128(201),
        "name":if index==0 { "Main table" } else { "Release table" },
        "filter":"","shared":true,"owner":Uuid::from_u128(1),"filters":{},
        "kind":"table","settings":{},"revision":1,"issues":[],"position":index,"is_main":index==0
    })).unwrap()
        })
        .collect()
}

#[gpui_kit::test]
fn saved_view_deletion_peer_removal_recovers_only_after_an_authorized_absence(
    cx: &mut TestAppContext,
) {
    for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
        let board = Uuid::from_u128(201);
        let main = Uuid::from_u128(700);
        let removed = Uuid::from_u128(701);
        let binding =
            Session::with_snapshot_and_views_for_tests(read_open(), saved_view_deletion_views());
        let (window, visit) = visit_with_presentation(
            cx,
            binding,
            Some(BoardDestination::view(board, Some(removed))),
            Rc::new(Services),
            presentation,
        );
        let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
        cx.update_window(window, |_, _, cx| {
            workspace.update(cx, |workspace, _| {
                workspace.session = Session::with_snapshot_and_views_for_tests(
                    read_open(),
                    saved_view_deletion_views()
                        .into_iter()
                        .filter(|view| view.is_main)
                        .collect(),
                );
            });
            let table = workspace.read(cx).table.clone().unwrap();
            table.update(cx, |_, cx| cx.emit(AccessLost(EditError::Missing)));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let state = workspace.read(cx);
            assert!(matches!(state.page, Page::Board));
            assert_eq!(
                state.destination,
                Some(BoardDestination::view(board, Some(main)))
            );
            assert!(state.message.is_empty());
            assert_eq!(
                state.table.as_ref().unwrap().read(cx).view_label(),
                "Main table"
            );
            assert_eq!(visit.read(cx).rejected, 0);
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn saved_view_deletion_read_errors_and_surviving_views_never_fall_back(cx: &mut TestAppContext) {
    for mode in [
        "present",
        "denied",
        "session",
        "board",
        "catalog_unavailable",
    ] {
        let board = Uuid::from_u128(201);
        let removed = Uuid::from_u128(701);
        let destination = BoardDestination::view(board, Some(removed));
        let binding =
            Session::with_snapshot_and_views_for_tests(read_open(), saved_view_deletion_views());
        let (window, visit) = visit_with(cx, binding, Some(destination));
        let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
        cx.update_window(window, |_, w, cx| {
            if mode == "board" {
                workspace.update(cx, |workspace, cx| {
                    workspace.show_snapshot(board, "Review".into(), read_open(), w, cx)
                });
            } else if mode == "catalog_unavailable" {
                workspace.update(cx, |workspace, _| {
                    workspace.session = Session::unavailable()
                });
            }
            let error = match mode {
                "denied" => EditError::PermissionDenied,
                "session" => EditError::SessionRejected,
                _ => EditError::Missing,
            };
            let table = workspace.read(cx).table.clone().unwrap();
            table.update(cx, |_, cx| cx.emit(AccessLost(error)));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let state = workspace.read(cx);
            assert!(
                matches!(state.page, Page::Failed),
                "{mode}: access failures retain their failure screen"
            );
            assert_eq!(
                state.destination,
                Some(if mode == "board" {
                    BoardDestination::board(board)
                } else {
                    destination
                })
            );
            assert!(!state.message.is_empty());
            assert_eq!(visit.read(cx).rejected, usize::from(mode == "session"));
            assert!(w.try_find("content-scroll").is_none());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn saved_view_deletion_own_pending_delete_suppresses_the_obsolete_report(cx: &mut TestAppContext) {
    let board = Uuid::from_u128(201);
    let removed = Uuid::from_u128(701);
    let destination = BoardDestination::view(board, Some(removed));
    let binding =
        Session::with_snapshot_and_views_for_tests(read_open(), saved_view_deletion_views());
    let (window, visit) = visit_with(cx, binding, Some(destination));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("view-menu-{removed}"), cx);
        w.render_frame(cx);
        let delete = w
            .within("popup-menu")
            .find_by_label("Delete view")
            .bounds()
            .center();
        w.pointer_down(delete, MouseButton::Left, cx);
        w.pointer_up(delete, MouseButton::Left, cx);
        let table = workspace.read(cx).table.clone().unwrap();
        assert!(
            table.read(cx).deleting_active_view(cx),
            "the actual Delete command is pending"
        );
        workspace.update(cx, |workspace, cx| {
            workspace.table_access_lost(EditError::Missing, w, cx)
        });
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert!(workspace.read(cx).message.is_empty());
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let state = workspace.read(cx);
        assert!(matches!(state.page, Page::Board));
        assert_eq!(
            state.destination,
            Some(destination),
            "the fixture's rejected Delete keeps the current view"
        );
        assert!(state.message.is_empty());
        assert!(
            !state
                .table
                .as_ref()
                .unwrap()
                .read(cx)
                .deleting_active_view(cx)
        );
        assert!(w.find("view-operation-error").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn missing_saved_view_does_not_open_main_table(cx: &mut TestAppContext) {
    let (window, visit) = visit_with(
        cx,
        Session::with_snapshot_and_views_for_tests(read_open(), Vec::new()),
        Some(BoardDestination::view(
            Uuid::from_u128(201),
            Some(Uuid::from_u128(302)),
        )),
    );
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let workspace = visit.read(cx).workspace.read(cx);
        assert!(matches!(workspace.page, Page::Failed));
        assert_eq!(workspace.message, "Destination unavailable");
        assert!(w.try_find("content-scroll").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn large_saved_view_pages_its_combined_filters_and_returns_to_main_table(cx: &mut TestAppContext) {
    use boardcraft_client::{
        ColumnTable, SavedItem, StatusCell, StatusChoice, StatusTable, TableWindow,
    };
    use gpui_kit::{ScrollDelta, point};

    let board = Uuid::from_u128(201);
    let view = Uuid::from_u128(303);
    let stamp = Uuid::from_u128(304);
    let column = Uuid::from_u128(401);
    let filters = ViewFilters {
        status_values: vec!["blocked".into()],
        ..Default::default()
    };
    let saved = SavedView {
        board_id: Uuid::from_u128(201),
        position: 1,
        is_main: false,
        issues: Vec::new(),
        id: view,
        name: "Blocked releases".into(),
        filter: "  Release  ".into(),
        shared: false,
        owner: Uuid::from_u128(1),
        filters: filters.clone(),
        kind: boardcraft_client::ViewKind::Table,
        settings: None,
        revision: 1,
    };
    let layout = |count, stamp| {
        let groups = serde_json::from_value(serde_json::json!([{
            "id":"work", "name":"Work", "colour":"#579bfc", "revision":1,
            "collapsed":false, "items":[], "item_count":1
        }, {
            "id":"later", "name":"Later", "colour":"#579bfc", "revision":1,
            "collapsed":false, "items":[], "item_count":count - 1
        }]))
        .unwrap();
        MainTableRead::from_structure_response(groups, 1, 1, true, true)
            .unwrap()
            .with_search_revision(stamp)
    };
    let columns = ColumnTable {
        actor_id: saved.owner,
        user_presentation: Default::default(),
        board_revision: 1,
        can_manage: true,
        columns: vec![
            serde_json::from_value(serde_json::json!({
                "id": column, "title":"Status", "kind":"status",
                "position":1, "width":160, "revision":1
            }))
            .unwrap(),
        ],
        hidden_columns: Vec::new(),
        cells: Vec::new(),
    };
    let page = |offset: usize, count: usize, named: bool| {
        let start = if named { 3000_u128 } else { 2000_u128 };
        let items = (offset..(offset + 48).min(count))
            .map(|ordinal| SavedItem {
                group_id: None,
                parent_item_id: None,
                id: Uuid::from_u128(start + ordinal as u128),
                title: if named {
                    format!("Release {ordinal}")
                } else {
                    format!("Board item {ordinal}")
                },
                revision: 1,
                update_count: 0,
            })
            .collect::<Vec<_>>();
        let status = StatusTable {
            column_id: column,
            title: "Status".into(),
            choices: vec![StatusChoice {
                key: "blocked".into(),
                label: "Blocked".into(),
                color: "#df2f4a".into(),
                state: 0,
            }],
            cells: items
                .iter()
                .map(|item| StatusCell {
                    item_id: item.id,
                    revision: item.revision,
                    value: named.then(|| "blocked".into()),
                })
                .collect(),
        };
        TableWindow {
            offset,
            board_revision: 1,
            view_revision: 1,
            search_revision: named.then_some(stamp),
            items,
            columns: columns.clone(),
            status: Some(status),
        }
    };
    let destination = BoardDestination::view(board, Some(view));
    let (window, visit) = visit_with(
        cx,
        Session::with_saved_view_windows_for_tests(
            layout(6582, None),
            page(0, 6582, false),
            saved,
            layout(503, Some(stamp)),
            (0..503)
                .step_by(48)
                .map(|offset| page(offset, 503, true))
                .collect(),
        ),
        Some(BoardDestination::parse_web_path(&destination.web_path()).unwrap()),
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let last = Uuid::from_u128(3502);
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let workspace = workspace.read(cx);
        assert_eq!(workspace.destination, Some(destination));
        assert!(matches!(workspace.page, Page::Board));
        let table = workspace.table.as_ref().unwrap().read(cx);
        assert_eq!(table.view_label(), "Blocked releases");
        assert_eq!(table.filters(), &filters);
        assert_eq!(w.find("board-search-input").value(), Some("  Release  "));
        assert_eq!(table.row_window_position(0).0, Some(Uuid::from_u128(3000)));
        assert_eq!(table.row_window_position(502).0, None);
        w.click("add-input-work", cx);
        w.input("Unsent release draft", cx);
        w.scroll(
            "content-scroll",
            ScrollDelta::Pixels(point(px(0.), px(-1_000_000.))),
            cx,
        );
        w.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let table = workspace.read(cx).table.as_ref().unwrap().read(cx);
        assert_eq!(table.row_window_position(502).0, Some(last));
        assert!(w.find(format!("row-{last}")).visible());
        let main = table.canonical_main_view_id(cx).unwrap();
        w.scroll(
            "content-scroll",
            ScrollDelta::Pixels(point(px(0.), px(1_000_000.))),
            cx,
        );
        w.click(format!("view-tab-{main}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let workspace = workspace.read(cx);
        let table = workspace.table.as_ref().unwrap().read(cx);
        assert_eq!(
            workspace.destination,
            Some(BoardDestination::view(
                board,
                table.canonical_main_view_id(cx)
            ))
        );
        assert_eq!(table.view_label(), "Main table");
        assert_eq!(table.filters(), &ViewFilters::default());
        assert_eq!(w.find("board-search-input").value(), Some(""));
        assert_eq!(table.row_window_position(0).0, Some(Uuid::from_u128(2000)));
        assert_eq!(
            w.find("add-input-work").value(),
            Some("Unsent release draft")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn workspace_takes_focus_from_the_removed_sign_in_field(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(visit.read(cx).workspace.read(cx).focus.is_focused(window));
        window.press("tab", cx);
        assert!(!visit.read(cx).workspace.read(cx).focus.is_focused(window));
    })
    .unwrap();
}

#[gpui_kit::test]
fn permission_loss_keeps_session_while_rejection_requests_sign_in(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, _, cx| {
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |_, cx| cx.emit(AccessLost(EditError::PermissionDenied)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        assert_eq!(visit.read(cx).rejected, 0);
        assert!(matches!(workspace.read(cx).page, Page::Failed));
        assert_eq!(workspace.read(cx).message, "Destination unavailable");
        workspace.update(cx, |workspace, cx| {
            workspace.show_snapshot(Uuid::from_u128(201), "Review".into(), read(), window, cx)
        });
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |_, cx| cx.emit(AccessLost(EditError::SessionRejected)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(visit.read(cx).rejected, 1));
}

#[gpui_kit::test]
fn back_cancels_inbox_read_without_populating_the_returned_board(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("notifications", cx);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
        assert!(workspace.read(cx).pending);
        window.press("escape", cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(matches!(workspace.page, Page::Board));
        assert!(!workspace.pending);
        assert!(workspace.inbox.is_none());
    });
}

#[gpui_kit::test]
fn notification_opens_its_item_uuid_in_the_item_pane(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("notifications", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(format!("notification-open-{}", Uuid::from_u128(900)), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        let pane = workspace
            .read(cx)
            .item_screen
            .as_ref()
            .expect("notification item pane");
        assert_eq!(pane.read(cx).item_id(), Uuid::from_u128(61));
        assert!(workspace.read(cx).linked_item_open);
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_share_copies_distinct_links_and_returns_to_current_view(cx: &mut TestAppContext) {
    let board = Uuid::from_u128(201);
    let destination = BoardDestination::view(board, Some(Uuid::from_u128(701)));
    let binding =
        Session::with_snapshot_and_views_for_tests(read_open(), saved_view_deletion_views());
    let (window, visit) = visit_with(cx, binding, Some(destination));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("share", cx);
        w.render_frame(cx);
        assert!(w.has_active_dialog(cx));
        assert_eq!(w.find("board-share-url").focused(), Some(true));
        w.key_down("tab", false, cx);
        w.render_frame(cx);
        assert_eq!(w.find("copy-link").focused(), Some(true));
        w.key_down("enter", false, cx);
        w.render_frame(cx);
        assert!(w.has_active_dialog(cx));
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap();
        assert!(copied.ends_with(&BoardDestination::board(board).web_path()));
    })
    .unwrap();
    cx.run_until_parked();
    for (button, target) in [
        ("copy-link", BoardDestination::board(board)),
        ("copy-current-view", destination),
    ] {
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(button, cx);
            w.render_frame(cx);
            let url = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .unwrap();
            assert!(url.ends_with(&target.web_path()), "{url}");
        })
        .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(window, |_, w, cx| {
        assert!(workspace.update(cx, |s, cx| s.back(w, cx)));
        w.render_frame(cx);
        assert!(!w.has_active_dialog(cx));
        assert_eq!(workspace.read(cx).destination, Some(destination));
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_share_failed_copy_keeps_the_address_for_manual_copy(cx: &mut TestAppContext) {
    let board = Uuid::from_u128(201);
    let binding =
        Session::with_snapshot_and_views_for_tests(read_open(), saved_view_deletion_views())
            .with_text_clipboard_writer(|_| false);
    let (window, _) = visit_with(cx, binding, Some(BoardDestination::board(board)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("share", cx);
        w.render_frame(cx);
        w.click("copy-link", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("copy-link-error").visible());
        assert!(w.try_find("copy-link-status").is_none());
        let url = w.find("board-share-url").value().unwrap().to_owned();
        assert!(url.ends_with(&BoardDestination::board(board).web_path()));
        w.input("replacement", cx);
        assert_eq!(w.find("board-share-url").value(), Some(url.as_str()));
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(!w.has_active_dialog(cx));
    })
    .unwrap();
}

#[gpui_kit::test]
fn name_submission_blocks_share_and_navigation_until_it_settles(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let item = Uuid::from_u128(59);
    cx.update_window(window, |_, window, cx| {
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |table, cx| table.focus_item(item, window, cx));
        window.render_frame(cx);
        window.double_click(format!("item-{item}"), cx);
        assert!(workspace.read(cx).is_busy(cx));
        assert_eq!(window.find("share").disabled(), Some(true));
        window.press("ctrl-a", cx);
        window.input("Pending name", cx);
        window.press("enter", cx);
        assert!(workspace.read(cx).is_busy(cx));
        assert_eq!(window.find("share").disabled(), Some(true));
        workspace.update(cx, |workspace, cx| workspace.navigate(None, window, cx));
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            workspace.read(cx).destination,
            Some(BoardDestination::view(
                Uuid::from_u128(201),
                workspace
                    .read(cx)
                    .table
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .canonical_main_view_id(cx)
            ))
        );
        window.press("escape", cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!workspace.read(cx).is_busy(cx));
        assert_ne!(window.find("share").disabled(), Some(true));
    })
    .unwrap();
}

fn touch(phase: TouchPhase, position: gpui_kit::Point<gpui_kit::Pixels>) -> TouchEvent {
    TouchEvent {
        id: TouchId(1),
        phase,
        position,
        predicted_position: None,
        timestamp: None,
        force: None,
    }
}

fn tap_home_control(window: &mut Window, id: impl Into<gpui_kit::ElementId>, cx: &mut App) {
    let target = window.find(id);
    assert!(target.visible());
    let position = target.bounds().center();
    window.dispatch_event(touch(TouchPhase::Started, position).to_platform_input(), cx);
    window.dispatch_event(touch(TouchPhase::Ended, position).to_platform_input(), cx);
}

#[gpui_kit::test]
fn mobile_home_taps_open_the_board_and_stars_are_separate(cx: &mut TestAppContext) {
    let state = Rc::new(AuxiliaryState {
        favorite: Cell::new(true),
        multiple_workspaces: true,
        ..Default::default()
    });
    let (window, visit) = visit_home(cx, Rc::new(AuxiliaryServices::new(state.clone())));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let board = Uuid::from_u128(202);
    for control in ["home-art", "home-card-open", "home-open"] {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(matches!(workspace.read(cx).page, Page::Home));
            tap_home_control(window, format!("{control}-{board}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(workspace.read(cx).displayed_board(), Some(board));
            tap_home_control(window, "mobile-board-back", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        tap_home_control(window, "mobile-home-favorites-browse", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("mobile-browse-title").label(),
            Some("My favorites")
        );
        tap_home_control(window, format!("mobile-browse-board-{board}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(workspace.read(cx).displayed_board(), Some(board));
        tap_home_control(window, "mobile-board-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("mobile-browse-title").label(),
            Some("My favorites")
        );
        tap_home_control(window, "mobile-browse-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        tap_home_control(window, format!("home-card-star-{board}"), cx);
        assert!(matches!(workspace.read(cx).page, Page::Home));
        assert!(workspace.read(cx).home_saving_favorite);
        tap_home_control(window, "mobile-home-favorites-browse", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::MobileBrowse));
        assert!(!workspace.read(cx).home_saving_favorite);
        assert!(!state.favorite.get());
        assert!(
            window
                .try_find(format!("mobile-browse-board-{board}"))
                .is_none()
        );
        tap_home_control(window, "mobile-browse-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(format!("home-card-star-{board}")).is_none());
        tap_home_control(window, format!("home-star-{board}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(state.favorite.get());
    assert_eq!(state.favorite_calls.get(), 2);
}

#[gpui_kit::test]
fn mobile_home_workspace_search_finds_the_eleventh_workspace_and_retains_back(
    cx: &mut TestAppContext,
) {
    let state = Rc::new(AuxiliaryState {
        multiple_workspaces: true,
        extra_workspaces: true,
        ..Default::default()
    });
    let (window, visit) = visit_home(cx, Rc::new(AuxiliaryServices::new(state.clone())));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let first_workspace = Uuid::from_u128(1);
    let second_workspace = Uuid::from_u128(2);
    let remote_workspace = Uuid::from_u128(11);
    let first_board = Uuid::from_u128(201);
    let second_board = Uuid::from_u128(202);
    let remote_board = Uuid::from_u128(211);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        tap_home_control(window, "mobile-home-recent-browse", cx);
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::QuickSearch));
        tap_home_control(window, "mobile-search-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Home));
        assert!(
            window
                .try_find(format!("home-workspace-{}", Uuid::from_u128(10)))
                .is_some()
        );
        assert!(
            window
                .try_find(format!("home-workspace-{remote_workspace}"))
                .is_none()
        );
        state.home_failures.set(1);
        tap_home_control(window, "mobile-home-workspaces-browse", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::MobileBrowse));
        assert!(
            window
                .try_find(format!("mobile-browse-workspace-{first_workspace}"))
                .is_none()
        );
        tap_home_control(window, "mobile-browse-retry", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("mobile-browse-title").label(),
            Some("Workspaces")
        );
        assert!(window.try_find("workspace-switcher-trigger").is_none());
        assert!(window.try_find("workspace-my-work").is_none());
        assert!(window.try_find("manage-workspace").is_none());
        tap_home_control(window, "mobile-browse-search", cx);
        window.input("REMOTE", cx);
        window.render_frame(cx);
        assert!(
            window
                .try_find(format!("mobile-browse-workspace-{first_workspace}"))
                .is_none()
        );
        tap_home_control(
            window,
            format!("mobile-browse-workspace-{remote_workspace}"),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("mobile-browse-title").label(),
            Some("Remote Research")
        );
        assert!(
            window
                .try_find(format!("mobile-browse-board-{first_board}"))
                .is_none()
        );
        assert!(
            window
                .try_find(format!("mobile-browse-board-{second_board}"))
                .is_none()
        );
        tap_home_control(window, format!("mobile-browse-board-{remote_board}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(workspace.read(cx).displayed_board(), Some(remote_board));
        tap_home_control(window, "mobile-board-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::MobileBrowse));
        assert_eq!(
            window.find("mobile-browse-title").label(),
            Some("Remote Research")
        );
        assert!(
            window
                .try_find(format!("mobile-browse-board-{remote_board}"))
                .is_some()
        );
        tap_home_control(window, "mobile-browse-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("mobile-browse-title").label(),
            Some("Workspaces")
        );
        assert_eq!(window.find("mobile-browse-query").value(), Some("REMOTE"));
        assert!(
            window
                .try_find(format!("mobile-browse-workspace-{first_workspace}"))
                .is_none()
        );
        assert!(
            window
                .try_find(format!("mobile-browse-workspace-{remote_workspace}"))
                .is_some()
        );
        tap_home_control(window, "mobile-browse-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        tap_home_control(window, format!("home-workspace-{second_workspace}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("mobile-browse-title").label(), Some("Projects"));
        assert!(
            window
                .try_find(format!("mobile-browse-board-{first_board}"))
                .is_none()
        );
        assert!(
            window
                .try_find(format!("mobile-browse-board-{second_board}"))
                .is_some()
        );
        tap_home_control(window, "mobile-browse-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Home));
        tap_home_control(window, "mobile-home-workspaces-search", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("mobile-browse-title").label(),
            Some("Workspaces")
        );
        assert_eq!(window.find("mobile-browse-query").focused(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn mobile_row_tap_opens_the_item_screen_and_back_keeps_the_same_table(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read_open()),
        UiPresentation::Mobile,
        None,
        services,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let board = Uuid::from_u128(201);
    let item = Uuid::from_u128(59);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Home));
        workspace.update(cx, |workspace, cx| {
            workspace.navigate(Some(BoardDestination::board(board)), window, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    let table = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(matches!(workspace.read(cx).page, Page::Board));
            let table = workspace.read(cx).table.clone().unwrap();
            window.render_frame(cx);
            table
        })
        .unwrap();
    let opened = Rc::new(Cell::new(false));
    let observed = opened.clone();
    let _events =
        cx.update(|cx| cx.subscribe(&table, move |_, _: &OpenItem, _| observed.set(true)));
    cx.update_window(window, |_, window, cx| {
        let position = window.find(format!("item-{item}")).bounds().center();
        window.dispatch_event(touch(TouchPhase::Started, position).to_platform_input(), cx);
        window.dispatch_event(touch(TouchPhase::Ended, position).to_platform_input(), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            matches!(workspace.read(cx).page, Page::Item),
            "touch tap must open the item page"
        );
        assert!(opened.get(), "row tap must emit OpenItem");
        assert!(workspace.read(cx).item_screen.is_some());
        assert_eq!(
            workspace.read(cx).table.as_ref().unwrap().entity_id(),
            table.entity_id()
        );
        assert!(
            window.try_find(format!("edit-name-{item}")).is_none(),
            "a touch tap opens the item instead of starting rename"
        );
        assert!(window.try_find("mobile-item-name").is_some());
    })
    .unwrap();
    let retained_item = cx.read(|cx| workspace.read(cx).item_screen.clone().unwrap());
    cx.update_window(window, |_, _, cx| {
        retained_item.update(cx, |_, cx| cx.emit(ItemScreenEvent::OpenSearch));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::QuickSearch));
        assert_eq!(
            workspace
                .read(cx)
                .item_search_origin
                .as_ref()
                .unwrap()
                .screen
                .entity_id(),
            retained_item.entity_id()
        );
        window.click("mobile-search-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Item));
        assert_eq!(
            workspace.read(cx).item_screen.as_ref().unwrap().entity_id(),
            retained_item.entity_id()
        );
        assert_eq!(
            workspace.read(cx).table.as_ref().unwrap().entity_id(),
            table.entity_id()
        );
        assert!(workspace.read(cx).item_search_origin.is_none());
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Item));
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            workspace.read(cx).table.as_ref().unwrap().entity_id(),
            table.entity_id()
        );
        assert!(window.try_find("mobile-board-back").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn desktop_double_click_still_renames_and_never_opens_the_item(cx: &mut TestAppContext) {
    let (window, visit) = visit_with(cx, Session::with_snapshot_for_tests(read_open()), None);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let item = Uuid::from_u128(59);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.double_click(format!("item-{item}"), cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert!(workspace.read(cx).item_screen.is_none());
        assert!(window.try_find(format!("edit-name-{item}")).is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn item_activity_back_returns_to_the_item_before_the_board(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let services = Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default())));
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read_open()),
        UiPresentation::Mobile,
        None,
        services,
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let board = Uuid::from_u128(201);
    let item = Uuid::from_u128(59);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        workspace.update(cx, |workspace, cx| {
            workspace.navigate(Some(BoardDestination::board(board)), window, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |table, cx| table.focus_item(item, window, cx));
        window.render_frame(cx);
        let position = window.find(format!("item-{item}")).bounds().center();
        window.dispatch_event(touch(TouchPhase::Started, position).to_platform_input(), cx);
        window.dispatch_event(touch(TouchPhase::Ended, position).to_platform_input(), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Item));
        window.click("mobile-item-more", cx);
        window.click("mobile-item-sheet-activity", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Item));
        // The snapshot session has no item preview endpoint. The activity tab
        // opens in the retained rich pane even while that preview needs retry.
        assert!(window.find("mobile-rich-back").visible());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("mobile-rich-back").is_none());
        assert!(matches!(workspace.read(cx).page, Page::Item));
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_actions_menu_lists_the_expected_order(cx: &mut TestAppContext) {
    let (window, visit) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default()))),
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("board-heading-actions", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let order = [
            "Activity log",
            "Integrate",
            "Import items",
            "Rename board",
            "Import data to a new board",
            "Archived & deleted content",
            "Archive board",
            "Delete board",
        ];
        let ys = order.map(|label| {
            w.within("popup-menu")
                .find_by_label(label)
                .bounds()
                .center()
                .y
        });
        assert!(ys.windows(2).all(|pair| pair[0] < pair[1]), "{ys:?}");
        assert!(
            visit
                .read(cx)
                .workspace
                .read(cx)
                .board_organization
                .is_none()
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_actions_owner_only_items_follow_the_account_role(cx: &mut TestAppContext) {
    use super::board_organization::BoardHeadingAction;

    // Label order is one source: both the desktop heading menu and the mobile
    // action sheet render this list.
    let labels = BoardHeadingAction::ALL.map(|action| action.label());
    assert_eq!(
        labels,
        [
            "Activity log",
            "Integrate",
            "Import items",
            "Rename board",
            "Import data to a new board",
            "Archived & deleted content",
            "Archive board",
            "Delete board",
        ]
    );

    let disabled = |action: BoardHeadingAction, owner: bool, can_import: bool| {
        action.disabled(owner, can_import, true)
    };
    for action in [
        BoardHeadingAction::ImportItems,
        BoardHeadingAction::Rename,
        BoardHeadingAction::Archive,
        BoardHeadingAction::Delete,
    ] {
        assert!(
            disabled(action, false, true),
            "{} non-owner",
            action.label()
        );
        assert!(!disabled(action, true, true), "{} owner", action.label());
    }
    assert!(disabled(BoardHeadingAction::ImportItems, true, false));
    assert!(!disabled(BoardHeadingAction::ActivityLog, false, false));
    assert!(!disabled(BoardHeadingAction::Recovery, false, false));
    assert!(!disabled(BoardHeadingAction::Integrate, false, false));
    assert!(!disabled(BoardHeadingAction::Integrate, true, true));
    assert!(BoardHeadingAction::Integrate.disabled(true, true, false));
    assert!(!disabled(BoardHeadingAction::ImportData, true, false));
    assert!(disabled(BoardHeadingAction::ImportData, false, true));
    assert!(BoardHeadingAction::ActivityLog.disabled(true, true, false));

    // The shared menu still renders the owner-scoped rows, disabled for a
    // non-owner rather than hidden.
    let (window, _) = visit_with(
        cx,
        Session::with_snapshot_for_tests(read()),
        Some(BoardDestination::board(Uuid::from_u128(201))),
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("board-heading-actions", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        for label in [
            "Import items",
            "Rename board",
            "Archive board",
            "Delete board",
        ] {
            let _ = w.within("popup-menu").find_by_label(label);
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_list_row_menu_lists_the_expected_order(cx: &mut TestAppContext) {
    let id = Uuid::from_u128(201);
    let (window, _) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default()))),
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("board-menu-{id}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let order = [
            "Rename",
            "Move to",
            "Change type",
            "Add to favorites",
            "Duplicate",
            "Save as a template",
            "Archive",
            "Delete",
            "Archived & deleted boards",
        ];
        let ys = order.map(|label| {
            w.within("popup-menu")
                .find_by_label(label)
                .bounds()
                .center()
                .y
        });
        assert!(ys.windows(2).all(|pair| pair[0] < pair[1]), "{ys:?}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn archive_confirm_uses_the_expected_copy(cx: &mut TestAppContext) {
    let (window, _) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default()))),
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("board-heading-actions", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let archive = w
            .within("popup-menu")
            .find_by_label("Archive board")
            .bounds()
            .center();
        w.pointer_down(archive, MouseButton::Left, cx);
        w.pointer_up(archive, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("board-state-confirm").label(),
            Some("Archive board")
        );
        assert!(
            w.try_find("board-state-description").is_some(),
            "the confirmation describes the retained board"
        );
        assert_eq!(
            w.find_by_label(
                "Review and its contents will be hidden. Restore it from Archived & deleted boards in this workspace."
            )
            .bounds()
            .center()
            .y,
            w.find("board-state-description").bounds().center().y
        );
    })
    .unwrap();
}

/// Move destinations offer active workspaces only, and Change type starts from
/// the board's own accepted record rather than whichever catalogue entry the
/// list happened to carry.
#[gpui_kit::test]
fn organization_uses_active_workspaces_and_the_latest_board_record(cx: &mut TestAppContext) {
    use super::board_organization::BoardCommand;

    let state = Rc::new(AuxiliaryState {
        archived_workspace: true,
        ..AuxiliaryState::default()
    });
    state.change_type_record.replace(Some(BoardRecord {
        id: Uuid::from_u128(201),
        workspace_id: Uuid::from_u128(1),
        name: "Review".into(),
        access_type: "private".into(),
        subscriber_ids: vec![Uuid::from_u128(701)],
        revision: 4,
        ..BoardRecord::default()
    }));
    let (window, visit) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(AuxiliaryServices::new(state.clone())),
    );
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let workspace = visit.read(cx).workspace.clone();
        let (choices, listed) = {
            let workspace = workspace.read(cx);
            (
                workspace.board_workspace_choices(),
                workspace
                    .home
                    .as_ref()
                    .map(|home| home.workspaces.len())
                    .unwrap_or_default(),
            )
        };
        assert_eq!(listed, 2, "Home lists the active and archived workspaces");
        assert_eq!(
            choices,
            vec![(Uuid::from_u128(1), "boardcraft".to_owned())],
            "an archived workspace is not a destination"
        );
        let entry = workspace
            .read(cx)
            .board_entry(Uuid::from_u128(201))
            .unwrap();
        assert!(entry.subscriber_ids.is_empty(), "the list entry is stale");
        workspace.update(cx, |view, cx| {
            view.open_board_organization(BoardCommand::ChangeType, entry, w, cx);
        });
        w.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        // The subscriber section only renders for a non-Main type, so it proves
        // the record's access type replaced the stale list entry.
        assert!(
            w.try_find("board-subscriber-00000000-0000-0000-0000-0000000002bd")
                .is_some(),
            "the stored subscriber is offered"
        );
        assert_eq!(
            w.find("board-subscriber-00000000-0000-0000-0000-0000000002bd")
                .checked(),
            Some(true),
            "the stored subscriber is preselected"
        );
        assert_eq!(state.record_calls.get(), 1, "the board record was read");
    })
    .unwrap();
}

/// The Integrate surface is a real catalogue and save path: a template opens
/// the setup editor, Save posts the accepted revision and the Manage tab shows
/// the stored integration.
#[gpui_kit::test]
fn integrate_template_saves_once_and_lists_the_accepted_record(cx: &mut TestAppContext) {
    let state = Rc::new(AuxiliaryState::default());
    let (window, visit) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(AuxiliaryServices::new(state.clone())),
    );
    cx.simulate_window_resize(window, size(px(1200.), px(900.)));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let workspace = visit.read(cx).workspace.clone();
        workspace.update(cx, |view, cx| {
            view.open_board_integrations(Uuid::from_u128(201), w, cx)
        });
        w.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("integrations-tab-create").is_some());
        w.click("integration-use-call", cx);
        w.render_frame(cx);
        assert!(w.try_find("integration-save").is_some());
        w.click("integration-token", cx);
        assert_eq!(w.find("integration-token").focused(), Some(true));
        w.input("pointer-token", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("integration-save", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(
            w.try_find("integration-save").is_none(),
            "the editor closes after the accepted save"
        );
    })
    .unwrap();
    let saved = state.saved_integrations.borrow();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].revision, 0, "the template creates at revision 0");
    assert_eq!(saved[0].kind, "call");
    assert_eq!(saved[0].name, "Aircall · Log a call");
    assert_eq!(saved[0].group_id, "work");
    assert!(!saved[0].enabled);
    assert_eq!(saved[0].token.as_deref(), Some("pointer-token"));
    let stored = state.integrations.borrow();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].revision, 1);
    assert!(stored[0].has_token);
}

/// Manage is a real accepted-record surface: an enabled call pauses at its
/// revision, and the setup editor's Discard leaves without saving. Both act from
/// the dialog footer/card controls, not the board behind it.
#[gpui_kit::test]
fn integrate_manage_pauses_the_record_and_discard_closes_the_editor(cx: &mut TestAppContext) {
    let state = Rc::new(AuxiliaryState::default());
    let id = Uuid::from_u128(701);
    state.integrations.borrow_mut().push(BoardIntegration {
        id,
        board_id: Uuid::from_u128(201),
        revision: 3,
        name: "Aircall · Log a call".into(),
        kind: "call".into(),
        group_id: "work".into(),
        phone_column_id: None,
        reported_by_column_id: None,
        message_column_id: None,
        enabled: true,
        has_token: true,
        actor_id: Uuid::from_u128(601),
        created_by: Uuid::from_u128(601),
    });
    let (window, visit) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(AuxiliaryServices::new(state.clone())),
    );
    cx.simulate_window_resize(window, size(px(1200.), px(900.)));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let workspace = visit.read(cx).workspace.clone();
        workspace.update(cx, |view, cx| {
            view.open_board_integrations(Uuid::from_u128(201), w, cx)
        });
        w.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("integrations-tab-manage", cx);
        w.render_frame(cx);
        w.click(format!("integration-toggle-{id}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let saved = state.saved_integrations.borrow().clone();
        assert_eq!(saved.len(), 1, "Pause saves once");
        assert!(!saved[0].enabled, "Pause writes the disabled record");
        assert_eq!(saved[0].revision, 3, "Pause saves the accepted revision");
        w.click(format!("integration-edit-{id}"), cx);
        w.render_frame(cx);
        assert!(
            w.try_find("integration-save").is_some(),
            "the editor opened"
        );
        w.click("integration-discard", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(
            w.try_find("integration-save").is_none(),
            "Discard leaves the editor without saving"
        );
        assert_eq!(
            state.saved_integrations.borrow().len(),
            1,
            "Discard must not submit another record"
        );
    })
    .unwrap();
}
/// The board log pages from the host instead of ending at the first read: the
/// Older changes button stays available while the host has more entries.
#[gpui_kit::test]
fn board_activity_reads_the_next_page_instead_of_capping_the_log(cx: &mut TestAppContext) {
    let state = Rc::new(AuxiliaryState {
        activity_rows: Cell::new(230),
        ..AuxiliaryState::default()
    });
    let (window, visit) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(AuxiliaryServices::new(state.clone())),
    );
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let workspace = visit.read(cx).workspace.clone();
        workspace.update(cx, |view, cx| {
            view.open_activity(Uuid::from_u128(201), None, "Activity Log".into(), w, cx)
        });
        w.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    // Page to the end of the first loaded window, then read the next host page.
    for _ in 0..4 {
        cx.update_window(window, |_, w, cx| {
            let workspace = visit.read(cx).workspace.clone();
            workspace.update(cx, |view, cx| {
                view.load_activity(crate::activity::Read::More, w, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let workspace = visit.read(cx).workspace.clone();
        let workspace = workspace.read(cx);
        assert_eq!(
            workspace.activity.page.entries.len(),
            230,
            "the older page was appended"
        );
        assert!(!workspace.activity.page.has_more);
        assert!(w.try_find("activity-older").is_none());
    })
    .unwrap();
    assert_eq!(state.activity_calls.get(), 5, "one read per 50-row page");
}

#[gpui_kit::test]
fn mobile_administration_sections_switch_and_dismiss(cx: &mut TestAppContext) {
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Mobile,
        None,
        Rc::new(Services),
    );
    cx.simulate_window_resize(window, size(px(390.), px(844.)));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |v, cx| v.open_users(w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("admin-section-Security").is_none());
        w.click("admin-switch", cx);
        w.render_frame(cx);
        w.click("admin-section-Security", cx);
        w.render_frame(cx);
        w.click("admin-page-Sessions", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("session-refresh").is_some());
        w.click("admin-switch", cx);
        w.render_frame(cx);
        assert!(w.try_find("admin-page-Sessions").is_some());
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("admin-page-Sessions").is_none());
        assert!(w.try_find("session-refresh").is_some());
        w.click("admin-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| assert!(workspace.read(cx).directory.is_none()));
}

#[gpui_kit::test]
fn directory_validation_keeps_editor_and_escape_returns_to_list(cx: &mut TestAppContext) {
    for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
        let (window, visit) = visit_open(
            cx,
            Session::with_snapshot_for_tests(read()),
            presentation,
            None,
            Rc::new(Services),
        );
        let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
        cx.update_window(window, |_, window, cx| {
            workspace.update(cx, |v, cx| {
                if presentation.is_touch() {
                    v.open_teams(None, window, cx)
                } else {
                    v.open_users(window, cx)
                }
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(
                if presentation.is_touch() {
                    "new-team"
                } else {
                    "user-create"
                },
                cx,
            );
            window.render_frame(cx);
            window.click("directory-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("directory-save").is_some());
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("directory-save").is_none());
            if !presentation.is_touch() {
                window.click("admin-section-Security", cx);
                window.render_frame(cx);
                window.click("admin-page-Sessions", cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            if !presentation.is_touch() {
                assert!(window.try_find("admin-page-Sessions").is_some());
                window.click("admin-section-Directory", cx);
                window.render_frame(cx);
                window.click("admin-page-Users", cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            if !presentation.is_touch() {
                assert!(window.try_find("user-create").is_some());
            }
            assert!(window.try_find("close-directory").is_some());
            window.click("close-directory", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.read(|cx| assert!(workspace.read(cx).directory.is_none()));
    }
}

#[gpui_kit::test]
fn mobile_role_permissions_compare_then_filter(cx: &mut TestAppContext) {
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Mobile,
        None,
        Rc::new(Services),
    );
    cx.simulate_window_resize(window, size(px(390.), px(844.)));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |v, cx| v.open_users(w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("admin-switch", cx);
        w.render_frame(cx);
        w.click("admin-section-Permissions", cx);
        w.render_frame(cx);
        w.click("admin-page-Role permissions", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("permissions-Boards").label(),
            Some("Boards permissions · Compare all roles")
        );
        assert!(w.try_find("manage-teams").is_none());
        w.click("permissions-filter", cx);
        w.render_frame(cx);
        w.press("down", cx);
        w.press("down", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("permissions-Boards").label(),
            Some("Boards permissions · Member")
        );
        w.click("admin-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| assert!(workspace.read(cx).directory.is_none()));
}

#[gpui_kit::test]
fn workspace_sharing_adds_collaborator_and_protects_creator(cx: &mut TestAppContext) {
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Mobile,
        None,
        Rc::new(Services),
    );
    cx.simulate_window_resize(window, size(px(390.), px(844.)));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |v, cx| {
            v.sharing_dialog(
                Uuid::from_u128(1),
                Some(boardcraft_client::teams::WorkspaceChange::Read),
                w,
                cx,
            )
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("workspace-add").disabled(), Some(true));
        assert!(
            w.try_find(format!("workspace-remove-{}", Uuid::from_u128(601)))
                .is_none()
        );
        w.click("workspace-picker", cx);
        w.render_frame(cx);
        w.press("down", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_ne!(w.find("workspace-add").disabled(), Some(true));
        w.click("workspace-add", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(
            w.try_find(format!("workspace-remove-{}", Uuid::from_u128(602)))
                .is_some()
        );
        assert_eq!(w.find("workspace-add").disabled(), Some(true));
        w.click("close-workspace-sharing", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| assert!(workspace.read(cx).sharing.is_none()));
}

#[gpui_kit::test]
fn api_keys_failed_copy_selects_visible_key_and_back_conceals(cx: &mut TestAppContext) {
    let session = Session::with_snapshot_for_tests(read()).with_text_clipboard_writer(|text| {
        assert_eq!(text, "test-only-key");
        false
    });
    let (window, visit) = visit_open(cx, session, UiPresentation::Mobile, None, Rc::new(Services));
    cx.simulate_window_resize(window, size(px(390.), px(844.)));
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |v, cx| v.open_api_keys(w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("key-hidden").is_some());
        w.click("key-copy", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("key-visible").focused(), Some(true));
        assert_eq!(w.find("key-show").label(), Some("Hide"));
        workspace.update(cx, |v, cx| assert!(v.back(w, cx)));
        w.render_frame(cx);
        assert!(w.try_find("key-visible").is_none());
        assert!(w.try_find("key-hidden").is_some());
        w.click("key-rotate", cx);
        w.render_frame(cx);
        assert_eq!(w.find("key-confirm").label(), Some("Regenerate key"));
        w.click("key-cancel", cx);
        w.render_frame(cx);
        assert!(w.try_find("key-confirm").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn workspace_creation_validates_retries_and_recovery_selects_the_restored_workspace(
    cx: &mut TestAppContext,
) {
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Desktop,
        None,
        Rc::new(Services),
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |v, cx| v.edit_workspace(WorkspaceAction::Create, w, cx));
        w.render_frame(cx);
        assert_eq!(w.find("workspace-submit").disabled(), Some(true));
        w.input("Taken", cx);
        w.render_frame(cx);
        w.click("workspace-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_ne!(w.find("workspace-submit").disabled(), Some(true));
        w.click("workspace-name", cx);
        w.press("secondary-a", cx);
        w.input("New workspace", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(workspace.read(cx).workspace_editor.is_none());
        assert!(matches!(workspace.read(cx).page, Page::ManageWorkspace));
        workspace.update(cx, |v, cx| {
            v.edit_workspace(WorkspaceAction::Recovery, w, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("restore-workspace-{}", Uuid::from_u128(1)), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        assert!(workspace.read(cx).workspace_editor.is_none());
        assert_eq!(
            workspace.read(cx).navigation.read(cx).current_workspace(),
            Some(Uuid::from_u128(1))
        );
    });
}

#[gpui_kit::test]
fn ownership_preview_hides_names_and_reports_skips(cx: &mut TestAppContext) {
    let (window, visit) = visit_open(
        cx,
        Session::with_snapshot_for_tests(read()),
        UiPresentation::Desktop,
        None,
        Rc::new(Services),
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |v, cx| v.open_users(w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("admin-page-Board ownership", cx);
    })
    .unwrap();
    cx.run_until_parked();
    for picker in ["ownership-current", "ownership-new"] {
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("ownership-preview").disabled(), Some(true));
            w.click(picker, cx);
            w.render_frame(cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_ne!(w.find("ownership-preview").disabled(), Some(true));
        w.click("ownership-preview", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let board = format!("ownership-board-{}", Uuid::from_u128(603));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find(board.clone()).label(),
            Some("Restricted board · 00000000")
        );
        assert_eq!(
            w.find("ownership-add").label(),
            Some("Add owner to 1 board")
        );
        w.click(board.clone(), cx);
        w.render_frame(cx);
        assert_eq!(w.find("ownership-add").disabled(), Some(true));
        w.click(board.clone(), cx);
        w.render_frame(cx);
        w.click("ownership-add", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find(board).is_none());
        assert_eq!(
            w.find("ownership-result").label(),
            Some("0 changed · 1 skipped. Preview again for remaining eligible boards.")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn personal_working_status_and_time_off_keep_accepted_revision(cx: &mut TestAppContext) {
    let (window, visit) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default()))),
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, w, cx| {
        workspace.update(cx, |view, cx| {
            view.open_personal_settings("working-status", w, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("WORKING_FROM_HOME", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let user = workspace.read(cx).settings.personal.user.as_ref().unwrap();
        assert_eq!(user.revision, 1);
        assert_eq!(user.working_status.kind, "WORKING_FROM_HOME");
        w.render_frame(cx);
        w.click("desktop-profile-schedule", cx);
        w.render_frame(cx);
        w.click("personal-add-pto", cx);
        w.render_frame(cx);
        assert!(w.find("personal-date-dialog").visible());
        w.click("personal-start", cx);
        w.input("2026-12-25", cx);
    })
    .unwrap();
    // Let the input's Change event reach its window subscription before
    // checking the other control and the retained edit.
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("personal-start").value(),Some("2026-12-25"));
        let p = &workspace.read(cx).settings.personal;
        assert_eq!(
            p.start_picker
                .as_ref()
                .unwrap()
                .read(cx)
                .date()
                .start()
                .map(|date|date.to_string()).as_deref(),
            Some("2026-12-25")
        );
        assert!(matches!(&p.retained.pending,Some(boardcraft_client::PersonalEdit::AddTimeOff{start_date,..}) if start_date=="2026-12-25"));
        assert_eq!(w.find("dates-apply").disabled(), Some(true));
        w.click("dates-apply", cx);
        w.render_frame(cx);
        let p = &workspace.read(cx).settings.personal;
        assert!(w.find("personal-date-dialog").visible());
        assert!(p.message.is_empty());
        assert!(matches!(
            &p.retained.pending,
            Some(boardcraft_client::PersonalEdit::AddTimeOff {
                expected_revision: 1,
                ..
            })
        ));
        assert!(p.user.as_ref().unwrap().schedule.time_off.is_empty());
        let calendar=p.end_picker.clone().unwrap();
        calendar.update(cx,|_,cx|{
            use gpui_kit::component::date_picker::{DatePickerEvent,DateTime};
            cx.emit(DatePickerEvent::Change(DateTime::Single(Some("2026-12-29T00:00:00".parse().unwrap()))));
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("personal-end").value(),Some("2026-12-29"));
        assert!(matches!(&workspace.read(cx).settings.personal.retained.pending,
            Some(boardcraft_client::PersonalEdit::AddTimeOff{end_date,..}) if end_date=="2026-12-29"));
        w.click("dates-cancel", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        assert!(
            workspace
                .read(cx)
                .settings
                .personal
                .retained
                .pending
                .is_none()
        )
    });
}

#[gpui_kit::test]
fn desktop_working_status_chip_opens_the_existing_working_status_settings(cx: &mut TestAppContext) {
    let (window, visit) = visit_with_services(
        cx,
        Session::with_snapshot_for_tests(read()),
        None,
        Rc::new(AuxiliaryServices::new(Rc::new(AuxiliaryState::default()))),
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("desktop-working-status").label(),
            Some("Working status: In the office")
        );
        w.click("desktop-working-status", cx);
        w.render_frame(cx);
        let view = workspace.read(cx);
        assert!(view.settings_visible());
        assert_eq!(view.settings.section, SettingsSection::WorkingStatus);
        w.click("WORKING_FROM_HOME", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("desktop-working-status").label(),
            Some("Working status: Working from home")
        );
    })
    .unwrap();
    cx.simulate_window_resize(window, size(px(700.), px(720.)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("desktop-working-status").is_none());
    })
    .unwrap();
}
