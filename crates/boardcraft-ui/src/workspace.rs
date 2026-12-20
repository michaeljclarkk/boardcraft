//! The signed-in application. Every host mounts this same retained view.
use crate::{
    ActivityContent, BoardHeader, InboxContent, InboxEvent, InboxSwipe, NotificationAction,
    NotificationFilter, UiPresentation,
    board_chrome::BoardViewRow,
    global_search::{GlobalSearch, GlobalSearchEvent, MobileSearchCommand},
    groups::{
        AccessLost, OpenActivity, OpenBoard, OpenItem, OpenItemImport, OpenLinkedItem,
        OpenLinkedItemExternally, OpenUpdates, OpenView, Table, TableHome,
    },
    home::{self, HomeAction, HomeContent},
    item::{ItemScreen, ItemScreenEvent},
    my_work::{MyWork, MyWorkEvent},
    navigation::{Navigation, NavigationEvent, WorkspaceAction},
    quick_search::{QuickSearch, QuickSearchEvent},
    session::{self, Session},
    settings::{
        NotificationDraft, NotificationsPage, ProfileTitleEvent, ProfileTitleRequest, Settings,
        SettingsContent, SettingsEvent, SettingsSection, profile_title_input,
        profile_title_input_event,
    },
    tab_bar::{ShellTab, ShellTabBar},
};
use boardcraft_client::{
    BoardIntegration, BoardLogPage, BoardLogQuery, BoardRecord, BoardSummary, ChangeBoardState,
    ChangeEvent, ChangeKind, CopyBoardStructure, CreateBoard, CreateMyWorkItem, CreatedMyWorkItem,
    DirectoryUser, EditError, GlobalSearchInput, GlobalSearchPage, GlobalSearchResult, HomeData,
    HomeDestination, MoveBoard, MyWorkData, MyWorkGroup, MyWorkInput, MyWorkPreferences,
    NotificationInbox, NotificationSettings, PersonalProfile, QuickSearchKind, QuickSearchPage,
    QuickSearchRow, RenameBoard, SaveBoardIntegration, SaveMyWorkPreferences,
    SaveNotificationSettings, SaveProfileTitle, SaveStatusDefaults, SavedGlobalSearch, SearchHome,
    SearchMode, SearchResultKind, SearchScopeChoicePage, ServerAddress, SetBoardAccess,
    SetBoardFolder, SetBoardTemplate, ThemePalette, ThemeState, WorkspaceDetails,
};
use gpui_kit::{
    App, AppContext, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, Role, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, TestSupportExt, Window,
    base::{Disableable, ElementExt},
    component::{
        ActiveTheme, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        label::Label,
        menu::{DropdownMenu, PopupMenuItem},
    },
    div,
    prelude::FluentBuilder,
    px, rems,
};
use std::{future::Future, pin::Pin, rc::Rc};
use uuid::Uuid;

mod api_keys;
mod board_organization;
mod chats;
pub(crate) mod desktop;
pub(crate) mod directory;
mod item_import;
mod mobile_browse;
mod new_board;
mod personal;
mod sharing;
#[cfg(all(test, not(target_family = "wasm")))]
mod tests;
mod workspace_editor;

pub type WorkspaceFuture<T> = Pin<Box<dyn Future<Output = Result<T, EditError>>>>;

/// The board and the saved view the shared UI is showing.
///
/// The view is part of the destination, not table-only state: the browser
/// route, the Windows window and the Android activity all carry the same value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoardDestination {
    pub board_id: Uuid,
    pub view_id: Option<Uuid>,
}

impl BoardDestination {
    pub fn board(board_id: Uuid) -> Self {
        Self {
            board_id,
            view_id: None,
        }
    }

    pub fn view(board_id: Uuid, view_id: Option<Uuid>) -> Self {
        Self { board_id, view_id }
    }

    /// Browser path for this board and optional view under the web client root.
    pub fn web_path(self) -> String {
        match self.view_id {
            Some(view) => format!("/web/boards/{}/views/{view}", self.board_id),
            None => format!("/web/boards/{}", self.board_id),
        }
    }

    /// Parse the browser route; malformed view segments are rejected rather than
    /// falling back to the board-only route.
    pub fn parse_web_path(path: &str) -> Option<Self> {
        let mut parts = path.strip_prefix("/web/boards/")?.split('/');
        let board = Uuid::parse_str(parts.next()?).ok()?;
        if board.is_nil() {
            return None;
        }
        let view = match (parts.next(), parts.next(), parts.next()) {
            (None, None, None) => None,
            (Some("views"), Some(view), None) => {
                let view = Uuid::parse_str(view).ok()?;
                if view.is_nil() {
                    return None;
                }
                Some(view)
            }
            _ => return None,
        };
        Some(Self {
            board_id: board,
            view_id: view,
        })
    }
}

/// Host I/O only. Navigation, drafts, state transitions and rendering stay here.
pub trait WorkspaceTransport {
    fn has_secondary_windows(&self) -> bool {
        true
    }
    fn workspace_chats(
        &self,
        _: i32,
        _: i32,
        _: String,
    ) -> WorkspaceFuture<boardcraft_client::WorkspaceChatPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn workspace_chat(
        &self,
        _: Uuid,
        _: Option<i32>,
        _: i32,
    ) -> WorkspaceFuture<boardcraft_client::WorkspaceChatDetail> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn send_workspace_chat_message(
        &self,
        _: Uuid,
        _: Uuid,
        _: String,
    ) -> WorkspaceFuture<boardcraft_client::WorkspaceChatMessage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn delete_workspace_chat_message(
        &self,
        _: Uuid,
        _: Uuid,
    ) -> WorkspaceFuture<boardcraft_client::WorkspaceChatMessage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn list_boards(&self) -> WorkspaceFuture<Vec<BoardRecord>>;
    fn create_board(&self, _: CreateBoard) -> WorkspaceFuture<BoardSummary> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn workspace_details(&self, _: Uuid) -> WorkspaceFuture<WorkspaceDetails> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn home(&self, appearance: &str) -> WorkspaceFuture<HomeData> {
        let _ = appearance;
        Box::pin(async { Err(EditError::Transport) })
    }
    fn my_work(&self, _: MyWorkInput) -> WorkspaceFuture<MyWorkData> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_my_work_preferences(
        &self,
        _: SaveMyWorkPreferences,
    ) -> WorkspaceFuture<MyWorkPreferences> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn my_work_create_groups(&self, _: Uuid) -> WorkspaceFuture<Vec<MyWorkGroup>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn create_my_work_item(&self, _: CreateMyWorkItem) -> WorkspaceFuture<CreatedMyWorkItem> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn my_work_link(&self) -> String {
        String::new()
    }
    fn quick_search(&self, _: String, _: usize) -> WorkspaceFuture<QuickSearchPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn global_search(&self, _: GlobalSearchInput) -> WorkspaceFuture<GlobalSearchPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn export_global_search(&self, _: GlobalSearchInput) -> WorkspaceFuture<Vec<u8>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn search_home(&self) -> WorkspaceFuture<SearchHome> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_global_search(
        &self,
        _: Uuid,
        _: String,
        _: GlobalSearchInput,
    ) -> WorkspaceFuture<SavedGlobalSearch> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn delete_global_search(&self, _: Uuid) -> WorkspaceFuture<()> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn remember_global_search(&self, _: GlobalSearchInput) -> WorkspaceFuture<()> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn clear_recent_searches(&self) -> WorkspaceFuture<()> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn set_quick_search_for_toolbar(&self, _: bool) -> WorkspaceFuture<()> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn search_suggestions(&self, _: String) -> WorkspaceFuture<Vec<String>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn search_workspace_choices(
        &self,
        _: String,
        _: usize,
    ) -> WorkspaceFuture<SearchScopeChoicePage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn record_quick_search_visit(
        &self,
        _: QuickSearchKind,
        _: Uuid,
        _: String,
    ) -> WorkspaceFuture<()> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn set_board_favorite(&self, _: Uuid, _: bool) -> WorkspaceFuture<()> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn board_record(&self, _: Uuid) -> WorkspaceFuture<BoardRecord> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn integrations(&self, _: Uuid) -> WorkspaceFuture<Vec<BoardIntegration>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_integration(
        &self,
        _: Uuid,
        _: SaveBoardIntegration,
    ) -> WorkspaceFuture<BoardIntegration> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn rename_board(&self, _: Uuid, _: RenameBoard) -> WorkspaceFuture<BoardRecord> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn change_board_state(&self, _: Uuid, _: ChangeBoardState) -> WorkspaceFuture<BoardRecord> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn set_board_folder(&self, _: Uuid, _: SetBoardFolder) -> WorkspaceFuture<BoardRecord> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn move_board(&self, _: Uuid, _: MoveBoard) -> WorkspaceFuture<BoardRecord> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn set_board_template(&self, _: Uuid, _: SetBoardTemplate) -> WorkspaceFuture<BoardRecord> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn set_board_access(&self, _: Uuid, _: SetBoardAccess) -> WorkspaceFuture<BoardRecord> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn copy_board_structure(&self, _: Uuid, _: CopyBoardStructure) -> WorkspaceFuture<BoardRecord> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn archived_boards(&self, _: Uuid) -> WorkspaceFuture<Vec<BoardRecord>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn record_board_visit(&self, _: Uuid) -> WorkspaceFuture<()> {
        Box::pin(async { Ok(()) })
    }
    /// The server this session is connected to, for the App Settings connection
    /// card. Empty means the shell did not report one.
    fn server_label(&self) -> String {
        String::new()
    }
    /// Whether this host can switch to another Boardcraft server. The native
    /// desktop shell owns one connection per window and handles ChangeServer;
    /// the browser is bound to the origin that served the page.
    fn can_change_server(&self) -> bool {
        false
    }
    fn theme(&self, _: &str, _: &str) -> WorkspaceFuture<ThemeState> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn set_theme_preference(&self, _: &str, _: &str, _: &str) -> WorkspaceFuture<ThemeState> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn request_device_notification_permission(&self) {}
    fn browser_notification_permission(&self) -> &'static str {
        "unavailable"
    }
    fn request_browser_notification_permission(&self) -> WorkspaceFuture<String> {
        Box::pin(async { Ok("unavailable".into()) })
    }
    fn personal_settings(
        &self,
        _: Option<boardcraft_client::PersonalEdit>,
    ) -> WorkspaceFuture<boardcraft_client::PersonalSettings> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn personal_profile(&self) -> WorkspaceFuture<PersonalProfile> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_profile_title(&self, _: SaveProfileTitle) -> WorkspaceFuture<PersonalProfile> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn notification_settings(&self) -> WorkspaceFuture<NotificationSettings> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_notification_settings(
        &self,
        _: SaveNotificationSettings,
    ) -> WorkspaceFuture<NotificationSettings> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn notifications(&self) -> WorkspaceFuture<NotificationInbox>;
    fn notifications_before(&self, _: Option<Uuid>) -> WorkspaceFuture<NotificationInbox> {
        self.notifications()
    }
    fn read_notification_batch(&self, _: Vec<Uuid>, _: Option<String>) -> WorkspaceFuture<String> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn connected_alert(&self, _: &boardcraft_client::InboxNotification) {}
    fn notification_action(&self, action: NotificationAction) -> WorkspaceFuture<()>;
    fn mark_seen(&self, ids: Vec<Uuid>) -> WorkspaceFuture<()>;
    fn board_log(&self, _: Uuid, _: BoardLogQuery) -> WorkspaceFuture<BoardLogPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn undo_board_log(&self, _: Uuid, _: Uuid) -> WorkspaceFuture<()> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn export_board_log(&self, _: Uuid, _: BoardLogQuery, _: &mut App) -> WorkspaceFuture<String> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn people(&self, query: String) -> WorkspaceFuture<Vec<DirectoryUser>>;
    fn directory(
        &self,
        _: boardcraft_client::teams::DirectoryRequest,
    ) -> WorkspaceFuture<boardcraft_client::teams::DirectoryPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn board_link(&self, board: Uuid) -> String;
    fn search_link(&self, input: &GlobalSearchInput) -> String {
        let path = boardcraft_client::search_path(input);
        let home = self.my_work_link();
        let origin = home
            .strip_suffix(boardcraft_client::MY_WORK_WEB_PATH)
            .unwrap_or("");
        format!("{origin}{path}")
    }
    fn parse_board_link(&self, text: &str) -> Option<Uuid> {
        let id = Uuid::parse_str(text.rsplit_once('/')?.1).ok()?;
        (!id.is_nil() && text == self.board_link(id)).then_some(id)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemPanelTab {
    #[default]
    Updates,
    Files,
    Activity,
    Scheduled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemPanelFocus {
    pub post_id: Option<Uuid>,
    pub tab: Option<ItemPanelTab>,
}

#[derive(Clone, Debug)]
pub enum WorkspaceEvent {
    PersonalSettingsChanged(Option<String>),
    TeamsChanged(Option<Option<Uuid>>),
    UsersChanged(bool),
    SessionsChanged(bool),
    PermissionsChanged(bool),
    OwnershipChanged(bool),
    ApiKeysChanged(bool),
    WorkspaceOpened(Uuid),
    BoardChanged(Option<BoardDestination>),
    SearchClosed(Option<BoardDestination>),
    LinkedItemChanged {
        destination: BoardDestination,
        item: Option<Uuid>,
        focus: ItemPanelFocus,
    },
    MyWorkOpened,
    NotificationsOpened(bool),
    ChatsOpened(Option<Uuid>),
    LogOut,
    SessionRejected,
    OpenWindow(BoardDestination),
    /// The desktop top-bar connection entry accepted a new Boardcraft origin.
    /// A native shell reconnects its transport and session to that server.
    ChangeServer(ServerAddress),
}

/// The Windows title-bar menu commands. The shared application
/// decides what each command means for the native screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopMenuAction {
    Back,
    Forward,
    Refresh,
    Home,
    Workspaces,
    Search,
    CopyLink,
    ConnectionSettings,
}

enum Page {
    Loading,
    List,
    Board,
    Home,
    QuickSearch,
    MobileBrowse,
    Inbox,
    Activity,
    Item,
    AppSettings,
    ManageWorkspace,
    WorkspaceDirectory,
    MyWork,
    Chats,
    Failed,
}

/// Require the typed result and its attachment address to describe the same record.
pub(crate) fn search_file_target(
    result: &GlobalSearchResult,
) -> Option<(Uuid, Option<Uuid>, Uuid, Uuid)> {
    let (board, item, file) = (result.board_id?, result.item_id?, result.file_id?);
    let column = if result.href == format!("/navigation/item-files/{board}/{item}/{file}") {
        None
    } else {
        Some(
            result
                .href
                .strip_prefix(&format!("/navigation/files/{board}/"))?
                .strip_suffix(&format!("/{item}/{file}"))?
                .parse()
                .ok()?,
        )
    };
    Some((board, column, item, file))
}

enum PendingItem {
    Row(Uuid),
    Archive(Uuid),
    Linked {
        item: Uuid,
        title: String,
        focus: ItemPanelFocus,
    },
}

struct ProfileTitleStorage {
    key: String,
    saved: Option<String>,
    loading: bool,
    writing: bool,
}

// The phone's item Search overlays the existing item; Back reveals that same
// retained rich pane and its drafts, even after visiting a search result.
struct ItemSearchOrigin {
    destination: Option<BoardDestination>,
    table: Option<Entity<Table>>,
    screen: Entity<ItemScreen>,
    events: Vec<Subscription>,
    return_to_my_work: bool,
    return_to_inbox: Option<(Uuid, Uuid)>,
}

pub struct Workspace {
    #[cfg(windows)]
    board_bounds: Rc<std::cell::Cell<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>,
    session: Session,
    services: Rc<dyn WorkspaceTransport>,
    presentation: UiPresentation,
    navigation: Entity<Navigation>,
    boards: Vec<BoardRecord>,
    destination: Option<BoardDestination>,
    table: Option<Entity<Table>>,
    item_import: Option<item_import::ItemImportDialog>,
    new_board: Option<Entity<new_board::NewBoardDialog>>,
    board_organization: Option<Entity<board_organization::BoardOrganizationDialog>>,
    board_name: Option<Entity<board_organization::BoardNameDialog>>,
    board_state: Option<Entity<board_organization::BoardStateConfirm>>,
    board_recovery: Option<Entity<board_organization::BoardRecoveryDialog>>,
    board_integrations: Option<Entity<board_organization::BoardIntegrationsDialog>>,
    page: Page,
    message: String,
    pending: bool,
    write_pending: bool,
    pending_item: Option<PendingItem>,
    pending_board_import: Option<Uuid>,
    pending_board_import_wait: u8,
    linked_item_open: bool,
    generation: u64,
    focus: FocusHandle,
    share: bool,
    inbox: Option<NotificationInbox>,
    inbox_sync: Option<Task<()>>,
    inbox_thread: Option<(Uuid, Entity<ItemScreen>)>,
    alert_candidates: Vec<Uuid>,
    inbox_unread_only: bool,
    dont_miss: bool,
    dont_miss_undo: Option<(Vec<Uuid>, String)>,
    inbox_filter: NotificationFilter,
    inbox_search: Entity<InputState>,
    inbox_search_open: bool,
    inbox_swipe: Rc<std::cell::RefCell<InboxSwipe>>,
    return_to_inbox: Option<(Uuid, Uuid)>,
    chats: chats::Chats,
    my_work: Entity<MyWork>,
    my_work_opened: bool,
    return_to_my_work: bool,
    home: Option<HomeData>,
    home_loading: bool,
    home_progress: bool,
    home_message: String,
    home_failed_favorite: Option<(Uuid, bool)>,
    home_saving_favorite: bool,
    home_scroll: gpui_kit::ScrollHandle,
    quick_search: Option<Entity<QuickSearch>>,
    quick_search_return: bool,
    item_search_origin: Option<ItemSearchOrigin>,
    global_search: Entity<GlobalSearch>,
    global_search_open: bool,
    global_search_return: bool,
    global_search_origin: Option<BoardDestination>,
    search_document_request: Option<Task<()>>,
    mobile_browse: Option<mobile_browse::MobileBrowse>,
    safe_top: gpui_kit::Pixels,
    safe_bottom: gpui_kit::Pixels,
    keyboard_occlusion: gpui_kit::Pixels,
    directory: Option<Entity<directory::Directory>>,
    api_keys: Option<Entity<api_keys::Keys>>,
    sharing: Option<Entity<sharing::Sharing>>,
    workspace_editor: Option<Entity<workspace_editor::Editor>>,
    settings: Settings,
    settings_email: Entity<InputState>,
    settings_title: Entity<InputState>,
    settings_title_storage: Option<ProfileTitleStorage>,
    personal_storage: Option<ProfileTitleStorage>,
    settings_generation: u64,
    settings_focus: FocusHandle,
    settings_scroll: gpui_kit::ScrollHandle,
    desktop: desktop::Desktop,
    activity_query: Entity<InputState>,
    activity: ActivityContent,
    board_viewers: Vec<(String, String)>,
    viewer_overflow: String,
    viewer_request: Option<Task<()>>,
    activity_target: Option<(Uuid, Option<Uuid>, String)>,
    item_screen: Option<Entity<ItemScreen>>,
    item_events: Vec<Subscription>,
    auxiliary_scroll: gpui_kit::ScrollHandle,
    requests: Vec<Task<()>>,
    _workspace_events: Vec<Subscription>,
    events: Vec<Subscription>,
}
impl EventEmitter<WorkspaceEvent> for Workspace {}

impl Workspace {
    pub fn new(
        session: Session,
        services: Rc<dyn WorkspaceTransport>,
        presentation: UiPresentation,
        destination: Option<BoardDestination>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let navigation = cx.new(|cx| Navigation::new(window, cx));
        let events = cx.subscribe_in(&navigation, window, |view, _, event, w, cx| match event {
            NavigationEvent::Workspace(action) => view.edit_workspace(*action, w, cx),
            NavigationEvent::Open(board) => {
                view.navigate((*board).map(BoardDestination::board), w, cx)
            }
            NavigationEvent::NewBoard(workspace) => view.open_new_board(*workspace, w, cx),
            NavigationEvent::ImportData(workspace) => {
                view.open_new_board_for_import(*workspace, w, cx)
            }
            NavigationEvent::Refresh => view.refresh(w, cx),
            NavigationEvent::Manage(workspace) => view.manage_workspace(*workspace, w, cx),
            NavigationEvent::BrowseWorkspaces => view.browse_workspaces(w, cx),
            NavigationEvent::Chats => view.open_workspace_chats(None, w, cx),
            NavigationEvent::MyWork => view.open_my_work(w, cx),
            NavigationEvent::BoardAction { board, action } => {
                view.board_row_action(*board, *action, w, cx)
            }
            NavigationEvent::ArchivedBoards => view.open_board_recovery(w, cx),
        });
        let activity_query =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search / Filter Board"));
        let inbox_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if presentation.is_touch() {
                "Search"
            } else {
                "Search loaded notifications by people, boards, and more…"
            })
        });
        let search = cx.subscribe_in(&activity_query, window, |view, _, event, w, cx| {
            if matches!(event, InputEvent::Change) && matches!(view.page, Page::Activity) {
                view.activity.debounce = Some(cx.spawn_in(w, async move |owner, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(250))
                        .await;
                    _ = owner.update_in(cx, |v, w, cx| {
                        let term = v.activity_query.read(cx).value().trim().to_string();
                        if matches!(v.page, Page::Activity) && term != v.activity.query.search {
                            v.activity.query.search = term;
                            v.load_activity(crate::activity::Read::Reset, w, cx);
                        }
                    });
                }));
            }
        });
        let inbox_search = cx.subscribe(&inbox_search_input, |view, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                view.inbox_swipe.borrow_mut().collapse();
                cx.notify();
            }
        });
        let settings_email_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Email address"));
        let settings_email = cx.subscribe(&settings_email_input, |view, _, event, cx| {
            if matches!(event, InputEvent::Change)
                && view.settings_visible()
                && view.settings.section == SettingsSection::Notifications
            {
                view.settings.draft.email = view.settings_email.read(cx).value().to_string();
                view.retain_channels(cx);
                cx.notify();
            }
        });
        let settings_title_input = cx.new(|cx| profile_title_input(window, cx));
        let settings_title = cx.subscribe_in(
            &settings_title_input,
            window,
            |view, input, event, w, cx| {
                if view.settings_visible()
                    && view.settings.section == SettingsSection::Profile
                    && let Some(event) = profile_title_input_event(input, event, cx)
                {
                    view.settings_event(&event, w, cx);
                }
            },
        );
        let quick_search = presentation
            .is_touch()
            .then(|| cx.new(|cx| QuickSearch::new(window, cx)));
        let search_events = quick_search.as_ref().map(|search| {
            cx.subscribe_in(
                search,
                window,
                |view, _, event: &QuickSearchEvent, w, cx| match event {
                    QuickSearchEvent::Back => {
                        view.back(w, cx);
                    }
                    QuickSearchEvent::Open(row) => view.open_search_result(row, w, cx),
                    QuickSearchEvent::Everything(query) => {
                        view.open_global_search(SearchMode::Classic, Some(query.clone()), w, cx)
                    }
                    QuickSearchEvent::SessionRejected => cx.emit(WorkspaceEvent::SessionRejected),
                },
            )
        });
        let global_search = cx.new(|cx| {
            GlobalSearch::new(
                session.clone(),
                services.clone(),
                presentation.is_touch(),
                window,
                cx,
            )
        });
        let global_search_events = cx.subscribe_in(
            &global_search,
            window,
            |view, _, event, w, cx| match event {
                GlobalSearchEvent::Export(input) => {
                    let search = view.global_search.clone();
                    let ticket = search.read(cx).export_ticket();
                    let work = view.services.export_global_search(input.clone());
                    let binding = view.session.clone();
                    cx.spawn(async move |owner, cx| {
                        let outcome = match work.await {
                            Ok(bytes) => {
                                let Ok(Some(save)) = owner.update(cx, |_, cx| {
                                    (search.read(cx).export_ticket() == ticket).then(|| {
                                        binding.save_download(cx, session::FileDownload::new(
                                            "Boardcraft-search.xlsx".into(),
                                            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
                                            bytes,
                                        ))
                                    })
                                }) else { return };
                                save.await
                            }
                            Err(EditError::SessionRejected) => {
                                _ = owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                                return;
                            }
                            Err(_) => Err("Could not export search results. Narrow the search and try again.".into()),
                        };
                        _ = owner.update(cx, |_, cx| search.update(cx, |search, cx| {
                            if search.export_ticket() == ticket {
                                search.finish_export(outcome, cx);
                            }
                        }));
                    }).detach();
                }
                GlobalSearchEvent::Close => view.dismiss_search_address(w, cx),
                GlobalSearchEvent::Open(result) => view.open_global_search_result(result, w, cx),
                GlobalSearchEvent::SessionRejected => cx.emit(WorkspaceEvent::SessionRejected),
                GlobalSearchEvent::MobileCommand(command) => {
                    view.close_global_search(w, cx);
                    if let Some(search) = &view.quick_search {
                        search.update(cx, |search, cx| search.deactivate(w, cx));
                    }
                    match command {
                        MobileSearchCommand::Home => view.open_home(cx),
                        MobileSearchCommand::Workspaces => view.open_mobile_browse(
                            mobile_browse::Section::Workspaces,
                            mobile_browse::Origin::Home,
                            false,
                            w,
                            cx,
                        ),
                        MobileSearchCommand::Settings => view.open_settings(w, cx),
                    }
                }
            },
        );
        let my_work = cx.new(|cx| {
            let mut work = MyWork::new(services.clone(), presentation, window, cx);
            work.set_user_presentation(session.user_presentation(), cx);
            work
        });
        let my_work_events =
            cx.subscribe_in(&my_work, window, |view, _, event, w, cx| match event {
                MyWorkEvent::OpenItem { board_id, item_id } => {
                    view.open_my_work_item(*board_id, *item_id, None, w, cx);
                }
                MyWorkEvent::OpenColumn {
                    board_id,
                    item_id,
                    column_id,
                } => {
                    view.open_my_work_item(
                        *board_id,
                        *item_id,
                        Uuid::parse_str(column_id).ok(),
                        w,
                        cx,
                    );
                }
                MyWorkEvent::Share => view.share_my_work(w, cx),
                MyWorkEvent::OverlayChanged => cx.notify(),
            });
        let mut view = Self {
            session,
            services,
            presentation,
            navigation,
            boards: Vec::new(),
            destination,
            #[cfg(windows)]
            board_bounds: Rc::default(),
            table: None,
            item_import: None,
            new_board: None,
            board_organization: None,
            board_name: None,
            board_state: None,
            board_recovery: None,
            board_integrations: None,
            chats: chats::Chats::new(window, cx),
            page: Page::Loading,
            message: String::new(),
            pending: false,
            write_pending: false,
            pending_item: None,
            pending_board_import: None,
            pending_board_import_wait: 0,
            linked_item_open: false,
            generation: 0,
            focus: cx.focus_handle(),
            share: false,
            inbox: None,
            inbox_sync: None,
            inbox_thread: None,
            alert_candidates: Vec::new(),
            inbox_unread_only: false,
            dont_miss: false,
            dont_miss_undo: None,
            inbox_filter: NotificationFilter::All,
            inbox_search: inbox_search_input,
            inbox_search_open: false,
            inbox_swipe: Rc::new(std::cell::RefCell::new(InboxSwipe::default())),
            return_to_inbox: None,
            my_work,
            my_work_opened: false,
            return_to_my_work: false,
            home: None,
            home_loading: false,
            home_progress: false,
            home_message: String::new(),
            home_failed_favorite: None,
            home_saving_favorite: false,
            home_scroll: gpui_kit::ScrollHandle::new(),
            quick_search,
            quick_search_return: false,
            item_search_origin: None,
            global_search,
            global_search_open: false,
            global_search_return: false,
            global_search_origin: None,
            search_document_request: None,
            mobile_browse: None,
            safe_top: px(0.),
            safe_bottom: px(0.),
            keyboard_occlusion: px(0.),
            directory: None,
            api_keys: None,
            sharing: None,
            workspace_editor: None,
            settings: Settings::default(),
            settings_email: settings_email_input,
            settings_title: settings_title_input,
            settings_title_storage: None,
            personal_storage: None,
            settings_generation: 0,
            settings_focus: cx.focus_handle(),
            settings_scroll: gpui_kit::ScrollHandle::new(),
            desktop: desktop::Desktop::new(presentation, window, cx),
            activity_query,
            activity: ActivityContent::default(),
            board_viewers: Vec::new(),
            viewer_overflow: String::new(),
            viewer_request: None,
            activity_target: None,
            item_screen: None,
            item_events: Vec::new(),
            auxiliary_scroll: gpui_kit::ScrollHandle::new(),
            requests: Vec::new(),
            _workspace_events: [
                Some(cx.observe_window_activation(window, |v, w, cx| {
                    if w.is_window_active() && (v.settings_visible() || v.desktop.account_open) {
                        v.load_settings(cx);
                    }
                })),
                Some(events),
                Some(search),
                Some(inbox_search),
                Some(settings_email),
                Some(settings_title),
                search_events,
                Some(global_search_events),
                Some(my_work_events),
            ]
            .into_iter()
            .flatten()
            .collect(),
            events: Vec::new(),
        }; // Replacing SignIn must release its retained password field's focus.
        view.focus.focus(window, cx);
        view.load_workspace_theme(cx);
        if !presentation.is_touch() || destination.is_some() {
            view.load_workspace_catalogue(cx);
        }
        if !presentation.is_touch() {
            view.global_search
                .update(cx, |search, cx| search.prepare_toolbar(cx));
        }
        view.navigate(destination, window, cx);
        view.sync_inbox(None, window, cx);
        // The account badge and mobile Home are visible before Settings is opened.
        let services = view.services.clone();
        let desktop = !view.presentation.is_touch();
        cx.spawn(async move |workspace, cx| {
            let profile = services.personal_profile().await;
            let personal = if desktop {
                services.personal_settings(None).await.ok()
            } else {
                None
            };
            _ = workspace.update(cx, |view, cx| {
                if view.settings_generation == 0 {
                    let mut changed = false;
                    if let Ok(profile) = profile
                        && view.settings.profile.is_none()
                    {
                        view.settings.accept_profile(profile);
                        changed = true;
                    }
                    if let Some(personal) = personal
                        && view.settings.personal.user.is_none()
                    {
                        view.settings.personal.user = Some(Rc::new(personal));
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        view
    }

    fn account_picture(&self, size: f32) -> Option<gpui_kit::Div> {
        let url = self.settings.profile.as_ref()?.avatar_data_url.as_deref()?;
        Some(directory::avatar(Some(url), size))
    }

    pub fn destination(&self) -> Option<BoardDestination> {
        self.destination
    }
    #[cfg(windows)]
    pub fn board_bounds(&self, cx: &App) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        if self.table.as_ref()?.read(cx).visual_view_loading(cx) {
            return None;
        }
        self.board_bounds.get()
    }

    pub fn displayed_board(&self) -> Option<Uuid> {
        if matches!(self.page, Page::Board) {
            self.destination.map(|destination| destination.board_id)
        } else {
            None
        }
    }
    pub fn is_busy(&self, cx: &App) -> bool {
        self.pending
            || (matches!(self.page, Page::Board)
                && self
                    .table
                    .as_ref()
                    .is_some_and(|table| table.read(cx).is_busy(cx)))
    }
    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.pending = busy;
        self.navigation.update(cx, |nav, cx| nav.set_busy(busy, cx));
        if let Some(table) = &self.table {
            table.update(cx, |table, cx| table.set_host_busy(busy, cx));
        }
        cx.notify();
    }
    pub fn set_message(&mut self, message: String, cx: &mut Context<Self>) {
        self.message = message;
        cx.notify();
    }
    /// The phone's status bar / cutout height in logical pixels. The Android
    /// shell reads it from the system; desktop and the browser leave it zero.
    pub fn set_safe_area(&mut self, top: f32, bottom: f32, cx: &mut Context<Self>) {
        self.safe_top = gpui_kit::px(top.max(0.));
        self.safe_bottom = gpui_kit::px(bottom.max(0.));
        if let Some(table) = &self.table {
            table.update(cx, |table, cx| {
                table.set_safe_bottom(self.safe_bottom.max(self.keyboard_occlusion), cx)
            });
        }
        let safe_top = self.safe_top;
        let safe_bottom = self.safe_bottom;
        if let Some(screen) = &self.item_screen {
            screen.update(cx, |screen, cx| {
                screen.set_safe_area(safe_top, safe_bottom, cx)
            });
        }
        if let Some(search) = &self.quick_search {
            search.update(cx, |search, cx| {
                search.set_bottom_inset(px(bottom.max(0.)), cx)
            });
        }
        self.global_search.update(cx, |search, cx| {
            search.set_insets(self.safe_top, self.safe_bottom, cx);
        });
        cx.notify();
    }

    /// Keyboard and system bars both cover the bottom edge of the drawable area.
    pub fn set_keyboard_occlusion(&mut self, bottom: f32, cx: &mut Context<Self>) {
        let bottom = px(if bottom.is_finite() {
            bottom.max(0.)
        } else {
            0.
        });
        if self.keyboard_occlusion == bottom {
            return;
        }
        self.keyboard_occlusion = bottom;
        if let Some(table) = &self.table {
            table.update(cx, |table, cx| {
                table.set_safe_bottom(self.safe_bottom.max(bottom), cx)
            });
        }
        if let Some((_, thread)) = &self.inbox_thread {
            thread.update(cx, |screen, cx| screen.set_keyboard_occlusion(bottom, cx));
        }
        if let Some(screen) = &self.item_screen {
            screen.update(cx, |screen, cx| screen.set_keyboard_occlusion(bottom, cx));
        }
    }
    pub fn receive_change(&mut self, event: ChangeEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.changed(&event, w, cx);
    }

    fn try_pending_board_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending_board_import_wait == 0 {
            return;
        }
        if self
            .table
            .as_ref()
            .is_some_and(|table| table.read(cx).item_import_source().is_some())
        {
            self.pending_board_import_wait = 0;
            self.open_item_import(w, cx);
        } else {
            // The table observes its own column load and notifies this view, so
            // the next render retries without forcing a frame loop.
            self.pending_board_import_wait -= 1;
        }
    }

    #[cfg(test)]
    pub fn show_snapshot(
        &mut self,
        board: Uuid,
        title: String,
        read: boardcraft_client::MainTableRead,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        self.requests.clear();
        self.pending = false;
        self.destination = Some(BoardDestination::board(board));
        self.item_screen = None;
        self.item_events.clear();
        let session = self.session.clone();
        let presentation = self.presentation;
        let table = cx.new(|cx| {
            let mut table = Table::new(
                session,
                board,
                title,
                read,
                gpui_kit::ScrollHandle::new(),
                w,
                cx,
            );
            table.set_presentation(presentation, cx);
            table
        });
        self.attach_table(&table, w, cx);
        self.table = Some(table);
        self.page = Page::Board;
        if self.pending_board_import == Some(board) {
            self.pending_board_import = None;
            self.pending_board_import_wait = 30;
            cx.notify();
        }
        cx.notify();
    }

    fn attach_table(&mut self, table: &Entity<Table>, w: &mut Window, cx: &mut Context<Self>) {
        self.viewer_request = None;
        self.board_viewers.clear();
        self.viewer_overflow.clear();
        if !self.presentation.is_touch()
            && !table.read(cx).is_name_only()
            && let Some(board) = self.destination.map(|d| d.board_id)
        {
            let request = self.services.board_log(
                board,
                BoardLogQuery {
                    tab: "viewers".into(),
                    ..Default::default()
                },
            );
            self.viewer_request = Some(cx.spawn(async move |owner, cx| {
                let Ok(page) = request.await else { return };
                let _ = owner.update(cx, |view, cx| {
                    if view.destination.map(|d| d.board_id) != Some(board) {
                        return;
                    }
                    let extra = page.entries.len().saturating_sub(2);
                    if extra > 0 {
                        view.viewer_overflow = if page.has_more {
                            format!("{extra}+")
                        } else {
                            format!("+{extra}")
                        };
                    }
                    // The viewers tab projects account IDs as event IDs.
                    view.board_viewers = page
                        .entries
                        .into_iter()
                        .take(2)
                        .map(|entry| (entry.id, entry.actor_name))
                        .collect();
                    cx.notify();
                });
            }));
        }
        table.update(cx, |table, cx| {
            table.set_safe_bottom(self.safe_bottom.max(self.keyboard_occlusion), cx)
        });
        self.set_table_selection_boards(table, cx);
        if self.presentation.is_touch() {
            // The phone dock is the board search surface.
            table.update(cx, |table, cx| {
                table.set_search_placeholder("Quick find", w, cx)
            });
        }
        self.events.clear();
        // A cell repaint should not invalidate navigation and the workspace.
        let mut controls = table.read(cx).workspace_controls(cx);
        self.events.push(cx.observe(table, move |view, table, cx| {
            let next = table.read(cx).workspace_controls(cx);
            if next != controls || view.pending_board_import_wait > 0 {
                controls = next;
                cx.notify();
            }
        }));
        self.events.push(
            cx.subscribe_in(table, w, |view, _, event: &AccessLost, w, cx| {
                view.table_access_lost(event.0, w, cx)
            }),
        );
        self.events
            .push(cx.subscribe_in(table, w, |view, _, _: &TableHome, w, cx| {
                if view.presentation.is_touch() {
                    if !view.is_busy(cx) {
                        view.open_home(cx);
                    }
                } else {
                    view.navigate(None, w, cx);
                }
            }));
        self.events.push(cx.subscribe_in(
            table,
            w,
            |view, table, _: &crate::groups::AutomationVisibilityChanged, w, cx| {
                if matches!(view.page, Page::Activity) && table.read(cx).automation_panel.is_none()
                {
                    view.focus.focus(w, cx);
                }
                cx.notify();
            },
        ));
        self.events.push(
            cx.subscribe_in(table, w, |view, _, event: &OpenActivity, w, cx| {
                view.open_activity(event.board, event.item, event.title.clone(), w, cx)
            }),
        );
        self.events.push(
            cx.subscribe_in(table, w, |view, _, event: &OpenBoard, w, cx| {
                view.navigate(Some(BoardDestination::board(event.0)), w, cx)
            }),
        );
        self.events.push(
            cx.subscribe_in(table, w, |view, _, event: &OpenItem, w, cx| {
                view.open_item(event.board, event.item, event.title.clone(), w, cx)
            }),
        );
        self.events.push(
            cx.subscribe_in(table, w, |view, _, event: &OpenUpdates, window, cx| {
                if view.presentation.is_touch() {
                    view.open_item(event.board, event.item, event.title.clone(), window, cx);
                } else {
                    view.open_linked_item(event.board, event.item, event.title.clone(), window, cx);
                }
                if let Some(screen) = &view.item_screen {
                    screen.update(cx, |screen, cx| screen.show_updates(window, cx));
                }
            }),
        );
        self.events.push(
            cx.subscribe_in(table, w, |view, _, event: &OpenLinkedItem, w, cx| {
                view.open_linked_item(event.board, event.item, event.title.clone(), w, cx);
            }),
        );
        self.events.push(
            cx.subscribe(table, |view, _, event: &OpenLinkedItemExternally, cx| {
                let url = format!(
                    "{}/pulses/{}",
                    view.services.board_link(event.board),
                    event.item
                );
                view.session
                    .open_external_url(&url, session::ExternalUrlTarget::NewWindow, cx);
            }),
        );
        self.events.push(
            cx.subscribe_in(table, w, |view, _, event: &OpenView, w, cx| {
                let Some(destination) = view.destination else {
                    return;
                };
                view.navigate(
                    Some(BoardDestination::view(destination.board_id, Some(event.0))),
                    w,
                    cx,
                );
            }),
        );
        self.events.push(
            cx.subscribe_in(table, w, |view, _, _: &OpenItemImport, w, cx| {
                view.open_item_import(w, cx);
            }),
        );
    }

    /// Open the touch item destination without replacing the accepted table.
    fn open_item(
        &mut self,
        board: Uuid,
        item: Uuid,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.presentation.is_touch() || !matches!(self.page, Page::Board | Page::MyWork) {
            return;
        }
        self.page = Page::Item;
        self.mount_item_screen(board, item, title, window, cx);
    }

    fn open_linked_item(
        &mut self,
        board: Uuid,
        item: Uuid,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let destination = self
            .destination
            .filter(|destination| destination.board_id == board)
            .unwrap_or_else(|| BoardDestination::board(board));
        self.navigate_linked_item(
            destination,
            item,
            title,
            ItemPanelFocus::default(),
            window,
            cx,
        );
    }

    pub fn open_board_item_target(
        &mut self,
        destination: BoardDestination,
        item: Uuid,
        focus: ItemPanelFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.destination == Some(destination)
            && let Some(screen) = &self.item_screen
            && screen.read(cx).item_id() == item
        {
            screen.update(cx, |screen, cx| screen.open_target(focus, window, cx));
            return;
        }
        self.navigate_linked_item(destination, item, String::new(), focus, window, cx);
    }

    fn navigate_linked_item(
        &mut self,
        destination: BoardDestination,
        item: Uuid,
        title: String,
        focus: ItemPanelFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.page, Page::Board) && self.destination == Some(destination) {
            self.return_to_my_work = false;
            self.global_search_return = false;
            self.show_linked_item(destination, item, title, focus, window, cx);
        } else if matches!(self.page, Page::Loading) && self.destination == Some(destination) {
            self.pending_item = Some(PendingItem::Linked { item, title, focus });
        } else {
            if matches!(self.pending_item, Some(PendingItem::Linked { .. })) {
                self.pending = false;
            }
            if self.is_busy(cx) {
                return;
            }
            self.return_to_my_work = false;
            self.global_search_return = false;
            self.navigate_to_target(
                Some(destination),
                Some(PendingItem::Linked { item, title, focus }),
                window,
                cx,
            );
        }
    }

    fn show_linked_item(
        &mut self,
        destination: BoardDestination,
        item: Uuid,
        title: String,
        focus: ItemPanelFocus,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let board = destination.board_id;
        if self.presentation.is_touch() {
            self.open_item(board, item, title, w, cx);
        } else {
            self.mount_item_screen(board, item, title, w, cx);
            if let Some(screen) = &self.item_screen {
                screen.update(cx, |screen, cx| {
                    screen.set_desktop_close_label("Close item", cx)
                });
            }
        }
        self.linked_item_open = true;
        if let Some(screen) = &self.item_screen {
            screen.update(cx, |screen, cx| screen.open_target(focus, w, cx));
        }
        cx.emit(WorkspaceEvent::LinkedItemChanged {
            destination,
            item: Some(item),
            focus,
        });
    }

    fn close_linked_item(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.linked_item_open || self.item_screen.is_none() {
            return false;
        }
        self.linked_item_open = false;
        self.item_screen = None;
        self.item_events.clear();
        self.page = Page::Board;
        if let Some(destination) = self.destination {
            cx.emit(WorkspaceEvent::LinkedItemChanged {
                destination,
                item: None,
                focus: ItemPanelFocus::default(),
            });
        }
        cx.notify();
        true
    }

    fn mount_item_screen(
        &mut self,
        board: Uuid,
        item: Uuid,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.linked_item_open = false;
        self.message.clear();
        let workspace = self.workspace_name(board);
        let session = self.session.clone();
        let safe_top = self.safe_top;
        let safe_bottom = self.safe_bottom;
        let desktop = !self.presentation.is_touch();
        let keyboard_occlusion = self.keyboard_occlusion;
        let screen = cx.new(|cx| {
            let mut screen = ItemScreen::new(session, board, item, title, safe_top, window, cx);
            screen.set_safe_area(safe_top, safe_bottom, cx);
            screen.set_keyboard_occlusion(keyboard_occlusion, cx);
            screen.set_workspace(workspace, cx);
            if desktop {
                screen.use_desktop_drawer(cx);
            }
            screen
        });
        self.item_events.clear();
        self.item_events.push(cx.subscribe_in(
            &screen,
            window,
            |view, _, event: &ItemScreenEvent, window, cx| match event {
                ItemScreenEvent::PaneResized => cx.notify(),
                ItemScreenEvent::OpenSearch => view.open_item_search(window, cx),
                ItemScreenEvent::LocationChanged(focus) => {
                    if let Some(destination) = view.destination
                        && let Some(screen) = &view.item_screen
                    {
                        cx.emit(WorkspaceEvent::LinkedItemChanged {
                            destination,
                            item: Some(screen.read(cx).item_id()),
                            focus: *focus,
                        });
                    }
                }
                ItemScreenEvent::Close | ItemScreenEvent::ClosePane => {
                    if (matches!(view.page, Page::Item)
                        || (view.linked_item_open
                            || view.return_to_my_work
                            || view.global_search_return)
                            && matches!(view.page, Page::Board))
                        && (!matches!(event, ItemScreenEvent::ClosePane)
                            || view.item_screen.as_ref().is_none_or(|screen| {
                                screen
                                    .update(cx, |screen, cx| screen.prepare_close_pane(window, cx))
                            }))
                    {
                        view.back(window, cx);
                    }
                }
                ItemScreenEvent::CellSaved { board, cell } => {
                    if let Some(table) = &view.table {
                        table.update(cx, |table, cx| {
                            table.accept_item_cell(*board, cell.clone(), window, cx)
                        });
                    }
                }
            },
        ));
        self.item_screen = Some(screen);
        cx.notify();
    }

    fn workspace_name(&self, board: Uuid) -> Option<String> {
        let workspace_id = self
            .boards
            .iter()
            .find(|summary| summary.id == board)?
            .workspace_id;
        self.workspace_catalogue_name(workspace_id)
            .map(str::to_owned)
    }

    fn workspace_catalogue_name(&self, workspace_id: Uuid) -> Option<&str> {
        self.home
            .as_ref()?
            .workspaces
            .iter()
            .find(|workspace| workspace.id == workspace_id)
            .map(|workspace| workspace.name.as_str())
    }

    fn set_table_selection_boards(&self, table: &Entity<Table>, cx: &mut Context<Self>) {
        let choices = self
            .boards
            .iter()
            .map(|board| {
                let name = self
                    .workspace_catalogue_name(board.workspace_id)
                    .map_or_else(
                        || board.name.clone(),
                        |workspace| format!("{workspace} / {}", board.name),
                    );
                (board.id, name)
            })
            .collect();
        table.update(cx, |table, _| table.set_selection_boards(choices));
    }

    pub fn navigate(
        &mut self,
        destination: Option<BoardDestination>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if destination.is_none() && self.presentation.is_touch() && self.global_search_return {
            self.resume_global_search(window, cx);
            return;
        }
        self.return_to_my_work = false;
        self.global_search_return = false;
        self.navigate_to(destination, None, window, cx);
    }

    /// Browser history returns through the same retained search as native Back.
    pub fn navigate_history(
        &mut self,
        destination: Option<BoardDestination>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.destination == destination {
            if self.close_linked_item(cx) {
                if self.global_search_return && destination == self.global_search_origin {
                    self.resume_global_search(window, cx);
                }
                return;
            }
            if matches!(self.pending_item, Some(PendingItem::Linked { .. })) {
                self.pending_item = None;
                return;
            }
        } else if matches!(self.pending_item, Some(PendingItem::Linked { .. })) {
            self.pending = false;
        }
        let return_to_search =
            self.global_search_return && destination == self.global_search_origin;
        self.navigate(destination, window, cx);
        if return_to_search {
            self.resume_global_search(window, cx);
        }
    }

    fn navigate_to(
        &mut self,
        destination: Option<BoardDestination>,
        item: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_to_target(destination, item.map(PendingItem::Row), window, cx);
    }

    fn navigate_to_target(
        &mut self,
        destination: Option<BoardDestination>,
        item: Option<PendingItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let switching_views = item.is_none()
            && matches!(self.page, Page::Board)
            && self
                .destination
                .zip(destination)
                .is_some_and(|(current, next)| {
                    current.board_id == next.board_id
                        && (current.view_id.is_some() || next.view_id.is_some())
                });
        let keep_table = switching_views.then(|| self.table.clone()).flatten();
        let blocked = keep_table.as_ref().map_or_else(
            || self.is_busy(cx),
            |table| self.pending || table.read(cx).view_switch_blocked(cx),
        );
        if blocked {
            return;
        }
        if self.new_board_is_saving(cx) {
            return;
        }
        self.dismiss_new_board(window, cx);
        if self
            .item_import
            .as_ref()
            .is_some_and(|dialog| dialog.is_busy(cx))
        {
            return;
        }
        self.dismiss_item_import(window, cx);
        self.navigation
            .update(cx, |nav, cx| nav.set_my_work_active(false, cx));
        if destination.is_none() && self.presentation.is_touch() {
            if self.return_to_mobile_browse(window, cx) {
                return;
            }
            if self.quick_search_return {
                self.open_quick_search(window, cx);
                return;
            }
            self.open_home(cx);
            return;
        }
        if let Some(table) = &self.table {
            table.update(cx, |table, _| table.cancel_row_windows());
        }
        self.item_screen = None;
        self.item_events.clear();
        self.linked_item_open = false;
        self.generation += 1;
        let generation = self.generation;
        let board = destination.map(|destination| destination.board_id);
        let view_id = destination.and_then(|destination| destination.view_id);
        if let Some(board) = board.filter(|_| item.is_none()) {
            // Every presentation records the visit; Home reflects it next time it opens.
            let services = self.services.clone();
            cx.spawn(async move |_, _| {
                let _ = services.record_board_visit(board).await;
            })
            .detach();
        }
        self.destination = destination;
        self.pending_item = item;
        self.page = Page::Loading;
        self.pending = true;
        self.share = false;
        self.message.clear();
        self.navigation.update(cx, |nav, cx| nav.loading(true, cx));
        let services = self.services.clone();
        let session = self.session.clone();
        let executor = cx.background_executor().clone();
        self.requests.clear();
        self.requests
            .push(cx.spawn_in(window, async move |view, cx| {
                let read_table = async {
                    let board = board?;
                    Some(
                        async {
                            let mut catalog =
                                session::read_view_catalog(&session, board, &executor).await?;
                            let id = view_id.unwrap_or(catalog.selected_view_id);
                            let selected = catalog
                                .views
                                .iter()
                                .find(|saved| saved.id == id)
                                .cloned()
                                .ok_or(EditError::Missing)?;
                            let (read, columns, first) =
                                Table::saved_view_snapshot(&session, board, &selected).await?;
                            let selected = read
                                .saved_view()
                                .filter(|saved| saved.id == id && saved.board_id == board)
                                .cloned()
                                .ok_or(EditError::HostFault)?;
                            if let Some(entry) = catalog
                                .views
                                .iter_mut()
                                .find(|entry| entry.id == selected.id)
                            {
                                *entry = selected.clone();
                            }
                            Ok((read, columns, selected, first, catalog))
                        }
                        .await,
                    )
                };
                let (boards, table) = futures::join!(services.list_boards(), read_table);
                _ = view.update_in(cx, |view, w, cx| {
                    if generation != view.generation {
                        return;
                    }
                    view.pending = false;
                    match boards {
                        Ok(boards) => view.boards = boards,
                        Err(_) if board.is_some() && matches!(&table, Some(Ok(_))) => {
                            // A scoped host exposes its explicitly authorized board,
                            // without exposing the navigation catalogue.
                            view.boards.clear();
                        }
                        Err(error) => {
                            view.fail(error, cx);
                            return;
                        }
                    }
                    view.navigation.update(cx, |nav, cx| {
                        nav.loaded(Some(&view.boards), board, false, w, cx)
                    });
                    match table {
                        Some(Ok((read, columns, saved, first, catalog))) => {
                            let board = board.expect("selected board");
                            let name = view
                                .boards
                                .iter()
                                .find(|b| b.id == board)
                                .map_or("Board", |b| b.name.as_str())
                                .to_owned();
                            let session = view.session.clone();
                            let presentation = view.presentation;
                            let table = if let Some(table) = keep_table {
                                table.update(cx, |table, cx| {
                                    table.replace_view_read(read);
                                    table.mount_saved_view(&saved, columns, first, w, cx);
                                    table.accept_view_catalog(catalog, saved.id, w, cx);
                                });
                                table
                            } else {
                                cx.new(|cx| {
                                    let mut table = Table::new(
                                        session,
                                        board,
                                        name,
                                        read,
                                        gpui_kit::ScrollHandle::new(),
                                        w,
                                        cx,
                                    );
                                    table.set_presentation(presentation, cx);
                                    table.mount_saved_view(&saved, columns, first, w, cx);
                                    table.accept_view_catalog(catalog, saved.id, w, cx);
                                    table
                                })
                            };
                            view.attach_table(&table, w, cx);
                            view.table = Some(table.clone());
                            view.page = Page::Board;
                            if view_id.is_none() {
                                view.destination =
                                    Some(BoardDestination::view(board, Some(saved.id)));
                            }
                            if view.pending_board_import == Some(board) {
                                view.pending_board_import = None;
                                view.pending_board_import_wait = 0;
                                view.open_item_import(w, cx);
                            }
                            match view.pending_item.take() {
                                Some(PendingItem::Archive(item)) => {
                                    table.update(cx, |table, cx| {
                                        table.open_archived_item(Some(item), w, cx)
                                    });
                                }
                                Some(PendingItem::Linked { item, title, focus }) => {
                                    view.show_linked_item(
                                        view.destination.expect("selected board"),
                                        item,
                                        title,
                                        focus,
                                        w,
                                        cx,
                                    );
                                    return;
                                }
                                Some(PendingItem::Row(item)) => {
                                    if view.presentation.is_touch() {
                                        // A notification card opens the phone's item
                                        // screen, not the desktop inline row focus.
                                        let title =
                                            table.read(cx).item_title(item, cx).unwrap_or_default();
                                        view.open_item(board, item, title, w, cx);
                                    } else if view.return_to_my_work || view.global_search_return {
                                        let title =
                                            table.read(cx).item_title(item, cx).unwrap_or_default();
                                        view.mount_item_screen(board, item, title, w, cx);
                                    } else {
                                        table.update(cx, |table, cx| table.focus_item(item, w, cx));
                                    }
                                }
                                None => {}
                            }
                        }
                        Some(Err(error)) => {
                            view.fail(error, cx);
                            if view_id.is_some() {
                                return;
                            }
                        }
                        None => {
                            view.table = None;
                            view.page = Page::List;
                        }
                    }
                    cx.emit(WorkspaceEvent::BoardChanged(view.destination));
                    cx.notify();
                });
            }));
        cx.notify();
    }

    /// The mobile application's Home. Loading keeps the previous list mounted so a
    /// failed refresh never replaces what the reader can already see.
    fn open_home(&mut self, cx: &mut Context<Self>) {
        if !self.presentation.is_touch() {
            return;
        }
        self.generation += 1;
        self.quick_search_return = false;
        self.item_search_origin = None;
        self.return_to_my_work = false;
        self.mobile_browse = None;
        self.pending = false;
        self.destination = None;
        self.table = None;
        self.item_screen = None;
        self.item_events.clear();
        self.write_pending = false;
        self.pending_item = None;
        self.share = false;
        self.message.clear();
        self.page = Page::Home;
        self.navigation
            .update(cx, |nav, cx| nav.set_busy(false, cx));
        cx.emit(WorkspaceEvent::BoardChanged(None));
        self.load_home(false, cx);
    }

    pub fn open_my_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Page::MyWork) || matches!(self.page, Page::Board) && self.is_busy(cx)
        {
            return;
        }
        let returning_from_item = self.return_to_my_work;
        let generation = self.begin_auxiliary(Page::MyWork, window, cx);
        self.finish_auxiliary(cx);
        self.destination = None;
        self.table = None;
        self.item_screen = None;
        self.item_events.clear();
        self.pending_item = None;
        self.share = false;
        self.quick_search_return = false;
        self.mobile_browse = None;
        self.return_to_inbox = None;
        self.return_to_my_work = false;
        self.navigation
            .update(cx, |nav, cx| nav.set_my_work_active(true, cx));
        if !self.presentation.is_touch() && self.boards.is_empty() {
            let request = self.services.list_boards();
            self.requests
                .push(cx.spawn_in(window, async move |view, cx| {
                    let boards = request.await;
                    _ = view.update_in(cx, |view, window, cx| {
                        if view.generation != generation {
                            return;
                        }
                        if let Ok(boards) = boards.as_ref() {
                            view.boards.clone_from(boards);
                        }
                        view.navigation.update(cx, |nav, cx| {
                            nav.loaded(
                                boards.as_deref().ok(),
                                None,
                                matches!(boards, Err(EditError::PermissionDenied)),
                                window,
                                cx,
                            );
                        });
                        if matches!(boards, Err(EditError::SessionRejected)) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                    });
                }));
        }
        let first_open = !std::mem::replace(&mut self.my_work_opened, true);
        let palette = self
            .settings
            .theme
            .as_ref()
            .map(|theme| &theme.palette)
            .or_else(|| self.home.as_ref().map(|home| &home.theme));
        self.my_work.update(cx, |work, cx| {
            if let Some(palette) = palette {
                work.set_theme(palette, cx);
            }
            work.set_user_presentation(self.session.user_presentation(), cx);
            if first_open || !returning_from_item {
                work.refresh(cx);
            }
        });
        cx.emit(WorkspaceEvent::MyWorkOpened);
        cx.notify();
    }

    fn open_my_work_item(
        &mut self,
        board: Uuid,
        item: Uuid,
        column: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.return_to_my_work = true;
        if self.presentation.is_touch() {
            self.open_item(board, item, String::new(), window, cx);
            if let Some(column) = column
                && let Some(screen) = &self.item_screen
            {
                screen.update(cx, |screen, cx| screen.show_work_column(column, cx));
            }
        } else {
            self.navigate_to(Some(BoardDestination::board(board)), Some(item), window, cx);
        }
    }

    fn share_my_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.services.my_work_link();
        if self.presentation.is_touch() {
            cx.write_to_clipboard(ClipboardItem::new_string(link));
            window.open_dialog(cx, |dialog, _, _| {
                dialog.title("Personal link copied")
                    .child("This opens the signed-in person’s own My Work. It does not share your assignments or grant access.")
            });
            return;
        }
        window.open_dialog(cx, move |dialog, _, _| {
            let link = link.clone();
            dialog.title("Share My Work").child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child("This personal link opens the recipient’s own My Work.")
                    .child(Label::new(link.clone()))
                    .child(
                        Button::new("copy-my-work-link")
                            .label("Copy link")
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                                window.close_dialog(cx);
                            }),
                    ),
            )
        });
    }

    fn open_quick_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.quick_search.clone() else {
            return;
        };
        if !self.quick_search_return && !matches!(self.page, Page::Item) {
            self.item_search_origin = None;
        }
        self.generation += 1;
        self.requests.clear();
        self.pending = false;
        self.quick_search_return = false;
        self.mobile_browse = None;
        self.destination = None;
        self.table = None;
        self.item_screen = None;
        self.item_events.clear();
        self.message.clear();
        self.share = false;
        self.page = Page::QuickSearch;
        let palette = self
            .settings
            .theme
            .as_ref()
            .map(|theme| &theme.palette)
            .or_else(|| self.home.as_ref().map(|home| &home.theme));
        search.update(cx, |search, cx| {
            if let Some(palette) = palette {
                search.set_theme(palette, cx);
            }
            search.activate(self.services.clone(), window, cx);
        });
        cx.emit(WorkspaceEvent::BoardChanged(None));
        cx.notify();
    }

    fn open_item_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.presentation.is_touch() || !matches!(self.page, Page::Item) || self.is_busy(cx) {
            return;
        }
        let Some(screen) = self.item_screen.take() else {
            return;
        };
        self.item_search_origin = Some(ItemSearchOrigin {
            destination: self.destination,
            table: self.table.take(),
            screen,
            events: std::mem::take(&mut self.item_events),
            return_to_my_work: self.return_to_my_work,
            return_to_inbox: self.return_to_inbox,
        });
        self.open_quick_search(window, cx);
    }

    fn open_search_result(
        &mut self,
        row: &QuickSearchRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.page, Page::QuickSearch) || self.is_busy(cx) {
            return;
        }
        let Some(search) = self.quick_search.clone() else {
            return;
        };
        let query = search.read(cx).query(cx);
        let services = self.services.clone();
        let id = row.id;
        let kind = row.kind;
        cx.spawn(async move |_, _| {
            let _ = services.record_quick_search_visit(kind, id, query).await;
        })
        .detach();
        search.update(cx, |search, cx| search.deactivate(window, cx));
        match row.kind {
            QuickSearchKind::Board => {
                self.quick_search_return = true;
                self.navigate(Some(BoardDestination::board(id)), window, cx);
            }
            QuickSearchKind::Item => {
                if let Some(board) = row.board_id {
                    self.quick_search_return = true;
                    self.navigate_to(Some(BoardDestination::board(board)), Some(id), window, cx);
                }
            }
            QuickSearchKind::Workspace => {
                self.open_mobile_workspace(
                    id,
                    Some(row.title.clone()),
                    mobile_browse::Origin::QuickSearch,
                    window,
                    cx,
                );
            }
        }
    }

    pub fn open_search_address(
        &mut self,
        input: Option<GlobalSearchInput>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.global_search_return {
            self.resume_global_search(window, cx);
            return;
        }
        self.global_search_open = true;
        let presentation = self.session.user_presentation();
        self.global_search.update(cx, |search, cx| {
            search.set_user_presentation(presentation);
            match input {
                Some(criteria) => search.open_criteria(criteria, window, cx),
                None => {
                    search.open_criteria(GlobalSearchInput::default(), window, cx);
                    search.destination_error("This search link is invalid.", cx);
                }
            }
        });
        cx.notify();
    }

    pub fn search_address_visible(&self) -> bool {
        self.global_search_open
    }

    pub fn dismiss_search_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.global_search_open {
            self.close_global_search(window, cx);
            cx.emit(WorkspaceEvent::SearchClosed(self.destination));
        }
    }

    fn open_global_search(
        &mut self,
        mode: SearchMode,
        mobile_query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.global_search_open = true;
        self.global_search_return = false;
        let presentation = self.session.user_presentation();
        self.global_search.update(cx, |search, cx| {
            search.set_user_presentation(presentation);
            search.open(mode, mobile_query, window, cx);
        });
        cx.notify();
    }

    fn close_global_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_document_request = None;
        self.global_search_open = false;
        self.global_search
            .update(cx, |search, cx| search.close(window, cx));
        cx.notify();
    }

    fn resume_global_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.linked_item_open && self.destination == self.global_search_origin {
            self.close_linked_item(cx);
        }
        if self.presentation.is_touch() {
            self.open_quick_search(window, cx);
        } else if self.destination != self.global_search_origin && !self.is_busy(cx) {
            self.navigate_to(self.global_search_origin, None, window, cx);
        }
        self.item_screen = None;
        self.item_events.clear();
        self.linked_item_open = false;
        self.global_search_open = true;
        self.global_search_return = false;
        self.global_search
            .update(cx, |search, cx| search.reopen(window, cx));
        cx.notify();
    }

    fn open_global_search_result(
        &mut self,
        result: &GlobalSearchResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(cx) {
            self.global_search.update(cx, |search, cx| {
                search.destination_error(
                    "Wait for the current change before opening this result.",
                    cx,
                );
            });
            return;
        }
        let archived_board = result.archived
            && (result.item_id.is_none() || result.href.starts_with("/workspaces/"));
        let unsupported = match result.kind {
            _ if archived_board && result.workspace_id.is_none() => {
                Some("This archived board is unavailable.")
            }
            SearchResultKind::Update
                if !result.archived && (result.post_id.is_none() || result.item_id.is_none()) =>
            {
                Some("This update is unavailable.")
            }
            SearchResultKind::Agent | SearchResultKind::Dashboard => {
                Some("This destination is unavailable.")
            }
            SearchResultKind::Workspace if result.workspace_id.is_none() => {
                Some("This workspace is unavailable.")
            }
            _ if result.kind != SearchResultKind::Workspace && result.board_id.is_none() => {
                Some("This result is unavailable.")
            }
            _ => None,
        };
        if let Some(message) = unsupported {
            self.global_search
                .update(cx, |search, cx| search.destination_error(message, cx));
            return;
        }

        if archived_board {
            if let (Some(workspace), Some(board)) = (result.workspace_id, result.board_id) {
                self.open_workspace_recovery(workspace, Some(board), window, cx);
            }
            return;
        }
        if !result.archived && result.kind == SearchResultKind::File {
            self.download_search_file(result, window, cx);
            return;
        }
        if !result.archived && result.kind == SearchResultKind::Document {
            self.open_search_document(result, window, cx);
            return;
        }
        self.close_global_search(window, cx);
        self.return_to_my_work = false;
        self.quick_search_return = false;
        self.global_search_origin = self.destination;
        self.global_search_return = true;
        if result.kind == SearchResultKind::Workspace {
            let workspace = result.workspace_id.expect("workspace destination checked");
            self.record_global_search_visit(QuickSearchKind::Workspace, workspace, cx);
            if self.presentation.is_touch() {
                self.open_mobile_workspace(
                    workspace,
                    Some(result.title.clone()),
                    mobile_browse::Origin::GlobalSearch,
                    window,
                    cx,
                );
            } else {
                self.manage_workspace(workspace, window, cx);
            }
        } else if let Some(board) = result.board_id {
            if result.archived {
                self.navigate_to_target(
                    Some(BoardDestination::board(board)),
                    result.item_id.map(PendingItem::Archive),
                    window,
                    cx,
                );
                return;
            }
            if let Some(item) = result.item_id {
                self.record_global_search_visit(QuickSearchKind::Item, item, cx);
                if result.kind == SearchResultKind::Update || !self.presentation.is_touch() {
                    // Desktop links publish the item address to browser history.
                    // Ordinary mobile results start on the native item overview.
                    let focus = ItemPanelFocus {
                        post_id: result.post_id,
                        tab: None,
                    };
                    self.navigate_to_target(
                        Some(BoardDestination::board(board)),
                        Some(PendingItem::Linked {
                            item,
                            title: String::new(),
                            focus,
                        }),
                        window,
                        cx,
                    );
                    return;
                }
            }
            self.navigate_to(
                Some(BoardDestination::board(board)),
                result.item_id,
                window,
                cx,
            );
        }
    }

    fn open_search_document(
        &mut self,
        result: &GlobalSearchResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let column = result
            .document_column_id
            .as_deref()
            .and_then(|id| id.parse::<Uuid>().ok());
        let (Some(board), Some(item), Some(column)) = (result.board_id, result.item_id, column)
        else {
            self.global_search.update(cx, |search, cx| {
                search.destination_error("This document is unavailable.", cx)
            });
            return;
        };
        let binding = self.session.clone();
        self.search_document_request = Some(cx.spawn_in(window, async move |owner, cx| {
            let read = binding.connection_preview(board, item).await;
            _ = owner.update_in(cx, |view, w, cx| {
                if !view.global_search_open {
                    return;
                }
                match read {
                    Ok(preview) if preview.board_id == board && preview.item_id == item => {
                        if crate::groups::open_document_column(
                            binding,
                            preview,
                            column,
                            view.presentation,
                            w,
                            cx,
                        ) {
                            view.record_global_search_visit(QuickSearchKind::Item, item, cx);
                            return;
                        }
                    }
                    Err(EditError::SessionRejected) => {
                        cx.emit(WorkspaceEvent::SessionRejected);
                        return;
                    }
                    _ => {}
                }
                view.global_search.update(cx, |search, cx| {
                    search.destination_error("Could not open this document. Try again.", cx)
                });
            });
        }));
    }

    fn download_search_file(
        &mut self,
        result: &GlobalSearchResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((board, column, item, file)) = search_file_target(result) else {
            self.global_search.update(cx, |search, cx| {
                search.destination_error("This file is unavailable.", cx)
            });
            return;
        };
        let binding = self.session.clone();
        let executor = cx.background_executor().clone();
        let title = result.title.clone();
        let mime = result
            .content_type
            .clone()
            .unwrap_or_else(|| "application/octet-stream".into());
        cx.spawn_in(window, async move |owner, cx| {
            let bytes = match column {
                Some(column) => {
                    session::read_file(&binding, board, column, item, file, &executor).await
                }
                None => session::read_item_file(&binding, board, item, file, &executor).await,
            };
            let error = match bytes {
                Ok(bytes) => {
                    let download = session::FileDownload::new(title, mime, bytes);
                    let Ok(save) = owner.update(cx, |_, cx| binding.save_download(cx, download))
                    else {
                        return;
                    };
                    save.await.err()
                }
                Err(EditError::SessionRejected) => {
                    _ = owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                    return;
                }
                Err(_) => Some("Could not download this file. Try again.".to_owned()),
            };
            if let Some(error) = error {
                _ = owner.update(cx, |view, cx| {
                    if view.global_search_open {
                        view.global_search
                            .update(cx, |search, cx| search.destination_error(&error, cx));
                    }
                });
            }
        })
        .detach();
    }

    fn record_global_search_visit(&self, kind: QuickSearchKind, id: Uuid, cx: &mut Context<Self>) {
        let services = self.services.clone();
        cx.spawn(async move |_, _| {
            let _ = services
                .record_quick_search_visit(kind, id, String::new())
                .await;
        })
        .detach();
    }

    fn load_home(&mut self, show_progress: bool, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.requests.clear();
        self.home_loading = true;
        self.home_progress = show_progress;
        self.home_failed_favorite = None;
        self.home_message.clear();
        let services = self.services.clone();
        let appearance = self.session.platform_appearance().to_owned();
        self.requests.push(cx.spawn(async move |view, cx| {
            let result = services.home(&appearance).await;
            _ = view.update(cx, |view, cx| {
                if view.generation != generation || !matches!(view.page, Page::Home) {
                    return;
                }
                view.home_loading = false;
                view.home_progress = false;
                match result {
                    Ok(mut data) => {
                        if let Some(theme) = &view.settings.theme {
                            data.theme.clone_from(&theme.palette);
                        } else {
                            crate::theme::apply_palette(&data.theme, cx);
                        }
                        view.home = Some(data);
                        view.home_message.clear();
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        let reason = home::reason(&error);
                        view.home_message = if view.home.is_some() {
                            format!("Could not refresh Home. Your loaded list is kept. {reason}")
                        } else {
                            reason.to_owned()
                        };
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_home_favorite(&mut self, board: Uuid, favorite: bool, cx: &mut Context<Self>) {
        if self.home_saving_favorite || !matches!(self.page, Page::Home | Page::ManageWorkspace) {
            return;
        }
        self.home_saving_favorite = true;
        self.home_failed_favorite = None;
        self.home_message = "Updating favorites…".into();
        let services = self.services.clone();
        cx.spawn(async move |view, cx| {
            let result = services.set_board_favorite(board, favorite).await;
            _ = view.update(cx, |view, cx| {
                view.home_saving_favorite = false;
                match result {
                    Ok(()) => {
                        // The accepted set/unset result is authoritative even when the refresh fails.
                        if let Some(data) = view.home.as_mut() {
                            if let Some(row) =
                                data.recent.iter_mut().find(|row| row.board_id == board)
                            {
                                row.favorite = favorite;
                            }
                            let accepted = data
                                .recent
                                .iter()
                                .find(|row| row.board_id == board)
                                .cloned()
                                .or_else(|| {
                                    data.favorites
                                        .iter()
                                        .find(|row| row.board_id == board)
                                        .cloned()
                                })
                                .map(|row| HomeDestination { favorite, ..row });
                            data.favorites.retain(|row| row.board_id != board);
                            if favorite && let Some(row) = accepted {
                                data.favorites.push(row);
                            }
                        }
                        view.home_message.clear();
                        if matches!(view.page, Page::Home) {
                            view.load_home(false, cx);
                        } else if view.is_browsing_favorites() {
                            view.load_mobile_catalogue(cx);
                        } else if !view.presentation.is_touch() {
                            view.load_workspace_catalogue(cx);
                        }
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        view.home_message =
                            format!("Favorites could not be updated. {}", home::reason(&error));
                        view.home_failed_favorite = Some((board, favorite));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn retry_home(&mut self, cx: &mut Context<Self>) {
        if let Some((board, favorite)) = self.home_failed_favorite {
            self.toggle_home_favorite(board, favorite, cx);
        } else {
            self.load_home(true, cx);
        }
    }

    /// The mobile application's App Settings, opened from Home's profile icon.
    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.presentation.is_touch() {
            return;
        }
        self.generation += 1;
        self.pending = false;
        self.destination = None;
        self.table = None;
        self.item_screen = None;
        self.item_events.clear();
        self.write_pending = false;
        self.pending_item = None;
        self.share = false;
        self.message.clear();
        self.return_to_inbox = None;
        self.settings.section = SettingsSection::Main;
        self.settings.page = NotificationsPage::Root;
        self.page = Page::AppSettings;
        self.navigation
            .update(cx, |nav, cx| nav.set_busy(false, cx));
        cx.emit(WorkspaceEvent::BoardChanged(None));
        cx.notify();
        let _ = window;
        self.load_settings(cx);
    }

    /// Load the three reads the screen needs in one generation. A failed read
    /// keeps whatever the reader already had on screen.
    fn load_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings.saving || self.settings.notifications_loading {
            return;
        }
        if self.settings_visible() {
            self.load_my_teams(cx);
        }
        self.settings.personal.permission = self.services.browser_notification_permission().into();
        self.settings_generation += 1;
        let generation = self.settings_generation;
        let services = self.services.clone();
        let appearance = self.session.platform_appearance().to_owned();
        let mobile = self.presentation.is_touch();
        let load_theme = mobile && self.settings.theme.is_none();
        self.settings.profile_loading = self.settings.profile.is_none();
        self.settings.notifications_loading = !mobile || self.settings.accepted.is_none();
        if self.settings.profile.is_none() {
            self.settings.profile_message = "Loading your profile…".into();
        }
        cx.spawn(async move |view, cx| {
            let theme = if load_theme {
                Some(services.theme("app", &appearance).await)
            } else {
                None
            };
            let profile = services.personal_profile().await;
            let notifications = services.personal_settings(None).await;
            _ = view.update_in(cx, |view, window, cx| {
                if view.settings_generation != generation {
                    return;
                }
                view.settings.profile_loading = false;
                view.settings.notifications_loading = false;
                if matches!(theme, Some(Err(EditError::SessionRejected))) {
                    cx.emit(WorkspaceEvent::SessionRejected);
                }
                if let Some(Ok(state)) = theme
                    && !view.settings.theme_saving
                    && view.settings.theme.is_none()
                {
                    view.apply_theme(state, cx);
                }
                match profile {
                    Ok(profile) => {
                        view.settings.accept_profile(profile);
                        view.settings.profile_message.clear();
                        view.load_profile_title_draft(cx);
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        view.settings.profile_message =
                            format!("Your profile could not load. {}", home::reason(&error));
                    }
                }
                match notifications {
                    Ok(accepted) => {
                        view.accept_personal(accepted, false, window, cx);
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        view.settings.notifications_message = format!(
                            "Preferences could not load. Your previous values are kept. {}",
                            settings_reason(&error)
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn accept_notification_settings(
        &mut self,
        accepted: NotificationSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let email = accepted.email.clone().unwrap_or_default();
        self.settings.accept_notifications(accepted);
        self.settings_email
            .update(cx, |input, cx| input.set_value(email, window, cx));
    }

    fn apply_theme(&mut self, mut state: ThemeState, cx: &mut Context<Self>) {
        let appearance = self.session.platform_appearance();
        // The system setting may have changed while the server read was in flight.
        if state.preference == "system" && state.palette.mode != appearance {
            state.palette = ThemePalette::for_preference("system", appearance);
        }
        if self.presentation.is_touch()
            && let Some(home) = self.home.as_mut()
        {
            home.theme.clone_from(&state.palette);
        }
        crate::theme::apply_palette(&state.palette, cx);
        self.my_work
            .update(cx, |work, cx| work.set_theme(&state.palette, cx));
        if let Some(search) = &self.quick_search {
            search.update(cx, |search, cx| search.set_theme(&state.palette, cx));
        }
        self.settings.theme = Some(state);
        cx.notify();
    }

    fn select_theme(&mut self, preference: String, cx: &mut Context<Self>) {
        let mobile = self.presentation.is_touch();
        if self.settings.theme_saving {
            return;
        }
        self.settings.theme_saving = true;
        self.settings.theme_message.clear();
        cx.notify();
        let services = self.services.clone();
        let appearance = self.session.platform_appearance().to_owned();
        cx.spawn(async move |view, cx| {
            let result = services
                .set_theme_preference(if mobile { "app" } else { "web" }, &preference, &appearance)
                .await;
            _ = view.update(cx, |view, cx| {
                view.settings.theme_saving = false;
                match result {
                    Ok(state) => {
                        view.apply_theme(state, cx);
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        view.settings.theme_message =
                            format!("Theme could not be saved. {}", home::reason(&error));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn save_notification_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings.saving {
            return;
        }
        let Some(accepted) = self.settings.accepted.clone() else {
            return;
        };
        let edit = self.channels_edit(&accepted);
        self.settings.saving = true;
        self.settings.notifications_message.clear();
        let generation = self.settings_generation;
        let services = self.services.clone();
        cx.spawn(async move |view, cx| {
            let result = services.personal_settings(Some(edit)).await;
            _ = view.update_in(cx, |view, window, cx| {
                if view.settings_generation != generation {
                    return;
                }
                view.settings.saving = false;
                match result {
                    Ok(accepted) => {
                        view.accept_personal(accepted,true,window,cx);
                        view.settings.notifications_message = "Preferences saved".into();
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        // The draft is kept exactly as edited; retrying sends the
                        // same values at the same accepted revision.
                        view.settings.notifications_message = format!(
                            "Not saved. Your edits are kept. Use SAVE to retry. If preferences changed elsewhere, use Advanced to discard edits and reload. {}",
                            settings_reason(&error)
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reload_notification_settings(
        &mut self,
        discard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.notifications_loading || self.settings.saving {
            return;
        }
        self.settings.notifications_loading = true;
        self.settings.notifications_message = "Loading preferences…".into();
        let generation = self.settings_generation;
        let services = self.services.clone();
        cx.spawn(async move |view, cx| {
            let result = services.personal_settings(None).await;
            _ = view.update_in(cx, |view, window, cx| {
                if view.settings_generation != generation {
                    return;
                }
                view.settings.notifications_loading = false;
                match result {
                    Ok(accepted) => {
                        view.accept_personal(accepted, discard, window, cx);
                        view.settings.notifications_message.clear();
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        view.settings.notifications_message = format!(
                            "Preferences could not load. Your previous values are kept. {}",
                            settings_reason(&error)
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        let _ = window;
        cx.notify();
    }

    fn accept_status_defaults(
        &mut self,
        defaults: boardcraft_client::StatusDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.status_default_inputs = defaults
            .labels
            .iter()
            .map(|label| {
                let name = label.name.clone();
                cx.new(|cx| InputState::new(window, cx).default_value(name))
            })
            .collect();
        self.settings.status_defaults = Some(defaults);
    }

    fn reload_status_defaults(
        &mut self,
        discard: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.status_defaults_loading || self.settings.status_defaults_saving {
            return;
        }
        if !discard
            && self
                .settings
                .status_defaults
                .as_ref()
                .is_some_and(|_| self.settings.status_defaults_dirty(cx))
        {
            return;
        }
        self.settings.status_defaults_loading = true;
        self.settings.status_defaults_message = "Loading default labels…".into();
        let generation = self.settings_generation;
        let session = self.session.clone();
        cx.spawn(async move |view, cx| {
            let result = session.status_defaults().await;
            _ = view.update_in(cx, |view, window, cx| {
                if view.settings_generation != generation {
                    return;
                }
                view.settings.status_defaults_loading = false;
                match result {
                    Ok(defaults) => {
                        view.accept_status_defaults(defaults, window, cx);
                        view.settings.status_defaults_message.clear();
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        view.settings.status_defaults_message =
                            format!("Default labels could not load. {}", settings_reason(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_status_defaults(&mut self, cx: &mut Context<Self>) {
        if self.settings.status_defaults_saving {
            return;
        }
        let Some(accepted) = self.settings.status_defaults.clone() else {
            return;
        };
        let labels = self.settings.status_default_labels(cx);
        if labels.iter().any(|label| label.name.is_empty()) {
            self.settings.status_defaults_message = "Every default label needs a name.".into();
            cx.notify();
            return;
        }
        let input = SaveStatusDefaults {
            expected_revision: accepted.revision,
            labels,
        };
        self.settings.status_defaults_saving = true;
        self.settings.status_defaults_message.clear();
        let generation = self.settings_generation;
        let session = self.session.clone();
        cx.spawn(async move |view, cx| {
            let result = session.save_status_defaults(input).await;
            _ = view.update_in(cx, |view, window, cx| {
                if view.settings_generation != generation {
                    return;
                }
                view.settings.status_defaults_saving = false;
                match result {
                    Ok(saved) => {
                        view.accept_status_defaults(saved, window, cx);
                        view.settings.status_defaults_message =
                            "Default status labels saved.".into();
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        view.settings.status_defaults_message = format!(
                            "Default labels were not saved. Your edits are kept. {}",
                            settings_reason(&error)
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The screen's one dispatch point. Dialogs that need a decision are opened
    /// here, not inside the renderer.
    fn settings_event(
        &mut self,
        event: &SettingsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            event,
            SettingsEvent::OpenAccount
                | SettingsEvent::OpenCli
                | SettingsEvent::OpenLanguage
                | SettingsEvent::OpenPassword
                | SettingsEvent::OpenNotifications
        ) {
            self.settings.profile_title.dismiss();
        }
        match event {
            SettingsEvent::Back => self.settings_back(window, cx),
            SettingsEvent::Personal(command) => self.personal_event(command.clone(), window, cx),
            SettingsEvent::OpenSchedule => self.settings.section = SettingsSection::Schedule,
            SettingsEvent::OpenCli => self.settings.section = SettingsSection::Cli,
            SettingsEvent::OpenWorkingStatus => {
                self.settings.section = SettingsSection::WorkingStatus
            }
            SettingsEvent::OpenSessions => self.settings.section = SettingsSection::Sessions,
            SettingsEvent::Team(id) => self.open_teams(Some(*id), window, cx),
            SettingsEvent::RetryTeams => self.load_my_teams(cx),
            SettingsEvent::Teams => self.open_teams(None, window, cx),
            SettingsEvent::ApiKeys => self.open_api_keys(window, cx),
            SettingsEvent::LogOut => cx.emit(WorkspaceEvent::LogOut),
            SettingsEvent::Administration => self.open_users(window, cx),
            SettingsEvent::OpenProfile => {
                if self.desktop.settings_open || self.settings.profile.is_some() {
                    self.settings.section = SettingsSection::Profile;
                    cx.notify();
                }
            }
            SettingsEvent::OpenAccount => {
                self.settings.section = SettingsSection::Account;
                cx.notify();
            }
            SettingsEvent::OpenLanguage => {
                self.settings.section = SettingsSection::Language;
                cx.notify();
            }
            SettingsEvent::OpenPassword => {
                self.settings.section = SettingsSection::Password;
                cx.notify();
            }
            SettingsEvent::AllowDeviceNotifications => {
                self.services.request_device_notification_permission()
            }
            SettingsEvent::OpenNotifications => {
                self.settings.section = SettingsSection::Notifications;
                self.settings.page = NotificationsPage::Root;
                if self.settings.accepted.is_none() && !self.settings.notifications_loading {
                    self.reload_notification_settings(false, window, cx);
                }
                cx.notify();
            }
            SettingsEvent::OpenStatusDefaults => {
                self.settings.section = SettingsSection::StatusDefaults;
                if self.settings.status_defaults.is_none() && !self.settings.status_defaults_loading
                {
                    self.reload_status_defaults(false, window, cx);
                }
                cx.notify();
            }
            SettingsEvent::RetryStatusDefaults => {
                let discard = self.settings.status_defaults_dirty(cx);
                self.reload_status_defaults(discard, window, cx);
            }
            SettingsEvent::MoveStatusDefault { index, delta } => {
                let inputs = &mut self.settings.status_default_inputs;
                let next = if *delta < 0 {
                    index.checked_sub(1)
                } else {
                    index.checked_add(1).filter(|next| *next < inputs.len())
                };
                if let Some(next) = next {
                    inputs.swap(*index, next);
                }
                cx.notify();
            }
            SettingsEvent::SaveStatusDefaults => self.save_status_defaults(cx),
            SettingsEvent::RetryProfile => self.load_settings(cx),
            SettingsEvent::ProfileTitle(event) => self.update_profile_title(event, window, cx),
            SettingsEvent::RetryNotifications | SettingsEvent::ReloadNotifications => {
                if self.settings.notifications_dirty() {
                    self.discard_and_reload(window, cx);
                } else {
                    self.reload_notification_settings(true, window, cx);
                }
            }
            SettingsEvent::SaveNotifications => self.save_notification_settings(cx),
            SettingsEvent::ToggleAdvanced => {
                self.settings.advanced = !self.settings.advanced;
                cx.notify();
            }
            SettingsEvent::OpenCategories => {
                self.settings.page = NotificationsPage::Categories;
                cx.notify();
            }
            SettingsEvent::PageRoot => {
                self.settings.page = NotificationsPage::Root;
                cx.notify();
            }
            SettingsEvent::Draft(draft) => {
                self.settings.draft = draft.clone();
                self.retain_channels(cx);
                cx.notify();
            }
            SettingsEvent::SelectTheme(preference) => self.select_theme(preference.clone(), cx),
            SettingsEvent::Unavailable => self.unavailable_destination(window, cx),
        }
        if matches!(
            event,
            SettingsEvent::OpenProfile
                | SettingsEvent::OpenCli
                | SettingsEvent::OpenSchedule
                | SettingsEvent::OpenWorkingStatus
                | SettingsEvent::OpenSessions
                | SettingsEvent::OpenNotifications
                | SettingsEvent::OpenLanguage
                | SettingsEvent::OpenPassword
        ) {
            self.settings_scroll.set_offset(Default::default());
            self.auxiliary_scroll.set_offset(Default::default());
            self.settings.personal.link.clear();
            self.settings.personal.manual_link = None;
            if self.desktop.settings_open {
                cx.emit(WorkspaceEvent::PersonalSettingsChanged(
                    self.settings.section.path().map(str::to_owned),
                ));
            }
            cx.notify();
        }
    }

    fn update_profile_title(
        &mut self,
        event: &ProfileTitleEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = self
            .settings
            .profile_title_event(event, &self.settings_title, window, cx);
        self.persist_profile_title_draft(cx);
        cx.notify();
        let Some(request) = request else {
            return;
        };
        let services = self.services.clone();
        let saving = matches!(request, ProfileTitleRequest::Save(_));
        let edit = match request {
            ProfileTitleRequest::Save(input) => {
                let Some(user) = self.settings.personal.user.as_ref() else {
                    self.settings.finish_profile_title_save(Err(
                        "Reload your profile before saving.".into(),
                    ));
                    return;
                };
                let mut profile = user.profile.clone();
                profile.title =
                    (!input.title.trim().is_empty()).then(|| input.title.trim().to_owned());
                Some(boardcraft_client::PersonalEdit::Profile {
                    name: user.name.clone(),
                    email: user.email.clone(),
                    profile,
                    expected_revision: input.expected_revision as i32,
                })
            }
            ProfileTitleRequest::Review => None,
        };
        self.settings.saving = true;
        cx.spawn(async move |view, cx| {
            let result = services.personal_settings(edit).await;
            _ = view.update_in(cx, |view, w, cx| {
                view.settings.saving = false;
                let result = result.and_then(|user| {
                    view.accept_personal(user, false, w, cx);
                    view.settings.profile.clone().ok_or(EditError::InvalidDraft)
                });
                if matches!(&result, Err(EditError::SessionRejected)) {
                    cx.emit(WorkspaceEvent::SessionRejected);
                }
                let result = result.map_err(|error| match error {
                    EditError::InvalidDraft => {
                        "Title supports up to 160 characters without control characters.".into()
                    }
                    error => settings_reason(&error).to_owned(),
                });
                if saving {
                    view.settings.finish_profile_title_save(result);
                } else {
                    view.settings.finish_profile_title_review(result);
                }
                view.persist_profile_title_draft(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn load_profile_title_draft(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = &self.settings.profile else {
            return;
        };
        let Ok(account) = Uuid::parse_str(&profile.id) else {
            return;
        };
        let key = format!("profile-title:{account}");
        if self
            .settings_title_storage
            .as_ref()
            .is_some_and(|storage| storage.key == key)
        {
            return;
        }
        self.settings_title_storage = Some(ProfileTitleStorage {
            key: key.clone(),
            saved: None,
            loading: true,
            writing: false,
        });
        self.settings.profile_title.set_storage_loading(true);
        let session = self.session.clone();
        cx.spawn(async move |view, cx| {
            let result = session.read_label_draft(key.clone()).await;
            _ = view.update(cx, |view, cx| {
                let Some(storage) = &mut view.settings_title_storage else {
                    return;
                };
                if storage.key != key {
                    return;
                }
                storage.loading = false;
                view.settings.profile_title.set_storage_loading(false);
                match result {
                    Ok(raw) => {
                        if let Some(raw) = &raw {
                            view.settings.profile_title.restore_draft(raw);
                        }
                        storage.saved = raw;
                    }
                    Err(()) => view.settings.profile_title.set_storage_error(true),
                }
                view.persist_profile_title_draft(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn persist_profile_title_draft(&mut self, cx: &mut Context<Self>) {
        let Some(storage) = &mut self.settings_title_storage else {
            return;
        };
        let wanted = self.settings.profile_title.stored_draft();
        if storage.loading || storage.writing || storage.saved == wanted {
            return;
        }
        storage.writing = true;
        let session = self.session.clone();
        let key = storage.key.clone();
        let expected = storage.saved.clone();
        cx.spawn(async move |view, cx| {
            let written = session
                .update_label_draft(key.clone(), expected, wanted.clone())
                .await
                == Ok(true);
            _ = view.update(cx, |view, cx| {
                let Some(storage) = &mut view.settings_title_storage else {
                    return;
                };
                if storage.key != key {
                    return;
                }
                storage.writing = false;
                view.settings.profile_title.set_storage_error(!written);
                if written {
                    storage.saved = wanted;
                    view.persist_profile_title_draft(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Leaving App Settings. A subpage returns to the main page, Notifications
    /// asks about unsaved edits first, and the main page returns to Home.
    fn settings_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.personal.date_dialog {
            self.personal_event(
                crate::settings::personal::PersonalEvent::CloseDates,
                window,
                cx,
            );
            return;
        }
        if self.settings.section == SettingsSection::Schedule
            && matches!(
                self.settings.personal.retained.pending,
                Some(boardcraft_client::PersonalEdit::AddTimeOff { .. })
            )
        {
            self.personal_event(
                crate::settings::personal::PersonalEvent::Discard,
                window,
                cx,
            );
            return;
        }
        if self.desktop.settings_open {
            if self.settings.saving {
                return;
            }
            if self.settings.notifications_dirty() {
                self.unsaved_preferences(window, cx);
            } else {
                self.close_settings(window, cx);
            }
            return;
        }
        match self.settings.section {
            SettingsSection::Main => self.open_home(cx),
            SettingsSection::Notifications
                if self.settings.page == NotificationsPage::Categories =>
            {
                self.settings.page = NotificationsPage::Root;
                cx.notify();
            }
            SettingsSection::Notifications if self.settings.notifications_dirty() => {
                self.unsaved_preferences(window, cx);
            }
            _ => {
                self.settings.section = SettingsSection::Main;
                cx.notify();
            }
        }
    }

    fn unsaved_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let keep = weak.clone();
            let discard = weak.clone();
            dialog
                .title("Unsaved notification preferences")
                .child(Label::new(
                    "Your edits are kept in this app until you save or discard them.",
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("settings-keep-draft")
                                .label("Keep draft and close")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    _ = keep.update(cx, |view, cx| {
                                        view.close_settings(window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("settings-discard-draft")
                                .label("Discard changes and close")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    _ = discard.update(cx, |view, cx| {
                                        if let Some(accepted) = view.settings.accepted.clone() {
                                            view.accept_notification_settings(accepted, window, cx);
                                            view.discard_channels(cx);
                                        }
                                        view.close_settings(window, cx);
                                    });
                                }),
                        ),
                )
        });
    }

    fn discard_and_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let reload = weak.clone();
            dialog
                .title("Discard unsaved preferences?")
                .child(Label::new(
                    "Reloading replaces your edits with the preferences saved on the server.",
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("settings-discard-reload")
                                .label("Discard edits and reload")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    _ = reload.update(cx, |view, cx| {
                                        view.settings.draft = view
                                            .settings
                                            .accepted
                                            .as_ref()
                                            .map(NotificationDraft::from_accepted)
                                            .unwrap_or_default();
                                        view.reload_notification_settings(true, window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("settings-cancel-reload")
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
        });
    }

    fn unavailable_destination(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.open_dialog(cx, |dialog, _, _| {
            dialog
                .title("Not configured")
                .child(Label::new(
                    "This Boardcraft build has no source link configured.",
                ))
                .child(
                    Button::new("settings-unavailable-ok")
                        .label("OK")
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
        });
    }

    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Board) {
            if let Some(table) = &self.table {
                table.update(cx, |table, cx| table.reload(window, cx));
            }
        } else if matches!(self.page, Page::Item) {
            if let Some(screen) = &self.item_screen {
                screen.update(cx, |screen, cx| screen.reload(window, cx));
            }
        } else if matches!(self.page, Page::Home) {
            self.load_home(false, cx);
        } else if matches!(self.page, Page::MyWork) {
            self.my_work.update(cx, |work, cx| work.refresh(cx));
        } else if matches!(self.page, Page::QuickSearch) {
            if let Some(search) = &self.quick_search {
                search.update(cx, |search, cx| search.retry(cx));
            }
        } else if matches!(self.page, Page::MobileBrowse) {
            self.load_mobile_catalogue(cx);
        } else if matches!(self.page, Page::AppSettings) {
            self.load_settings(cx);
        } else if matches!(self.page, Page::ManageWorkspace | Page::WorkspaceDirectory) {
            self.load_workspace_catalogue(cx);
        } else {
            self.navigate(self.destination, window, cx);
        }
    }

    pub fn changed(&mut self, event: &ChangeEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.kind {
            ChangeKind::NotificationsChanged => return self.sync_inbox(None, window, cx),
            ChangeKind::NotificationDelivered(id) => return self.sync_inbox(Some(id), window, cx),
            _ => {}
        }
        if matches!(self.page, Page::Activity)
            && self
                .activity_target
                .as_ref()
                .is_some_and(|(board, _, _)| *board == event.board_id)
        {
            self.load_activity(crate::activity::Read::Refresh, window, cx);
        }
        if matches!(self.page, Page::Inbox)
            && self.dont_miss
            && let Some((_, thread)) = &self.inbox_thread
            && thread.read(cx).board() == event.board_id
            && (event.item_id.is_nil() || thread.read(cx).item() == event.item_id)
        {
            self.sync_inbox(None, window, cx);
        }
        if self.my_work_opened
            && matches!(
                event.kind,
                ChangeKind::MyWorkPreferences
                    | ChangeKind::ItemCreated
                    | ChangeKind::ItemRenamed
                    | ChangeKind::CellChanged
                    | ChangeKind::BoardChanged
                    | ChangeKind::ProfileTitleChanged
            )
        {
            self.my_work.update(cx, |work, cx| work.refresh(cx));
        }
        if event.kind == ChangeKind::MyWorkPreferences {
            return;
        }
        if self.global_search_open {
            let invalidate = matches!(
                event.kind,
                ChangeKind::BoardChanged | ChangeKind::ProfileTitleChanged
            );
            self.global_search
                .update(cx, |search, cx| search.refresh_results(invalidate, cx));
        }
        if matches!(self.page, Page::QuickSearch)
            && matches!(
                event.kind,
                ChangeKind::BoardChanged | ChangeKind::ItemCreated | ChangeKind::ItemRenamed
            )
            && let Some(search) = &self.quick_search
        {
            search.update(cx, |search, cx| search.retry(cx));
        }
        if event.kind == ChangeKind::ProfileTitleChanged {
            if self.settings_visible() || self.settings.profile.is_some() {
                let services = self.services.clone();
                cx.spawn(async move |view, cx| {
                    let profile = services.personal_settings(None).await;
                    _ = view.update_in(cx, |view, w, cx| match profile {
                        Ok(user) => {
                            view.accept_personal(user, false, w, cx);
                            view.settings.profile_message.clear();
                            cx.notify();
                        }
                        Err(EditError::SessionRejected) => cx.emit(WorkspaceEvent::SessionRejected),
                        Err(_) => {}
                    });
                })
                .detach();
            }
            return;
        }
        if let Some(screen) = &self.item_screen {
            let opened = screen.read(cx);
            if opened.board() == event.board_id
                && (event.item_id.is_nil() || opened.item() == event.item_id)
            {
                screen.update(cx, |screen, cx| screen.reload(window, cx));
            }
        }
        if self
            .destination
            .is_some_and(|destination| destination.board_id == event.board_id)
            && let Some(table) = &self.table
        {
            table.update(cx, |table, cx| {
                table.external_change(event.clone(), window, cx)
            });
        }
    }

    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.share {
            self.share = false;
            window.close_dialog(cx);
            return true;
        }
        if let Some(keys) = self.api_keys.clone() {
            keys.update(cx, |keys, cx| keys.back(cx));
            return true;
        }
        if let Some(editor) = self.workspace_editor.clone() {
            editor.update(cx, |s, cx| s.dismiss(cx));
            return true;
        }
        if let Some(sharing) = self.sharing.clone() {
            sharing.update(cx, |s, cx| s.back(cx));
            return true;
        }
        if let Some(directory) = self.directory.clone() {
            directory.update(cx, |d, cx| d.back(window, cx));
            return true;
        }
        if self.dismiss_board_dialog(window, cx) {
            return true;
        }
        if self.dismiss_new_board(window, cx) {
            return true;
        }
        if self.dismiss_item_import(window, cx) {
            return true;
        }
        if self.global_search_open {
            if !self
                .global_search
                .update(cx, |search, cx| search.dismiss(window, cx))
            {
                self.dismiss_search_address(window, cx);
            }
            return true;
        }
        if self.desktop.settings_open {
            self.settings_back(window, cx);
            return true;
        }
        if self.write_pending {
            return false;
        }
        if matches!(self.page, Page::AppSettings) {
            self.settings_back(window, cx);
            return true;
        }
        if matches!(self.page, Page::QuickSearch) {
            if let Some(search) = &self.quick_search {
                search.update(cx, |search, cx| search.deactivate(window, cx));
            }
            if let Some(origin) = self.item_search_origin.take() {
                self.destination = origin.destination;
                self.table = origin.table;
                self.item_screen = Some(origin.screen.clone());
                self.item_events = origin.events;
                self.return_to_my_work = origin.return_to_my_work;
                self.return_to_inbox = origin.return_to_inbox;
                self.quick_search_return = false;
                self.linked_item_open = false;
                self.page = Page::Item;
                origin
                    .screen
                    .update(cx, |screen, cx| screen.resume_from_search(window, cx));
                cx.emit(WorkspaceEvent::BoardChanged(self.destination));
                cx.notify();
                return true;
            }
            self.open_home(cx);
            return true;
        }
        if matches!(self.page, Page::MobileBrowse) {
            self.close_mobile_browse(window, cx);
            return true;
        }
        if matches!(self.page, Page::Item)
            && let Some(screen) = &self.item_screen
            && screen.update(cx, |screen, cx| {
                screen.dismiss_extraction_field(window, cx) || screen.dismiss_updates(window, cx)
            })
        {
            return true;
        }
        if matches!(self.page, Page::Board)
            && let Some(table) = &self.table
            && table.update(cx, |table, cx| {
                table.dismiss_views(window, cx) || table.dismiss_map_overlay(window, cx)
            })
        {
            return true;
        }
        if self.global_search_return
            && matches!(
                self.page,
                Page::Item | Page::Board | Page::Loading | Page::Failed | Page::ManageWorkspace
            )
        {
            self.resume_global_search(window, cx);
            return true;
        }
        if matches!(self.page, Page::MyWork) {
            if self
                .my_work
                .update(cx, |work, cx| work.dismiss_overlay(window, cx))
            {
                return true;
            }
            if self.presentation.is_touch() {
                self.open_home(cx);
                return true;
            }
        }
        if matches!(self.page, Page::Item | Page::Board) && self.close_linked_item(cx) {
            if self.return_to_inbox.take().is_some() {
                self.load_inbox(false, window, cx);
            }
            return true;
        }
        if matches!(self.page, Page::Item) {
            if self.return_to_my_work {
                self.open_my_work(window, cx);
                return true;
            }
            let opened_item = self
                .item_screen
                .as_ref()
                .map(|screen| (screen.read(cx).board(), screen.read(cx).item()));
            if opened_item.is_some() && opened_item == self.return_to_inbox {
                // The application's notification card returns to the inbox it came from.
                self.return_to_inbox = None;
                self.load_inbox(false, window, cx);
                return true;
            }
            self.return_to_inbox = None;
            self.page = Page::Board;
            cx.notify();
            return true;
        }
        if let Some(table) = &self.table
            && matches!(self.page, Page::Board)
            && table.update(cx, |table, cx| table.dismiss_top(window, cx))
        {
            return true;
        }
        if self.return_to_my_work && matches!(self.page, Page::Board | Page::Loading | Page::Failed)
        {
            self.open_my_work(window, cx);
            return true;
        }
        if matches!(self.page, Page::Board | Page::Loading | Page::Failed)
            && self.return_to_mobile_browse(window, cx)
        {
            return true;
        }
        if self.quick_search_return
            && matches!(self.page, Page::Board | Page::Loading | Page::Failed)
        {
            self.open_quick_search(window, cx);
            return true;
        }
        if matches!(self.page, Page::Inbox) {
            // Back from Inbox closes search, then the swipe tray, then leaves the page.
            if self.inbox_search_open {
                self.inbox_search_open = false;
                self.inbox_search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                window.blur(cx);
                cx.notify();
                return true;
            }
            if self.inbox_swipe.borrow().is_dragging() || self.inbox_swipe.borrow().has_revealed() {
                self.inbox_swipe.borrow_mut().collapse();
                cx.notify();
                return true;
            }
        }
        if matches!(self.page, Page::Chats) && self.dismiss_chat(window, cx) {
            return true;
        }
        if matches!(self.page, Page::Activity)
            && let Some(table) = &self.table
            && let Some(panel) = table.read(cx).automation_panel.clone()
        {
            return panel.update(cx, |panel, cx| panel.dismiss(cx));
        }
        if matches!(self.page, Page::Inbox | Page::Activity | Page::Chats) {
            if matches!(self.page, Page::Chats | Page::Inbox) && !self.presentation.is_touch() {
                cx.emit(WorkspaceEvent::BoardChanged(self.destination));
            }
            let returns_to_item = matches!(self.page, Page::Activity)
                && self.item_screen.as_ref().is_some_and(|screen| {
                    let screen = screen.read(cx);
                    self.activity_target
                        .as_ref()
                        .is_some_and(|(board, item, _)| {
                            screen.board() == *board && *item == Some(screen.item())
                        })
                });
            self.generation += 1;
            self.requests.clear();
            self.pending = false;
            self.navigation
                .update(cx, |nav, cx| nav.set_busy(false, cx));
            self.message.clear();
            if returns_to_item {
                self.page = if self.presentation.is_touch() {
                    Page::Item
                } else {
                    Page::Board
                };
            } else if self.presentation.is_touch() && matches!(self.page, Page::Inbox | Page::Chats)
            {
                // Notifications is a tab, so Back returns to Home rather than
                // the last board the reader happened to open.
                self.open_home(cx);
                return true;
            } else if self.table.is_some() {
                self.page = Page::Board;
            } else if self.presentation.is_touch() {
                // Mobile leaves an auxiliary page for Home, never a desktop board list.
                self.open_home(cx);
                return true;
            } else {
                self.page = Page::List;
            }
            cx.notify();
            return true;
        }
        if self.destination.is_some() {
            self.navigate(None, window, cx);
            return true;
        }
        false
    }

    fn table_access_lost(&mut self, error: EditError, window: &mut Window, cx: &mut Context<Self>) {
        if self.global_search_open {
            self.search_document_request = None;
            self.global_search
                .update(cx, |search, cx| search.refresh_results(true, cx));
        }
        if error != EditError::Missing {
            self.fail(error, cx);
            return;
        }
        // A report from the screen being replaced cannot fail its destination.
        // The destination's own authorized read still decides whether it exists.
        if self.pending && matches!(self.page, Page::Loading) {
            return;
        }
        if self
            .table
            .as_ref()
            .is_some_and(|table| table.read(cx).deleting_active_view(cx))
        {
            // The accepted Delete operation selects Main through its normal path.
            return;
        }
        let Some(destination) = self
            .destination
            .filter(|destination| destination.view_id.is_some())
        else {
            self.fail(error, cx);
            return;
        };
        let generation = self.generation;
        let binding = self.session.clone();
        let executor = cx.background_executor().clone();
        self.requests
            .push(cx.spawn_in(window, async move |workspace, cx| {
                let catalog =
                    session::read_view_catalog(&binding, destination.board_id, &executor).await;
                let _ = workspace.update_in(cx, |workspace, window, cx| {
                    if workspace.generation != generation
                        || workspace.destination != Some(destination)
                    {
                        return;
                    }
                    match catalog {
                        Ok(catalog)
                            if !catalog
                                .views
                                .iter()
                                .any(|view| Some(view.id) == destination.view_id) =>
                        {
                            if let Some(main) = catalog.views.iter().find(|view| view.is_main) {
                                // Only an authorized catalogue proving that this view
                                // disappeared permits recovery to the board's Main table.
                                workspace.page = Page::Loading;
                                workspace.pending = false;
                                workspace.navigate(
                                    Some(BoardDestination::view(
                                        destination.board_id,
                                        Some(main.id),
                                    )),
                                    window,
                                    cx,
                                );
                            } else {
                                workspace.fail(EditError::Missing, cx);
                            }
                        }
                        Ok(_) => workspace.fail(EditError::Missing, cx),
                        Err(error) => workspace.fail(error, cx),
                    }
                });
            }));
    }

    fn fail(&mut self, error: EditError, cx: &mut Context<Self>) {
        self.pending = false;
        if matches!(error, EditError::SessionRejected) {
            cx.emit(WorkspaceEvent::SessionRejected);
        }
        self.message = match error {
            EditError::PermissionDenied | EditError::Missing => "Destination unavailable",
            _ => "Could not load. Try again.",
        }
        .into();
        self.page = Page::Failed;
        cx.notify();
    }

    fn begin_auxiliary(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) -> u64 {
        self.generation += 1;
        self.requests.clear();
        self.navigation.update(cx, |nav, cx| {
            nav.set_my_work_active(matches!(page, Page::MyWork), cx);
        });
        self.page = page;
        self.pending = true;
        self.message.clear();
        self.auxiliary_scroll.set_offset(Default::default());
        self.focus.focus(window, cx);
        self.navigation.update(cx, |nav, cx| nav.set_busy(true, cx));
        self.generation
    }

    fn finish_auxiliary(&mut self, cx: &mut Context<Self>) {
        self.pending = false;
        self.navigation
            .update(cx, |nav, cx| nav.set_busy(false, cx));
    }

    fn select_thread(
        &mut self,
        requested: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.presentation.is_touch() || !matches!(self.page, Page::Inbox) || !self.dont_miss {
            return;
        }
        let current = self.inbox_thread.as_ref().map(|(root, _)| *root);
        let cards = crate::inbox::conversations(
            self.inbox
                .as_ref()
                .map_or(&[], |i| i.notifications.as_slice()),
        );
        let Some((root, rows)) = cards
            .iter()
            .find(|(id, _)| Some(*id) == requested.or(current))
            .or_else(|| cards.first())
        else {
            self.inbox_thread = None;
            return;
        };
        if current == Some(*root) {
            if requested.is_none()
                && let Some((_, thread)) = &self.inbox_thread
            {
                thread.update(cx, |screen, cx| screen.reload(window, cx));
            }
            return;
        }
        let row = rows[0];
        let screen = cx.new(|cx| {
            let mut screen = ItemScreen::new(
                self.session.clone(),
                row.board_id,
                row.item_id,
                row.item_name.clone(),
                px(0.),
                window,
                cx,
            );
            screen.set_keyboard_occlusion(self.keyboard_occlusion, cx);
            screen.use_dont_miss_thread(*root, window, cx);
            screen
        });
        self.inbox_thread = Some((*root, screen));
        cx.notify();
    }

    fn sync_inbox(&mut self, delivered: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = delivered
            && !self.alert_candidates.contains(&id)
        {
            self.alert_candidates.push(id);
        }
        let services = self.services.clone();
        self.inbox_sync = Some(cx.spawn_in(window, async move |view, cx| {
            // Coalesce a committed delivery sweep and let an in-flight save finish.
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(180))
                    .await;
                let Ok(busy) = view.update(cx, |v, _| {
                    v.write_pending || (matches!(v.page, Page::Inbox) && v.pending)
                }) else {
                    return;
                };
                if !busy {
                    break;
                }
            }
            let Ok((depth, all, candidates, generation)) = view.update(cx, |v, _| {
                (
                    v.inbox.as_ref().map_or(0, |i| i.notifications.len()),
                    v.dont_miss && matches!(v.page, Page::Inbox) || matches!(v.page, Page::Home),
                    v.alert_candidates.clone(),
                    v.generation,
                )
            }) else {
                return;
            };
            let mut result = Self::fetch_inbox(&*services, depth, all).await;
            if matches!(result, Err(EditError::Transport)) {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                result = Self::fetch_inbox(&*services, depth, all).await;
            }
            let settings = if candidates.is_empty() {
                None
            } else {
                services.notification_settings().await.ok()
            };
            let Ok(ids) = view.update_in(cx, |v, w, cx| {
                v.alert_candidates.clear();
                let inbox = match result {
                    Ok(inbox) => inbox,
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            cx.emit(WorkspaceEvent::SessionRejected);
                        }
                        if matches!(v.page, Page::Inbox) && !v.pending {
                            v.message = "Could not refresh notifications. Try again.".into();
                            cx.notify();
                        }
                        return Vec::new();
                    }
                };
                if let Some(settings) = &settings {
                    let visibility = if w.is_window_active() {
                        crate::notification_policy::AppVisibility::Foreground
                    } else {
                        crate::notification_policy::AppVisibility::Background
                    };
                    for row in crate::notification_policy::alert_rows(
                        &inbox,
                        &candidates,
                        settings,
                        visibility,
                    ) {
                        services.connected_alert(row);
                    }
                }
                if v.write_pending
                    || (matches!(v.page, Page::Inbox) && (v.pending || v.generation != generation))
                {
                    return Vec::new();
                }
                let ids = if matches!(v.page, Page::Inbox) && !v.dont_miss {
                    inbox
                        .notifications
                        .iter()
                        .filter(|r| r.seen_at.is_none() && r.read_at.is_none())
                        .map(|r| r.id)
                        .collect()
                } else {
                    Vec::new()
                };
                if let Some(home) = &mut v.home {
                    home.unread = inbox.unread;
                }
                v.inbox = Some(inbox);
                v.select_thread(None, w, cx);
                cx.notify();
                ids
            }) else {
                return;
            };
            for ids in ids.chunks(100) {
                let _ = services.mark_seen(ids.to_vec()).await;
            }
        }));
    }

    async fn fetch_inbox(
        services: &dyn WorkspaceTransport,
        target: usize,
        all: bool,
    ) -> Result<NotificationInbox, EditError> {
        let mut inbox = services.notifications().await?;
        while inbox.has_more && (all || inbox.notifications.len() < target) {
            let Some(last) = inbox.notifications.last() else {
                break;
            };
            let next = services.notifications_before(Some(last.id)).await?;
            inbox.has_more = next.has_more && !next.notifications.is_empty();
            inbox.notifications.extend(next.notifications);
        }
        Ok(inbox)
    }

    pub fn activate_notification(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.write_pending {
            return;
        }
        let services = self.services.clone();
        let generation = self.generation;
        self.requests
            .push(cx.spawn_in(window, async move |view, cx| {
                let result = async {
                    let mut page = services.notifications().await?;
                    loop {
                        if let Some(row) = page.notifications.iter().find(|r| r.id == id) {
                            services
                                .notification_action(NotificationAction::Read { id, read: true })
                                .await?;
                            break Ok(row.clone());
                        }
                        if !page.has_more {
                            break Err(EditError::Missing);
                        }
                        let cursor = page.notifications.last().ok_or(EditError::Missing)?.id;
                        page = services.notifications_before(Some(cursor)).await?;
                    }
                }
                .await;
                _ = view.update_in(cx, |v, w, cx| {
                    if v.generation != generation || v.write_pending {
                        return;
                    }
                    match result {
                        Ok(row) => {
                            v.pending = false;
                            w.activate_window();
                            v.dont_miss = false;
                            v.return_to_inbox = Some((row.board_id, row.item_id));
                            v.navigate_linked_item(
                                BoardDestination::board(row.board_id),
                                row.item_id,
                                row.item_name,
                                ItemPanelFocus {
                                    post_id: row.dont_miss_root,
                                    tab: None,
                                },
                                w,
                                cx,
                            );
                        }
                        Err(e) => v.fail(e, cx),
                    }
                });
            }));
    }

    pub fn open_notification_address(
        &mut self,
        dont_miss: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.write_pending {
            return;
        }
        if matches!(self.page, Page::Loading) {
            self.pending = false;
        }
        if dont_miss {
            self.open_dont_miss(window, cx);
        } else {
            self.open_inbox(window, cx);
        }
    }

    fn open_dont_miss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        self.dont_miss = true;
        self.load_inbox(false, window, cx);
    }

    fn dont_miss_action(
        &mut self,
        action: crate::inbox::DontMissAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::inbox::DontMissAction;
        if matches!(action, DontMissAction::Close) {
            self.back(window, cx);
            return;
        }
        if self.pending {
            return;
        }
        let rows = self.inbox.iter().flat_map(|inbox| &inbox.notifications);
        let (ids, undo) = match action {
            DontMissAction::Select(root) => return self.select_thread(Some(root), window, cx),
            DontMissAction::Open(root) => {
                if let Some(row) = rows
                    .into_iter()
                    .find(|row| row.dont_miss_root == Some(root))
                    .cloned()
                {
                    self.return_to_inbox = Some((row.board_id, row.item_id));
                    self.navigate_linked_item(
                        BoardDestination::board(row.board_id),
                        row.item_id,
                        row.item_name,
                        ItemPanelFocus {
                            post_id: Some(root),
                            tab: None,
                        },
                        window,
                        cx,
                    );
                }
                return;
            }
            DontMissAction::Read(root) => (
                rows.filter(|row| row.dont_miss_root == Some(root) && row.read_at.is_none())
                    .take(100)
                    .map(|row| row.id)
                    .collect::<Vec<_>>(),
                None,
            ),
            DontMissAction::Undo => {
                let Some((ids, token)) = self.dont_miss_undo.clone() else {
                    return;
                };
                (ids, Some(token))
            }
            DontMissAction::Refresh => return self.open_dont_miss(window, cx),
            DontMissAction::Close => return,
        };
        if ids.is_empty() {
            return;
        }
        self.pending = true;
        self.write_pending = true;
        let services = self.services.clone();
        self.requests
            .push(cx.spawn_in(window, async move |view, cx| {
                let result = services
                    .read_notification_batch(ids.clone(), undo.clone())
                    .await;
                _ = view.update_in(cx, |view, w, cx| {
                    view.write_pending = false;
                    view.finish_auxiliary(cx);
                    match result {
                        Ok(token) => {
                            view.dont_miss_undo = undo.is_none().then_some((ids, token));
                            view.open_dont_miss(w, cx);
                        }
                        Err(error) => {
                            if matches!(error, EditError::SessionRejected) {
                                cx.emit(WorkspaceEvent::SessionRejected);
                            }
                            view.message =
                                "Could not update these notifications. Refresh to try again."
                                    .into();
                        }
                    }
                    cx.notify();
                });
            }));
        cx.notify();
    }

    fn open_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        self.dont_miss = false;
        self.load_inbox(false, window, cx);
    }

    fn load_inbox(&mut self, more: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        let dont_miss = self.dont_miss;
        let depth = self.inbox.as_ref().map_or(0, |i| i.notifications.len());
        let target = if more { depth + 1 } else { depth };
        self.inbox_swipe.borrow_mut().collapse();
        let opening = !matches!(self.page, Page::Inbox);
        let generation = self.begin_auxiliary(Page::Inbox, window, cx);
        if opening || !self.presentation.is_touch() {
            cx.emit(WorkspaceEvent::NotificationsOpened(dont_miss));
        }
        let services = self.services.clone();
        self.requests
            .push(cx.spawn_in(window, async move |view, cx| {
                let mut result = Self::fetch_inbox(&*services, target, dont_miss).await;
                if !dont_miss && let Ok(inbox) = &result {
                    let ids = inbox
                        .notifications
                        .iter()
                        .filter(|row| row.read_at.is_none() && row.seen_at.is_none())
                        .map(|row| row.id)
                        .collect::<Vec<_>>();
                    for batch in ids.chunks(100) {
                        if let Err(error) = services.mark_seen(batch.to_vec()).await {
                            result = Err(error);
                            break;
                        }
                    }
                }
                _ = view.update_in(cx, |view, w, cx| {
                    if view.generation != generation || !matches!(view.page, Page::Inbox) {
                        return;
                    }
                    view.finish_auxiliary(cx);
                    match result {
                        Ok(inbox) => {
                            // Keep the bell count independent of grouped Don't Miss threads.
                            if let Some(home) = &mut view.home {
                                home.unread = inbox.unread;
                            }
                            view.inbox = Some(inbox);
                            view.select_thread(None, w, cx);
                        }
                        Err(error) => {
                            if matches!(error, EditError::SessionRejected) {
                                cx.emit(WorkspaceEvent::SessionRejected);
                            }
                            // Keep the inbox mounted so the user can retry the
                            // same read instead of being sent back to the board
                            // by the generic destination retry.
                            view.message = "Could not load notifications. Try again.".into();
                        }
                    }
                    cx.notify();
                });
            }));
        cx.notify();
    }

    fn notification_action(
        &mut self,
        action: NotificationAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending || !matches!(self.page, Page::Inbox) {
            return;
        }
        let generation = self.generation;
        let services = self.services.clone();
        self.pending = true;
        self.write_pending = true;
        self.requests
            .push(cx.spawn_in(window, async move |view, cx| {
                let result = services.notification_action(action).await;
                _ = view.update_in(cx, |view, w, cx| {
                    if view.generation != generation || !matches!(view.page, Page::Inbox) {
                        return;
                    }
                    view.write_pending = false;
                    view.finish_auxiliary(cx);
                    match result {
                        Ok(()) => {
                            if let NotificationAction::Open { board, item, .. } = action {
                                view.return_to_inbox = Some((board, item));
                                if view.presentation.is_touch() {
                                    view.navigate_to(
                                        Some(BoardDestination::board(board)),
                                        Some(item),
                                        w,
                                        cx,
                                    );
                                } else {
                                    view.navigate_linked_item(
                                        BoardDestination::board(board),
                                        item,
                                        String::new(),
                                        ItemPanelFocus::default(),
                                        w,
                                        cx,
                                    );
                                }
                            } else {
                                view.open_inbox(w, cx);
                            }
                        }
                        Err(error) => {
                            if matches!(error, EditError::SessionRejected) {
                                cx.emit(WorkspaceEvent::SessionRejected);
                            }
                            view.message = "Could not update notifications. Try again.".into();
                        }
                    }
                    cx.notify();
                });
            }));
        cx.notify();
    }

    pub(crate) fn open_activity(
        &mut self,
        board: Uuid,
        item: Option<Uuid>,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(cx) {
            return;
        }
        if let Some(item) = item {
            if self.presentation.is_touch() {
                self.open_item(board, item, title, window, cx);
            } else {
                self.open_linked_item(board, item, title, window, cx);
            }
            if let Some(screen) = &self.item_screen
                && screen.read(cx).board() == board
                && screen.read(cx).item() == item
            {
                screen.update(cx, |screen, cx| screen.open_activity(window, cx));
            }
            return;
        }
        self.begin_auxiliary(Page::Activity, window, cx);
        self.activity = ActivityContent::default();
        self.activity_query
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.activity_target = Some((board, item, title));
        self.load_activity(crate::activity::Read::Reset, window, cx);
    }

    fn load_activity(
        &mut self,
        read: crate::activity::Read,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::activity::Read;
        let Some((board, None, _)) = self.activity_target.clone() else {
            return;
        };
        if !matches!(self.page, Page::Activity) {
            return;
        }
        let generation = self.generation;
        let services = self.services.clone();
        let mut query = self.activity.query.clone();
        if read == Read::Reset {
            self.activity.updates.clear();
            self.activity.page.entries.clear();
            self.activity.page.has_more = false;
            self.auxiliary_scroll.set_offset(Default::default());
        }
        let loaded = self.activity.page.entries.len() as u32;
        let until = if read == Read::Refresh {
            loaded.saturating_sub(1) / 50 * 50
        } else {
            0
        };
        query.offset = if read == Read::More { loaded } else { 0 };
        self.activity.error = None;
        self.activity.request = Some(cx.spawn_in(w, async move |owner, cx| {
            let result = async {
                let mut page = services.board_log(board, query.clone()).await?;
                while page.has_more && !page.entries.is_empty() && query.offset < until {
                    query.offset = page.entries.len() as u32;
                    let next = services.board_log(board, query.clone()).await?;
                    page.has_more = next.has_more && !next.entries.is_empty();
                    page.entries.extend(next.entries);
                }
                Ok::<_, EditError>(page)
            }
            .await;
            _ = owner.update_in(cx, |v, w, cx| {
                if generation != v.generation || !matches!(v.page, Page::Activity) {
                    return;
                }
                v.finish_auxiliary(cx);
                v.activity.request = None;
                match result {
                    Ok(page) => {
                        v.activity.accept(page, read);
                        v.sync_activity_updates(board, w, cx);
                    }
                    Err(EditError::SessionRejected) => cx.emit(WorkspaceEvent::SessionRejected),
                    Err(
                        EditError::PermissionDenied
                        | EditError::AccessUnavailable
                        | EditError::Missing,
                    ) => {
                        v.activity.page = BoardLogPage::default();
                        v.activity.updates.clear();
                        v.activity.preview = None;
                        v.activity.error = Some(Read::Reset);
                    }
                    Err(_) => v.activity.error = Some(read),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn sync_activity_updates(&mut self, board: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        use crate::item::updates::{Updates, UpdatesEvent};
        let page = &self.activity.page;
        let board_name = self
            .boards
            .iter()
            .find(|b| b.id == board)
            .map_or("Board", |b| b.name.as_str());
        let cards = &mut self.activity.updates;
        cards.retain(|id, _| {
            page.entries
                .iter()
                .any(|row| row.post.as_ref().is_some_and(|p| p.id == *id))
        });
        for row in &page.entries {
            let (Some(post), Some(item)) = (&row.post, row.item_id) else {
                continue;
            };
            let (updates, _) = cards.entry(post.id).or_insert_with(|| {
                let updates = cx.new(|cx| Updates::new(self.session.clone(), board, item, w, cx));
                let name = row.item_name.clone();
                let subscription = cx.subscribe_in(&updates, w, move |v, _, event, w, cx| {
                    if !matches!(v.page, Page::Activity) {
                        return;
                    }
                    match event {
                        UpdatesEvent::OpenFile(file) => {
                            let page = &v.activity.page;
                            let cell = cx.new(|cx| {
                                crate::groups::files::FilesCell::new_item(
                                    v.session.clone(),
                                    page.actor_id,
                                    board,
                                    item,
                                    &name,
                                    w,
                                    cx,
                                )
                            });
                            cell.update(cx, |cell, cx| {
                                cell.configure(v.presentation, page.can_write, false, cx);
                                cell.open_file(file, w, cx);
                            });
                            v.activity.preview = Some(cell);
                        }
                        UpdatesEvent::OpenPost(post) => {
                            v.back(w, cx);
                            v.navigate_linked_item(
                                v.destination
                                    .filter(|d| d.board_id == board)
                                    .unwrap_or_else(|| BoardDestination::board(board)),
                                item,
                                name.clone(),
                                ItemPanelFocus {
                                    post_id: Some(*post),
                                    tab: None,
                                },
                                w,
                                cx,
                            );
                        }
                        UpdatesEvent::PostAccepted | UpdatesEvent::PostScheduled => {
                            v.load_activity(crate::activity::Read::Refresh, w, cx);
                        }
                        UpdatesEvent::OpenScheduled
                        | UpdatesEvent::CloseLinked
                        | UpdatesEvent::DocumentChanged => {}
                    }
                });
                (updates, subscription)
            });
            updates.update(cx, |view, cx| {
                view.board_log_card(post, row, page, board_name, w, cx)
            });
        }
    }

    fn activity_action(
        &mut self,
        action: crate::activity::Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::activity::{Action, Read};
        let Some((board, None, _)) = self.activity_target.clone() else {
            return;
        };
        if !matches!(self.page, Page::Activity) {
            return;
        }
        match action {
            Action::Read(read) => self.load_activity(read, w, cx),
            Action::Filter(query) => {
                if query.search != self.activity.query.search
                    || query.tab != self.activity.query.tab
                {
                    self.activity_query
                        .update(cx, |input, cx| input.set_value(query.search.clone(), w, cx));
                }
                if query == BoardLogQuery::default() || query.tab != self.activity.query.tab {
                    self.activity.controls = "";
                }
                self.activity.query = query;
                self.activity.notice.clear();
                self.load_activity(Read::Reset, w, cx);
            }
            Action::Controls(key) => {
                self.activity.controls = if self.activity.controls == key {
                    ""
                } else {
                    key
                };
            }
            Action::Search => {
                self.activity.search_open = !self.activity.search_open;
                if self.activity.search_open {
                    self.activity_query
                        .update(cx, |input, cx| input.focus(w, cx));
                }
            }
            Action::Close => {
                self.back(w, cx);
            }
            Action::Item(item, title) => {
                self.back(w, cx);
                self.open_linked_item(board, item, title, w, cx);
            }
            Action::Undo(id) => {
                if self.activity.undoing.is_some() {
                    return;
                }
                self.activity.undoing = Some(id);
                self.activity.notice.clear();
                let generation = self.generation;
                let work = self.services.undo_board_log(board, id);
                self.requests.push(cx.spawn_in(w, async move |owner, cx| {
                    let result = work.await;
                    _ = owner.update_in(cx, |v, w, cx| {
                        if generation != v.generation || !matches!(v.page, Page::Activity) {
                            return;
                        }
                        v.activity.undoing = None;
                        match result {
                            Ok(()) => v.activity.notice = "Change undone.".into(),
                            Err(EditError::SessionRejected) => {
                                cx.emit(WorkspaceEvent::SessionRejected);
                                return;
                            }
                            Err(_) => {
                                v.activity.notice =
                                    "Could not undo the change. Check the latest activity.".into()
                            }
                        }
                        v.load_activity(Read::Refresh, w, cx);
                    });
                }));
            }
            Action::Export => {
                if self.activity.exporting {
                    return;
                }
                let mut query = self.activity.query.clone();
                query.search = self.activity_query.read(cx).value().trim().to_string();
                let work = self.services.export_board_log(board, query, cx);
                let generation = self.generation;
                self.activity.exporting = true;
                self.activity.notice.clear();
                self.requests.push(cx.spawn_in(w, async move |owner, cx| {
                    let result = work.await;
                    _ = owner.update(cx, |v, cx| {
                        if generation != v.generation || !matches!(v.page, Page::Activity) {
                            return;
                        }
                        v.activity.exporting = false;
                        v.activity.notice = match result {
                            Ok(message) => message,
                            Err(EditError::SessionRejected) => {
                                cx.emit(WorkspaceEvent::SessionRejected);
                                return;
                            }
                            Err(_) => {
                                "Could not export activity. Narrow the filters and try again."
                                    .into()
                            }
                        };
                        cx.notify();
                    });
                }));
            }
        }
        cx.notify();
    }
    fn button(&self, id: &'static str, label: &'static str, cx: &App) -> Button {
        let button = Button::new(id).label(label).disabled(self.is_busy(cx));
        if self.presentation.is_touch() {
            button.large()
        } else {
            button.small().ghost()
        }
    }

    fn board_header_actions(
        &self,
        table: &Entity<Table>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        use board_organization::BoardHeadingAction;
        use gpui_kit::assets::IconName;
        let board = self.destination.map(|d| d.board_id);
        let activity = Button::new("board-activity")
            .ghost()
            .accessibility_label("View activity log")
            .tooltip("View activity log")
            .disabled(self.is_busy(cx))
            .when(self.board_viewers.is_empty(), |button| {
                button.icon(IconName::Activity)
            })
            .when(!self.board_viewers.is_empty(), |button| {
                button.child(
                    div()
                        .flex()
                        .items_center()
                        .children(self.board_viewers.iter().enumerate().map(
                            |(index, (id, name))| {
                                div()
                                    .size(px(26.))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(cx.theme().background)
                                    .when(index > 0, |badge| badge.ml(px(-7.)))
                                    .child(table.read(cx).viewer_badge(id, name))
                            },
                        ))
                        .when(!self.viewer_overflow.is_empty(), |row| {
                            row.child(
                                div()
                                    .size(px(26.))
                                    .ml(px(-7.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(cx.theme().background)
                                    .bg(cx.theme().muted)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .child(self.viewer_overflow.clone()),
                            )
                        }),
                )
            })
            .on_click(cx.listener(move |v, _, w, cx| {
                v.run_board_heading_action(BoardHeadingAction::ActivityLog, board, w, cx)
            }));
        div()
            .id("board-header-actions")
            .flex()
            .flex_wrap()
            .min_w_0()
            .items_center()
            .gap_2()
            .when(!compact, |actions| {
                actions
                    .child(
                        Button::new("board-integrate")
                            .label("Integrate")
                            .icon(IconName::Unplug)
                            .ghost()
                            .disabled(self.is_busy(cx))
                            .on_click(cx.listener(move |v, _, w, cx| {
                                v.run_board_heading_action(
                                    BoardHeadingAction::Integrate,
                                    board,
                                    w,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        table
                            .update(cx, |table, cx| table.automation_button(cx))
                            .ghost(),
                    )
            })
            .child(activity)
            .child(
                Button::new("share")
                    .label("Share")
                    .disabled(self.is_busy(cx))
                    .on_click(cx.listener(|v, _, w, cx| v.share_board(w, cx))),
            )
    }

    fn share_board(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(destination) = self.destination else {
            return;
        };
        let board = destination.board_id;
        let name = self
            .boards
            .iter()
            .find(|b| b.id == board)
            .map_or_else(|| "Board".to_owned(), |b| b.name.clone());
        let mut links = vec![("Board".to_owned(), self.services.board_link(board))];
        if let Some(view) = destination.view_id {
            let label = self
                .table
                .as_ref()
                .map(|t| t.read(cx).view_label())
                .filter(|label| !label.is_empty())
                .unwrap_or("Current view");
            links.push((label.to_owned(), self.session.view_link(board, Some(view))));
        }
        let windows = self.services.has_secondary_windows();
        let feedback = cx.new(|_| crate::item::ShareCopy::Idle);
        let fields = links
            .into_iter()
            .enumerate()
            .map(|(index, (label, url))| {
                let owner = cx.weak_entity();
                let target = if index == 0 {
                    BoardDestination::board(board)
                } else {
                    destination
                };
                let open: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
                    let _ = owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::OpenWindow(target)));
                });
                crate::item::ShareLink::board(
                    self.session.clone(),
                    label,
                    url,
                    index != 0,
                    feedback.clone(),
                    windows.then_some(open),
                    w,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        let first = fields[0].clone();
        let owner = cx.weak_entity();
        self.share = true;
        w.open_dialog(cx, move |dialog, window, cx| {
            let close = owner.clone();
            let width = (window.viewport_size().width - px(24.)).clamp(px(0.), px(620.));
            let actions = fields.clone();
            dialog.title(div().w_full().text_size(px(20.)).font_weight(FontWeight::BOLD)
                .pb(px(20.)).border_b_1().border_color(cx.theme().border).child("Share board"))
                .centered().w(width).p_6()
                .on_ok(move |_, window, cx| {
                    for link in &actions {
                        if link.update(cx, |link, cx| link.confirm_board_action(window, cx)) {
                            break;
                        }
                    }
                    false
                })
                .on_close(move |_, _, cx| {
                    let _ = close.update(cx, |s, cx| {
                        s.share = false;
                        cx.notify();
                    });
                })
                .child(div().id("board-share-body").flex().flex_col().gap_4().min_w_0()
                    .text_size(px(14.)).line_height(gpui_kit::relative(1.5)).pt_2()
                    .max_h((window.viewport_size().height - px(160.)).max(px(80.)))
                    .overflow_y_scroll()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                    .child(div().pb_4().child("Recipients need access to this resource in Boardcraft to open the link."))
                    .children(fields.iter().cloned()))
        });
        // Focusing a read-only input still raises Android's keyboard over the view link.
        if !self.presentation.is_touch() {
            first.update(cx, |link, cx| link.select_address(w, cx));
        }
    }

    /// The mobile application's board bar: back, title, overflow. Search moves to the dock.
    fn mobile_board_bar(&self, title: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let board_actions = self
            .table
            .as_ref()
            .is_some_and(|table| !table.read(cx).is_name_only());
        div()
            .id("mobile-board-top-bar")
            .test_support()
            .flex_shrink_0()
            .pt(self.safe_top)
            .bg(cx.theme().background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    // Mobile top row height below the platform safe area.
                    .h(rems(4.))
                    .pl_1()
                    .pr_3()
                    .child(
                        Button::new("mobile-board-back")
                            .label("←")
                            .large()
                            .ghost()
                            .p_0()
                            .size(rems(2.75))
                            .accessibility_label("Back")
                            .on_click(cx.listener(|v, _, w, cx| {
                                if let Some(table) = &v.table
                                    && table.update(cx, |table, cx| {
                                        table.prepare_map_navigation_back(w, cx)
                                    })
                                {
                                    v.back(w, cx);
                                    return;
                                }
                                if let Some(table) = &v.table
                                    && table
                                        .update(cx, |table, cx| table.dismiss_map_overlay(w, cx))
                                {
                                    return;
                                }
                                v.navigate(None, w, cx);
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child(title.to_owned()),
                    )
                    .child(
                        Button::new("mobile-board-more")
                            .icon(gpui_kit::assets::IconName::Ellipsis)
                            .large()
                            .ghost()
                            .p_0()
                            .size(rems(2.75))
                            .rounded(px(14.))
                            .bg(cx.theme().muted)
                            .accessibility_label("Board options")
                            .dropdown_menu(move |menu, _, _| {
                                let actions = weak.clone();
                                let share = weak.clone();
                                let reload = weak.clone();
                                menu.when(board_actions, |menu| {
                                    menu.item(PopupMenuItem::new("Board actions").on_click(
                                        move |_, w, cx| {
                                            let _ = actions.update(cx, |view, cx| {
                                                view.open_mobile_board_actions(w, cx)
                                            });
                                        },
                                    ))
                                })
                                .item(PopupMenuItem::new("Share").on_click(move |_, w, cx| {
                                    let _ = share.update(cx, |v, cx| v.share_board(w, cx));
                                }))
                                .item(
                                    PopupMenuItem::new("Reload board").on_click(move |_, w, cx| {
                                        let _ = reload.update(cx, |v, cx| v.refresh(w, cx));
                                    }),
                                )
                            }),
                    ),
            )
    }

    fn open_mobile_board_actions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self
            .table
            .as_ref()
            .filter(|table| !table.read(cx).is_name_only())
        else {
            return;
        };
        let can_import = table.read(cx).item_import_source().is_some();
        let table = table.downgrade();
        let weak = cx.weak_entity();
        let board = self.destination.map(|destination| destination.board_id);
        let owner = self.is_owner();
        w.open_dialog(cx, move |dialog, _, cx| {
            let can_add_group = table
                .upgrade()
                .is_some_and(|table| table.read(cx).can_add_group());
            let add_group = table.clone();
            let mut list = div().flex().flex_col().gap_1().child(
                Button::new("mobile-board-actions-add-group")
                    .label("Add group")
                    .large()
                    .ghost()
                    .w_full()
                    .justify_start()
                    .disabled(!can_add_group)
                    .on_click(move |_, w, cx| {
                        w.close_dialog(cx);
                        let _ = add_group.update(cx, |table, cx| table.open_add_group(w, cx));
                    }),
            );
            let automate = table.clone();
            list = list.child(
                Button::new("mobile-board-actions-automations")
                    .label("Automations")
                    .large()
                    .ghost()
                    .w_full()
                    .justify_start()
                    .on_click(move |_, w, cx| {
                        w.close_dialog(cx);
                        let _ = automate.update(cx, |table, cx| table.open_automation(w, cx));
                    }),
            );
            for action in board_organization::BoardHeadingAction::ALL {
                let weak = weak.clone();
                list = list.child(
                    Button::new(action.mobile_id())
                        .label(action.label())
                        .large()
                        .ghost()
                        .w_full()
                        .justify_start()
                        .disabled(action.disabled(owner, can_import, board.is_some()))
                        .on_click(move |_, w, cx| {
                            w.close_dialog(cx);
                            let _ = weak.update(cx, |view, cx| {
                                view.run_board_heading_action(action, board, w, cx)
                            });
                        }),
                );
            }
            dialog.title("Board actions").centered().child(list)
        });
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.try_pending_board_import(window, cx);
        let safe_top = self.safe_top;
        let touch = self.presentation.is_touch();
        let name_only = self
            .table
            .as_ref()
            .is_some_and(|table| table.read(cx).is_name_only());
        let mut content = div()
            .id("workspace-content")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .when(
                touch && matches!(self.page, Page::Loading | Page::Failed),
                |page| page.pt(safe_top).pb(self.safe_bottom.max(px(16.))),
            );
        let mut body = div().flex().flex_col().gap_3().min_w_0();
        let mut body_owns_scroll = false;
        let palette = self
            .settings
            .theme
            .as_ref()
            .map(|state| &state.palette)
            .or_else(|| self.home.as_ref().map(|home| &home.theme))
            .map(home::Palette::from_server)
            .unwrap_or_else(|| home::Palette::from_theme(cx));
        #[cfg(windows)]
        {
            self.board_bounds.set(None);
            if !touch && matches!(self.page, Page::Board) && self.table.is_some() {
                let area = self.board_bounds.clone();
                content = content.on_prepaint(move |bounds, _, _| area.set(Some(bounds)));
            }
        }
        match self.page {
            Page::Board => {
                let title = self
                    .destination
                    .and_then(|destination| {
                        self.boards
                            .iter()
                            .find(|board| board.id == destination.board_id)
                    })
                    .map_or("Board", |board| board.name.as_str());
                if touch {
                    // Mobile board: one native bar and shared view row over the
                    // shared table; the desktop title row, tabs and toolbar stay off.
                    content = content.child(self.mobile_board_bar(title, cx));
                    if !name_only && let Some(table) = &self.table {
                        let can_add = table.read(cx).is_editable();
                        let label = table.read(cx).view_label().to_owned();
                        let views = table.clone();
                        let add = table.clone();
                        // The board paints with the shared theme; the row must
                        // match the page it sits on, not the Home palette.
                        content = content.child(
                            BoardViewRow::new(label, home::Palette::from_theme(cx))
                                .can_add(can_add)
                                .on_views(move |w, cx| {
                                    views.update(cx, |table, cx| table.open_views(w, cx));
                                })
                                .on_add(move |w, cx| {
                                    add.update(cx, |table, cx| table.add_view(w, cx));
                                }),
                        );
                    }
                    content = content.children(self.table.clone());
                } else {
                    let mut header = BoardHeader::new(title.to_owned());
                    if !name_only && let Some(table) = &self.table {
                        header = header.title_action(self.board_actions_menu(cx)).actions(
                            self.board_header_actions(
                                table,
                                window.viewport_size().width <= px(700.),
                                cx,
                            ),
                        );
                    }
                    let (left, _) = crate::board_chrome::board_content_insets(self.presentation);
                    let mut heading = div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .pl(rems(left))
                        .child(div().pr(rems(left)).child(header));
                    if !name_only && let Some(table) = &self.table {
                        heading = heading.child(
                            table.update(cx, |table, cx| table.desktop_view_navigation(window, cx)),
                        );
                    }
                    content = content
                        .child(heading)
                        .children(self.table.clone())
                        .children(self.item_screen.as_ref().map(|screen| {
                            let available = screen.read(cx).pane_available();
                            let owner = screen.downgrade();
                            div()
                                .absolute()
                                .right_0()
                                .top_0()
                                .bottom_0()
                                .w_full()
                                .on_prepaint(move |bounds, _, cx| {
                                    if available.replace(bounds.size.width) != bounds.size.width {
                                        cx.defer(move |cx| {
                                            let _ = owner.update(cx, |_, cx| {
                                                cx.emit(ItemScreenEvent::PaneResized);
                                                cx.notify();
                                            });
                                        });
                                    }
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .right_0()
                                        .top_0()
                                        .bottom_0()
                                        .w(screen.read(cx).pane_width(window))
                                        .max_w_full()
                                        .occlude()
                                        .child(screen.clone()),
                                )
                        }));
                }
            }
            Page::Item => {
                // The item screen owns its own safe area, scrolling and header.
                body_owns_scroll = true;
                content = content.children(self.item_screen.clone());
            }
            Page::Home => {
                let weak = cx.weak_entity();
                body_owns_scroll = true;
                body = body.flex_1().min_h_0().child(
                    HomeContent::new(
                        self.home.clone().map(|mut home| {
                            if let Some(inbox) = &self.inbox {
                                home.unread = inbox
                                    .notifications
                                    .iter()
                                    .filter(|row| row.read_at.is_none())
                                    .filter_map(|row| row.dont_miss_root)
                                    .collect::<std::collections::HashSet<_>>()
                                    .len() as i64;
                            }
                            home
                        }),
                        self.session.local_clock().map(|(hour, _, _)| hour),
                    )
                    .picture(self.account_picture(44.))
                    .loading(self.home_loading && (self.home.is_none() || self.home_progress))
                    .top_inset(safe_top)
                    .message(self.home_message.clone())
                    .retry_favorite(self.home_failed_favorite.is_some())
                    .saving_favorite(self.home_saving_favorite)
                    .scroll(self.home_scroll.clone())
                    .on_action(move |action, w, cx| {
                        _ = weak.update(cx, |view, cx| match action {
                            HomeAction::OpenBoard(board) => {
                                view.navigate(Some(BoardDestination::board(*board)), w, cx)
                            }
                            HomeAction::OpenWorkspace(workspace) => view.open_mobile_workspace(
                                *workspace,
                                None,
                                mobile_browse::Origin::Home,
                                w,
                                cx,
                            ),
                            HomeAction::BrowseWorkspaces | HomeAction::SearchWorkspaces => view
                                .open_mobile_browse(
                                    mobile_browse::Section::Workspaces,
                                    mobile_browse::Origin::Home,
                                    matches!(action, HomeAction::SearchWorkspaces),
                                    w,
                                    cx,
                                ),
                            HomeAction::BrowseFavorites => view.open_mobile_browse(
                                mobile_browse::Section::Favorites,
                                mobile_browse::Origin::Home,
                                false,
                                w,
                                cx,
                            ),
                            HomeAction::DontMiss => view.open_dont_miss(w, cx),
                            HomeAction::OpenSettings => view.open_settings(w, cx),
                            HomeAction::QuickSearch => view.open_quick_search(w, cx),
                            HomeAction::ToggleFavorite { board, favorite } => {
                                view.toggle_home_favorite(*board, *favorite, cx)
                            }
                            HomeAction::Retry => view.retry_home(cx),
                        });
                    }),
                );
            }
            Page::QuickSearch => {
                body_owns_scroll = true;
                body = body
                    .flex_1()
                    .min_h_0()
                    .pt(safe_top)
                    .children(self.quick_search.clone());
            }
            Page::MobileBrowse => {
                body_owns_scroll = true;
                body = body
                    .flex_1()
                    .min_h_0()
                    .child(self.render_mobile_browse(window, cx));
            }
            Page::AppSettings => {
                let palette = self
                    .settings
                    .theme
                    .as_ref()
                    .map(|theme| home::Palette::from_server(&theme.palette))
                    .unwrap_or(palette);
                let weak = cx.weak_entity();
                body_owns_scroll = true;
                body = body.flex_1().min_h_0().child(
                    SettingsContent::new(
                        self.settings.clone(),
                        palette,
                        safe_top,
                        self.services.server_label(),
                        self.settings_email.clone(),
                        self.auxiliary_scroll.clone(),
                    )
                    .profile_title_input(self.settings_title.clone())
                    .on_event(move |event, window, cx| {
                        _ = weak.update(cx, |view, cx| view.settings_event(event, window, cx));
                    }),
                );
            }
            Page::List => {
                body = body.child(BoardHeader::new("Boards"));
                for board in &self.boards {
                    let id = board.id;
                    body = body.child(
                        Button::new(SharedString::from(format!("board-{id}")))
                            .label(board.name.clone())
                            .on_click(cx.listener(move |v, _, w, cx| {
                                v.navigate(Some(BoardDestination::board(id)), w, cx)
                            })),
                    );
                }
                if self.boards.is_empty() {
                    body = body.child(Label::new("No boards"));
                }
                body = body.child(
                    self.button("refresh", "Refresh", cx)
                        .on_click(cx.listener(|v, _, w, cx| v.refresh(w, cx))),
                );
            }
            Page::ManageWorkspace => {
                body_owns_scroll = true;
                body = body
                    .flex_1()
                    .min_h_0()
                    .child(self.render_manage_workspace(window, cx));
            }
            Page::WorkspaceDirectory => {
                body_owns_scroll = true;
                body = body
                    .flex_1()
                    .min_h_0()
                    .child(self.render_workspace_directory(window, cx));
            }
            Page::Chats => {
                body_owns_scroll = true;
                body = body
                    .flex_1()
                    .min_h_0()
                    .when(touch, |b| {
                        b.pt(safe_top).pb(if self.chats.directory() {
                            px(84.)
                        } else {
                            self.safe_bottom
                        })
                    })
                    .child(self.render_chats(cx));
            }
            Page::MyWork => {
                body_owns_scroll = true;
                body = body
                    .flex_1()
                    .min_h_0()
                    .when(touch, |body| body.pt(safe_top))
                    .child(self.my_work.clone());
            }
            Page::Inbox if self.dont_miss => {
                body_owns_scroll = true;
                let weak = cx.weak_entity();
                body = body
                    .flex_1()
                    .min_h_0()
                    .when(touch, |body| {
                        body.pt(safe_top).pb(px(92.).max(self.keyboard_occlusion))
                    })
                    .child(crate::inbox::dont_miss(
                        self.inbox
                            .as_ref()
                            .map_or(&[], |i| i.notifications.as_slice()),
                        touch,
                        self.pending,
                        self.message.clone(),
                        self.dont_miss_undo.is_some(),
                        self.inbox_thread.as_ref().map(|(_, screen)| screen.clone()),
                        move |action, w, cx| {
                            _ = weak.update(cx, |view, cx| view.dont_miss_action(action, w, cx));
                        },
                        cx,
                    ));
            }
            Page::Inbox => {
                let inbox = self.inbox.clone().unwrap_or(NotificationInbox {
                    has_more: false,
                    unread: 0,
                    notifications: Vec::new(),
                });
                let weak = cx.weak_entity();
                let mut content = InboxContent::new(inbox.notifications, inbox.unread)
                    .loaded(self.inbox.is_some())
                    .loading(self.pending)
                    .disabled(self.pending)
                    .touch(touch)
                    .filter(self.inbox_filter)
                    .unread_only(self.inbox_unread_only)
                    .has_more(inbox.has_more)
                    .presentation(self.session.user_presentation())
                    .utc_offset_minutes(self.session.utc_offset_minutes())
                    .message(self.message.clone())
                    .on_action(move |action, w, cx| {
                        _ = weak.update(cx, |v, cx| v.notification_action(*action, w, cx));
                    });
                {
                    body_owns_scroll = true;
                    body = body.flex_1().min_h_0();
                    let weak = cx.weak_entity();
                    let search = self.inbox_search.clone();
                    content = content
                        .top_inset(safe_top)
                        .palette(palette)
                        .search(search, self.inbox_search_open)
                        .swipe(self.inbox_swipe.clone())
                        .on_event(move |event, w, cx| {
                            _ = weak.update(cx, |v, cx| match event {
                                InboxEvent::Filter(filter) => {
                                    v.inbox_filter = *filter;
                                    v.inbox_swipe.borrow_mut().collapse();
                                    cx.notify();
                                }
                                InboxEvent::StartSearch => {
                                    v.inbox_search_open = true;
                                    v.inbox_search.update(cx, |input, cx| input.focus(w, cx));
                                    cx.notify();
                                }
                                InboxEvent::CancelSearch => {
                                    v.inbox_search_open = false;
                                    v.inbox_search
                                        .update(cx, |input, cx| input.set_value("", w, cx));
                                    w.blur(cx);
                                    cx.notify();
                                }
                                InboxEvent::ClearSearch => {
                                    v.inbox_search.update(cx, |input, cx| {
                                        input.set_value("", w, cx);
                                        input.focus(w, cx);
                                    });
                                    cx.notify();
                                }
                                InboxEvent::Retry | InboxEvent::Refresh => v.open_inbox(w, cx),
                                InboxEvent::ToggleUnread => {
                                    v.inbox_unread_only = !v.inbox_unread_only;
                                    cx.notify();
                                }
                                InboxEvent::Settings => {
                                    if v.presentation.is_touch() {
                                        v.open_settings(w, cx);
                                        v.settings.section = SettingsSection::Notifications;
                                    } else {
                                        v.open_desktop_settings(
                                            SettingsSection::Notifications,
                                            w,
                                            cx,
                                        );
                                    }
                                }
                                InboxEvent::LoadMore => v.load_inbox(true, w, cx),
                                InboxEvent::Close => {
                                    v.back(w, cx);
                                }
                                InboxEvent::SwipeChanged => cx.notify(),
                            });
                        });
                }
                body = body.child(content);
            }
            Page::Activity => {
                let mut automation = None;
                if !touch
                    && let Some((board, None, _)) = &self.activity_target
                    && self.destination.is_some_and(|d| d.board_id == *board)
                    && self.table.is_some()
                    && !name_only
                {
                    automation = Some(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pt(px(12.))
                            .pl(px(2.))
                            .text_sm()
                            .child(Label::new("Other activities"))
                            .child(
                                self.button("board-log-automation", "Automation activity", cx)
                                    .ghost()
                                    .min_h(px(32.))
                                    .icon(gpui_kit::assets::IconName::Zap)
                                    .on_click(cx.listener(|view, _, w, cx| {
                                        if let Some(table) = &view.table {
                                            table.update(cx, |table, cx| {
                                                table.open_automation_history(w, cx)
                                            });
                                        }
                                    })),
                            ),
                    );
                }
                let weak = cx.weak_entity();
                let title = self
                    .activity_target
                    .as_ref()
                    .and_then(|(board, _, _)| self.boards.iter().find(|b| b.id == *board))
                    .map_or("Board", |b| b.name.as_str());
                body = body.h_full().child(self.activity.panel(
                    title,
                    touch,
                    &self.activity_query,
                    &self.auxiliary_scroll,
                    automation,
                    move |action, w, cx| {
                        _ = weak.update(cx, |v, cx| v.activity_action(action, w, cx));
                    },
                    cx,
                ));
            }
            Page::Loading => {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .py_6()
                        .child(gpui_kit::component::spinner::Spinner::new())
                        .child(Label::new("Loading…")),
                );
            }
            Page::Failed => {
                body = body.child(Label::new(self.message.clone())).child(
                    self.button("workspace-retry", "Retry", cx)
                        .on_click(cx.listener(|v, _, w, cx| v.refresh(w, cx))),
                )
            }
        }
        if matches!(self.page, Page::Activity) {
            let sheet = div()
                .id("activity-sheet")
                .absolute()
                .right_0()
                .bottom_0()
                .occlude()
                .when(touch, |d| d.left_0().top(px(60.)).rounded_t(px(20.)))
                .when(!touch, |d| {
                    d.top_0()
                        .w(px(700.))
                        .max_w_full()
                        .rounded_tl(px(6.))
                        .shadow_lg()
                })
                .bg(palette.surface)
                .when(touch, |d| d.p_4())
                .when(!touch, |d| d.pl(px(16.)).pr(px(12.)))
                .child(body);
            content = content
                .relative()
                .children(self.table.clone())
                .child(div().absolute().inset_0().occlude().on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|v, _, w, cx| {
                        v.back(w, cx);
                    }),
                ))
                .child(sheet);
        } else if !touch && matches!(self.page, Page::Inbox) && !self.dont_miss {
            content = content.relative().children(self.table.clone()).child(
                body.absolute()
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .w(px(600.))
                    .max_w_full()
                    .bg(palette.surface)
                    .occlude(),
            );
        } else if body_owns_scroll {
            content = content.child(body);
        } else if !matches!(self.page, Page::Board) {
            let mut scroll = div()
                .id("workspace-scroll")
                .track_scroll(&self.auxiliary_scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_4();
            if touch && matches!(self.page, Page::Inbox) {
                // The phone status bar is above the page and the floating tab bar
                // sits over it; keep the product's page background and clearance.
                scroll = scroll
                    .pt(safe_top + px(16.))
                    .pb(px(96.))
                    .bg(palette.background);
            }
            content = content.child(scroll.child(body));
        }
        if !self.message.is_empty()
            && !matches!(
                self.page,
                Page::Inbox | Page::Activity | Page::Item | Page::AppSettings | Page::Failed
            )
        {
            content = content.child(Label::new(self.message.clone()));
        }
        if !matches!(
            self.page,
            Page::Board
                | Page::Home
                | Page::QuickSearch
                | Page::MobileBrowse
                | Page::Item
                | Page::AppSettings
                | Page::ManageWorkspace
                | Page::WorkspaceDirectory
                | Page::Chats
                | Page::MyWork
        ) && !matches!(self.page, Page::Inbox | Page::Activity)
        {
            content = content.child(self.button("back-to-board", "Back", cx).on_click(
                cx.listener(|v, _, w, cx| {
                    v.back(w, cx);
                }),
            ));
        }
        let chrome = !touch && !name_only;
        let tab_bar = (touch
            && (matches!(self.page, Page::Home | Page::Inbox)
                || matches!(self.page, Page::Chats) && self.chats.directory()
                || matches!(self.page, Page::MyWork) && !self.my_work.read(cx).overlay_open()))
        .then(|| {
            let selected = match self.page {
                Page::Inbox => ShellTab::Notifications,
                Page::Chats => ShellTab::Chats,
                Page::MyWork => ShellTab::MyWork,
                _ => ShellTab::Home,
            };
            let unread = self.home.as_ref().map_or(0, |home| home.unread);
            div().absolute().bottom_0().left_0().right_0().child(
                ShellTabBar::new(selected, unread, palette).on_selected(cx.listener(
                    |view, tab: &ShellTab, w, cx| match tab {
                        ShellTab::Home => {
                            if !matches!(view.page, Page::Home) {
                                view.open_home(cx);
                            }
                        }
                        ShellTab::Notifications => {
                            if view.dont_miss || !matches!(view.page, Page::Inbox) {
                                view.open_inbox(w, cx);
                            }
                        }
                        ShellTab::Chats => view.open_workspace_chats(None, w, cx),
                        ShellTab::MyWork => view.open_my_work(w, cx),
                    },
                )),
            )
        });
        let native_catalogue = if touch && matches!(self.page, Page::Board) {
            self.table.as_ref().and_then(|table| {
                table.update(cx, |table, cx| {
                    table.native_view_catalogue(
                        self.safe_top,
                        self.safe_bottom,
                        palette,
                        window,
                        cx,
                    )
                })
            })
        } else {
            None
        };
        div()
            .id("boardcraft-workspace")
            .role(Role::Application)
            .aria_label(crate::PRODUCT_NAME)
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .capture_key_down(cx.listener(|view, event: &gpui_kit::KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape"
                    && matches!(view.page, Page::Board)
                    && let Some(table) = &view.table
                    && table.update(cx, |table, cx| {
                        table.dismiss_time_history(w, cx) || table.dismiss_extraction(w, cx)
                    })
                {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(
                cx.listener(move |v, event: &gpui_kit::KeyDownEvent, w, cx| {
                    if chrome
                        && !v.settings_visible()
                        && event.keystroke.key == "k"
                        && !event.keystroke.modifiers.alt
                        && (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
                    {
                        v.open_global_search(SearchMode::Quick, None, w, cx);
                        cx.stop_propagation();
                    } else if event.keystroke.key == "browserback"
                        && v.presentation.is_touch()
                        && matches!(v.page, Page::Board)
                        && let Some(table) = &v.table
                        && table.update(cx, |table, cx| table.prepare_map_navigation_back(w, cx))
                    {
                        // The application's native Back follows the board return route;
                        // its fullscreen dialog only handles physical Escape.
                        v.back(w, cx);
                        w.prevent_default();
                        cx.stop_propagation();
                    } else if event.keystroke.key == "escape" && v.back(w, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .children(
                (chrome && !self.desktop.theme_loading).then(|| self.desktop_top_bar(window, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .children((chrome && !self.desktop.theme_loading).then(|| {
                        self.navigation.update(cx, |nav, cx| {
                            nav.set_chats_active(matches!(self.page, Page::Chats), cx)
                        });
                        self.navigation.clone()
                    }))
                    .child(if chrome && self.desktop.theme_loading {
                        div()
                            .id("desktop-theme-loading")
                            .p_4()
                            .child("Loading workspace…")
                    } else {
                        content
                    }),
            )
            .children(
                self.directory
                    .clone()
                    .map(|directory| gpui_kit::deferred(directory).with_priority(5)),
            )
            .children(
                self.api_keys
                    .clone()
                    .map(|v| gpui_kit::deferred(v).with_priority(5)),
            )
            .children(
                self.workspace_editor
                    .clone()
                    .map(|v| gpui_kit::deferred(v).with_priority(6)),
            )
            .children(
                self.sharing
                    .clone()
                    .map(|v| gpui_kit::deferred(v).with_priority(5)),
            )
            .children(tab_bar)
            .children(native_catalogue)
            .when(matches!(self.page, Page::Board | Page::Activity), |root| {
                root.children(
                    self.table
                        .as_ref()
                        .and_then(|table| table.read(cx).automation_panel.clone()),
                )
            })
            .children(
                self.global_search_open
                    .then(|| gpui_kit::deferred(self.global_search.clone()).with_priority(3)),
            )
            .children(
                self.desktop
                    .settings_open
                    .then(|| gpui_kit::deferred(self.desktop_settings(cx)).with_priority(2)),
            )
    }
}

/// A conflict while saving personal settings names the real cause; the shared
/// Home wording (a connection retry) would be misleading here.
fn settings_reason(error: &EditError) -> &'static str {
    match error {
        EditError::Conflict => "Your personal settings changed elsewhere. Reload before saving.",
        other => home::reason(other),
    }
}
