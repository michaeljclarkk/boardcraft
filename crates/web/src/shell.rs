//! Browser binding, history and transport adapter. Product screens live in boardcraft-ui.
use crate::{binding, board_transport::BrowserSessionTransport, session};
use boardcraft_client::{CellValue, EditError, MY_WORK_WEB_PATH, UserTimeFormat};
use boardcraft_ui::{
    LoginForm, SignIn, SignInFailure, SignInSubmitted, UiPresentation,
    session::{DateFieldOrder, ExternalUrlTarget, Session},
    workspace::{BoardDestination, ItemPanelFocus, ItemPanelTab, Workspace, WorkspaceEvent},
};
use boardcraft_ui::{SetupForm, SetupSubmitted};
use gpui_kit::{component::button::Button, *};
use std::rc::Rc;
use uuid::Uuid;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};

fn local_clock() -> Option<(u8, u8, UserTimeFormat)> {
    use web_sys::js_sys::{Array, Date, Intl, Object, Reflect};
    let time = Date::new_0();
    let options = Object::new();
    if !Reflect::set(&options, &"hour".into(), &"numeric".into()).ok()? {
        return None;
    }
    // Intl reports the browser's locale cycle, not every OS hour-cycle override.
    let format = Intl::DateTimeFormat::new(&Array::new(), &options).resolved_options();
    let hour12 = Reflect::get(&format, &"hour12".into()).ok()?.as_bool()?;
    Some((
        time.get_hours().try_into().ok()?,
        time.get_minutes().try_into().ok()?,
        if hour12 {
            UserTimeFormat::TwelveHour
        } else {
            UserTimeFormat::TwentyFourHour
        },
    ))
}

fn local_offset() -> Option<i32> {
    // JavaScript reports minutes west of UTC; the shared UI wants minutes east.
    let offset = web_sys::js_sys::Date::new_0().get_timezone_offset();
    Some(-(offset as i32))
}

fn date_field_order() -> Option<DateFieldOrder> {
    use web_sys::js_sys::{Array, Date, Intl, Object, Reflect};
    let options = Object::new();
    for part in ["year", "month", "day"] {
        if !Reflect::set(&options, &part.into(), &"numeric".into()).ok()? {
            return None;
        }
    }
    let format = Intl::DateTimeFormat::new(&Array::new(), &options);
    let mut order = Vec::with_capacity(3);
    for part in format.format_to_parts(&Date::new_0()).iter() {
        let kind = Reflect::get(&part, &"type".into()).ok()?.as_string()?;
        match kind.as_str() {
            "year" => order.push('y'),
            "month" => order.push('M'),
            "day" => order.push('d'),
            _ => {}
        }
    }
    match order.as_slice() {
        ['M', 'd', 'y'] => Some(DateFieldOrder::MonthDayYear),
        ['d', 'M', 'y'] => Some(DateFieldOrder::DayMonthYear),
        ['y', 'M', 'd'] => Some(DateFieldOrder::YearMonthDay),
        _ => None,
    }
}

fn local_offset_at(instant_ms: i64) -> Option<i32> {
    let instant = web_sys::js_sys::Date::new(&JsValue::from_f64(instant_ms as f64));
    let offset = instant.get_timezone_offset();
    offset.is_finite().then_some(-(offset as i32))
}

/// `prefers-color-scheme`, so an account's `system` theme follows the browser.
pub(super) fn platform_appearance() -> Option<bool> {
    let query = web_sys::window()?
        .match_media("(prefers-color-scheme: light)")
        .ok()??;
    Some(query.matches())
}

fn open_external_url(url: &str, target: ExternalUrlTarget) {
    if let Some(window) = web_sys::window() {
        match target {
            ExternalUrlTarget::NewWindow => {
                let _ = window.open_with_url_and_target_and_features(
                    url,
                    "_blank",
                    "noopener,noreferrer",
                );
            }
            ExternalUrlTarget::CurrentContext => {
                let _ = window.location().assign(url);
            }
        }
    }
}

fn has_screen_color_picker() -> bool {
    web_sys::window().is_some_and(|window| {
        window.is_secure_context()
            && web_sys::js_sys::Reflect::get(window.as_ref(), &"EyeDropper".into())
                .is_ok_and(|constructor| constructor.is_function())
    })
}

struct ScreenColorRequest(web_sys::AbortController);
impl Drop for ScreenColorRequest {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn pick_screen_color() -> futures::future::LocalBoxFuture<'static, Option<String>> {
    use web_sys::js_sys::{Array, Function, Object, Promise, Reflect};

    // Start before returning the future: EyeDropper.open consumes the click's
    // transient browser activation, which may be gone when the future is polled.
    let opened = (|| {
        let window = web_sys::window()?;
        let constructor = Reflect::get(window.as_ref(), &"EyeDropper".into())
            .ok()?
            .dyn_into::<Function>()
            .ok()?;
        let picker = Reflect::construct(&constructor, &Array::new()).ok()?;
        let open = Reflect::get(&picker, &"open".into())
            .ok()?
            .dyn_into::<Function>()
            .ok()?;
        let request = ScreenColorRequest(web_sys::AbortController::new().ok()?);
        let options = Object::new();
        if !Reflect::set(&options, &"signal".into(), request.0.signal().as_ref()).ok()? {
            return None;
        }
        let promise = open
            .call1(&picker, &options)
            .ok()?
            .dyn_into::<Promise>()
            .ok()?;
        Some((request, wasm_bindgen_futures::JsFuture::from(promise)))
    })();

    Box::pin(async move {
        let (request, result) = opened?;
        let result = result.await.ok()?;
        let value =
            CellValue::ColorPicker(Reflect::get(&result, &"sRGBHex".into()).ok()?.as_string());
        drop(request);
        value.color_hex().map(str::to_owned)
    })
}

enum Screen {
    Checking,
    SignIn,
    SignedIn,
    Unavailable,
    StorageUnavailable,
}
pub(super) struct Shell {
    screen: Screen,
    binding: Option<String>,
    sign_in: Entity<SignIn>,
    setup: Option<(Entity<SetupForm>, Subscription)>,
    workspace: Option<Entity<Workspace>>,
    directory_return: Option<String>,
    logging_out: bool,
    request: Option<Task<()>>,
    feed: Option<Task<()>>,
    events: Vec<Subscription>,
    changes: Option<web_sys::BroadcastChannel>,
    _changed: Closure<dyn FnMut()>,
    _history: Closure<dyn FnMut()>,
}
impl Shell {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let sign_in = cx.new(|cx| SignIn::new(UiPresentation::Desktop, w, cx));
        let events =
            vec![
                cx.subscribe_in(&sign_in, w, |shell, _, event: &SignInSubmitted, w, cx| {
                    if let Some(credentials) = event.take_credentials() {
                        shell.submit(session::Login::Account(credentials), w, cx);
                    } else if let Some(login) = event.take_reset_login() {
                        let executor = cx.background_executor().clone();
                        shell.request = Some(cx.spawn_in(w, async move |view, cx| {
                            let sent = matches!(
                                session::request_password_reset(login, &executor).await,
                                Ok(true)
                            );
                            let _ = view.update_in(cx, |view, w, cx| {
                                view.sign_in
                                    .update(cx, |form, cx| form.reset_result(sent, w, cx));
                            });
                        }));
                    }
                }),
            ];
        let handle = w.window_handle();
        let weak = cx.weak_entity();
        let mut app = cx.to_async();
        let changed = Closure::new(move || {
            let _ = handle.update(&mut app, |_, w, cx| {
                let _ = weak.update(cx, |s: &mut Self, cx| s.check(w, cx));
            });
        });
        let weak = cx.weak_entity();
        let mut app = cx.to_async();
        let history = Closure::new(move || {
            let _ = handle.update(&mut app, |_, w, cx| {
                let _ = weak.update(cx, |shell: &mut Self, cx| {
                    if let Some(view) = &shell.workspace {
                        let address = browser_address();
                        if address != BrowserAddress::Search {
                            view.update(cx, |view, cx| view.dismiss_search_address(w, cx));
                        }
                        if !address.is_directory()
                            || matches!(address, BrowserAddress::PersonalSettings(_))
                        {
                            view.update(cx, |view, cx| view.dismiss_directory(cx));
                        }
                        view.update(cx, |view, cx| match address {
                            BrowserAddress::Search => {
                                view.open_search_address(search_input(), w, cx)
                            }
                            BrowserAddress::Notification(id) => {
                                view.activate_notification(id, w, cx)
                            }
                            BrowserAddress::Notifications(dont_miss) => {
                                view.open_notification_address(dont_miss, w, cx)
                            }
                            BrowserAddress::MyWork => view.open_my_work(w, cx),
                            BrowserAddress::Workspace(id) => view.manage_workspace(id, w, cx),
                            BrowserAddress::Teams(id) => view.open_teams(id, w, cx),
                            BrowserAddress::Users => view.open_users(w, cx),
                            BrowserAddress::Sessions => view.open_sessions(w, cx),
                            BrowserAddress::Permissions => view.open_permissions(w, cx),
                            BrowserAddress::Ownership => view.open_ownership(w, cx),
                            BrowserAddress::ApiKeys => view.open_api_keys(w, cx),
                            BrowserAddress::PersonalSettings(section) => {
                                view.open_personal_settings(section, w, cx)
                            }
                            BrowserAddress::Chats(id) => view.open_workspace_chats(id, w, cx),
                            BrowserAddress::Board(board) => {
                                view.navigate_history(Some(board), w, cx)
                            }
                            BrowserAddress::LinkedItem(destination, item, focus) => {
                                view.open_board_item_target(destination, item, focus, w, cx)
                            }
                            BrowserAddress::Unavailable(destination) => {
                                view.navigate_history(Some(destination), w, cx);
                                view.set_message(UNAVAILABLE_ITEM_TAB.into(), cx);
                            }
                            BrowserAddress::Home => view.navigate_history(None, w, cx),
                        });
                    }
                });
            });
        });
        let changes = binding::changes();
        if let Some(changes) = &changes {
            changes.set_onmessage(Some(changed.as_ref().unchecked_ref()));
        }
        if let Some(browser) = web_sys::window() {
            browser.set_onpopstate(Some(history.as_ref().unchecked_ref()));
        }
        let mut shell = Self {
            screen: Screen::Checking,
            binding: None,
            sign_in,
            setup: None,
            workspace: None,
            directory_return: None,
            logging_out: false,
            request: None,
            feed: None,
            events,
            changes,
            _changed: changed,
            _history: history,
        };
        if let Some(hash) = web_sys::window().and_then(|w| w.location().hash().ok())
            && let Some(token) = hash.strip_prefix("#setup=")
        {
            replace_address("/web/");
            let form = cx.new(|cx| SetupForm::new(token.to_owned(), w, cx));
            let subscription =
                cx.subscribe_in(&form, w, |shell, _, event: &SetupSubmitted, w, cx| {
                    if let Some(setup) = event.0.borrow_mut().take() {
                        shell.submit(session::Login::Setup(setup), w, cx);
                    }
                });
            shell.setup = Some((form, subscription));
        } else {
            shell.check(w, cx);
        }
        shell
    }
    fn signed_out(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.workspace = None;
        self.directory_return = None;
        self.binding = None;
        self.feed = None;
        self.events.truncate(1);
        self.logging_out = false;
        self.screen = Screen::SignIn;
        self.sign_in
            .update(cx, |sign_in, cx| sign_in.reset("", w, cx));
        cx.notify();
    }
    fn check(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.logging_out = false;
        self.screen = Screen::Checking;
        // A session change can belong to another account. Never leave the
        // previous workspace visible while verifying it or waiting for retry.
        self.workspace = None;
        self.directory_return = None;
        self.binding = None;
        self.feed = None;
        self.events.truncate(1);
        let executor = cx.background_executor().clone();
        self.request = Some(cx.spawn_in(w, async move |view, cx| {
            let stored = binding::read().await;
            let result = match &stored {
                Ok(Some(binding)) => session::resolve(binding, &executor).await,
                Ok(None) => session::Resolution::Rejected,
                Err(()) => session::Resolution::Unavailable,
            };
            if matches!(result, session::Resolution::Rejected)
                && let Ok(Some(binding)) = &stored
                && binding::forget(binding).await.is_err()
            {
                let _ = view.update_in(cx, |view, _, cx| {
                    view.screen = Screen::StorageUnavailable;
                    cx.notify();
                });
                return;
            }
            let _ = view.update_in(cx, |view, w, cx| {
                match (stored, result) {
                    (Ok(Some(binding)), session::Resolution::Accepted) => {
                        view.binding = Some(binding);
                        view.screen = Screen::SignedIn;
                        view.load(w, cx);
                    }
                    (Err(()), _) => view.screen = Screen::StorageUnavailable,
                    (_, session::Resolution::Unavailable) => view.screen = Screen::Unavailable,
                    _ => view.signed_out(w, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn submit(&mut self, credentials: session::Login, w: &mut Window, cx: &mut Context<Self>) {
        let executor = cx.background_executor().clone();
        self.request = Some(cx.spawn_in(w, async move |view, cx| {
            let result = session::sign_in(&credentials, &executor).await;
            drop(credentials);
            let result = match result {
                Ok((binding, board)) => {
                    if binding::save(&binding).await.is_err() {
                        let _ = session::logout(&binding, &executor).await;
                        Err(SignInFailure::Storage)
                    } else {
                        Ok(board)
                    }
                }
                Err(error) => Err(if error == EditError::Conflict {
                    SignInFailure::ChangePassword
                } else if error == EditError::SessionRejected {
                    SignInFailure::Rejected
                } else {
                    SignInFailure::Unavailable
                }),
            };
            let _ = view.update_in(cx, |view, w, cx| {
                match result {
                    Ok(board) => {
                        view.setup = None;
                        if let Some(id) = board {
                            replace_address(&format!("/web/boards/{id}"));
                        }
                        view.sign_in
                            .update(cx, |sign_in, cx| sign_in.clear_password(w, cx));
                        view.check(w, cx);
                    }
                    Err(failure) if view.setup.is_some() => {
                        if let Some((form, _)) = &view.setup {
                            form.update(cx, |form, cx| form.fail(failure, cx));
                        }
                    }
                    Err(failure) => {
                        view.screen = Screen::SignIn;
                        view.sign_in
                            .update(cx, |sign_in, cx| sign_in.fail(failure, w, cx));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(binding) = self.binding.clone() else {
            return;
        };
        let adapter = Rc::new(BrowserSessionTransport::new(
            binding.clone(),
            cx.background_executor().clone(),
        ));
        let session = Session::new(adapter.clone())
            .with_file_picker(crate::file_picker::pick)
            .with_rich_paste_events(crate::file_picker::paste_events)
            .with_file_drop_events(crate::file_picker::file_drop_events)
            .with_rich_copy_events(crate::file_picker::copy_events)
            .with_async_text_clipboard_writer(crate::file_picker::write_text)
            .with_file_saver(crate::file_saver::save)
            .with_image_decoder(crate::image_decoder::decode)
            .with_audio_out(Rc::new(boardcraft_ui::media::SystemAudio))
            .with_local_clock(local_clock)
            .with_date_field_order(date_field_order)
            .with_local_offset(local_offset)
            .with_local_offset_at(local_offset_at)
            .with_platform_appearance(platform_appearance)
            .with_external_url_opener(open_external_url);
        let session = if has_screen_color_picker() {
            session.with_screen_color_picker(pick_screen_color)
        } else {
            session
        };
        let address = browser_address();
        let background = if matches!(address, BrowserAddress::PersonalSettings(_)) {
            settings_parent()
                .map(|(parent, _)| {
                    let (path, search) = parent.split_once('?').unwrap_or((&parent, ""));
                    parse_browser_address(path, search)
                })
                .unwrap_or(BrowserAddress::Home)
        } else {
            address
        };
        let destination = match background {
            BrowserAddress::Board(board)
            | BrowserAddress::LinkedItem(board, _, _)
            | BrowserAddress::Unavailable(board) => Some(board),
            BrowserAddress::Home
            | BrowserAddress::Search
            | BrowserAddress::Users
            | BrowserAddress::Sessions
            | BrowserAddress::Permissions
            | BrowserAddress::Ownership
            | BrowserAddress::ApiKeys
            | BrowserAddress::PersonalSettings(_)
            | BrowserAddress::Notification(_)
            | BrowserAddress::Notifications(_)
            | BrowserAddress::MyWork
            | BrowserAddress::Workspace(_)
            | BrowserAddress::Chats(_)
            | BrowserAddress::Teams(_) => None,
        };
        let workspace = cx.new(|cx| {
            Workspace::new(
                session,
                adapter,
                UiPresentation::Desktop,
                destination,
                w,
                cx,
            )
        });
        self.events.truncate(1);
        self.events
            .push(cx.subscribe_in(&workspace, w, |shell, workspace, event, w, cx| {
                match event {
                    WorkspaceEvent::SearchClosed(destination) => {
                        if browser_address() == BrowserAddress::Search {
                            replace_address(&destination.map_or_else(
                                || "/web/".to_owned(), BoardDestination::web_path,
                            ));
                        }
                    }
                    WorkspaceEvent::BoardChanged(destination) => {
                        // A directory save refreshes the board underneath the open dialog.
                        // Explicit navigation dismisses the directory before changing boards.
                        if browser_address().is_directory()
                            || (browser_address() == BrowserAddress::Search && workspace.read(cx).search_address_visible())
                        {
                            return;
                        }
                        if matches!((browser_address(), destination),
                            (BrowserAddress::Unavailable(current), Some(next))
                                if current.board_id == next.board_id)
                        {
                            return;
                        }
                        let path = destination
                            .map_or_else(|| "/web/".to_owned(), BoardDestination::web_path);
                        if matches!((browser_address(), destination),
                            (BrowserAddress::Board(current), Some(next))
                                if current.board_id == next.board_id && current.view_id.is_none()
                                    && next.view_id.is_some())
                        {
                            replace_address(&path);
                        } else {
                            push_address(&path);
                        }
                    }
                    WorkspaceEvent::LinkedItemChanged { destination, item, focus } => {
                        if let Some(item) = item {
                            if browser_address() == BrowserAddress::LinkedItem(*destination, *item, *focus) {
                                return;
                            }
                            if *focus == ItemPanelFocus::default()
                                && matches!(browser_address(), BrowserAddress::LinkedItem(current, current_item, current_focus)
                                    if current.board_id == destination.board_id && current_item == *item
                                        && current_focus.post_id.is_some())
                            {
                                close_update_address(*destination, *item);
                                return;
                            }
                            let path = item_address(*destination, *item, *focus);
                            if matches!(browser_address(), BrowserAddress::LinkedItem(current, current_item, current_focus)
                                if current.board_id == destination.board_id && current.view_id.is_none()
                                    && destination.view_id.is_some() && current_item == *item && current_focus == *focus)
                            {
                                replace_address(&path);
                            } else {
                                push_item_address(*destination, *item, *focus);
                            }
                        } else if matches!(browser_address(), BrowserAddress::LinkedItem(current, _, _) if current == *destination)
                        {
                            let path = destination.web_path();
                            replace_address(&path);
                        }
                    }
                    WorkspaceEvent::NotificationsOpened(dont_miss) => push_address(if *dont_miss {"/web/dont-miss"} else {"/web/notifications"}),
                    WorkspaceEvent::MyWorkOpened => push_address(MY_WORK_WEB_PATH),
                    WorkspaceEvent::WorkspaceOpened(id) => push_address(&format!("/web/workspaces/{id}/home")),
                    WorkspaceEvent::TeamsChanged(Some(_)) | WorkspaceEvent::UsersChanged(true)
                    | WorkspaceEvent::SessionsChanged(true)
                    | WorkspaceEvent::PermissionsChanged(true)
                    | WorkspaceEvent::OwnershipChanged(true)
                    | WorkspaceEvent::PersonalSettingsChanged(Some(_))
                    | WorkspaceEvent::ApiKeysChanged(true) => {
                        if !browser_address().is_directory() {
                            shell.directory_return = web_sys::window().map(|window| current_address(&window));
                        }
                        match event {
                            WorkspaceEvent::TeamsChanged(Some(Some(id))) => push_address(&format!("/web/teams/{id}")),
                            WorkspaceEvent::TeamsChanged(Some(None)) => push_address("/web/teams"),
                            WorkspaceEvent::SessionsChanged(true) => push_address(SESSIONS_PATH),
                            WorkspaceEvent::PermissionsChanged(true) => push_address(PERMISSIONS_PATH),
                            WorkspaceEvent::OwnershipChanged(true) => push_address(OWNERSHIP_PATH),
                            WorkspaceEvent::PersonalSettingsChanged(Some(section)) => {
                                if !matches!(browser_address(), BrowserAddress::PersonalSettings(current) if current == section.as_str()) {
                                    push_settings_address(section);
                                }
                            }
                            WorkspaceEvent::ApiKeysChanged(true) => push_address(API_KEYS_PATH),
                            _ => push_address(USERS_PATH),
                        }
                    }
                    WorkspaceEvent::TeamsChanged(None) | WorkspaceEvent::UsersChanged(false)
                    | WorkspaceEvent::SessionsChanged(false)
                    | WorkspaceEvent::PermissionsChanged(false)
                    | WorkspaceEvent::OwnershipChanged(false)
                    | WorkspaceEvent::ApiKeysChanged(false) => {
                        if browser_address().is_directory() {
                            push_address(shell.directory_return.as_deref().unwrap_or("/web/"));
                        }
                    }
                    WorkspaceEvent::PersonalSettingsChanged(None) => {
                        if matches!(browser_address(), BrowserAddress::PersonalSettings(_)) {
                            close_settings_address();
                        }
                    }
                    WorkspaceEvent::ChatsOpened(id) => match id {
                        Some(id) => push_address(&format!("/web/chats/workspaces/{id}")),
                        None => push_address("/web/chats"),
                    },
                    WorkspaceEvent::LogOut => shell.logout(w, cx),
                    WorkspaceEvent::SessionRejected => shell.check(w, cx),
                    WorkspaceEvent::OpenWindow(destination) => {
                        if let Some(browser) = web_sys::window() {
                            let _ = browser.open_with_url(&destination.web_path());
                        }
                    }
                    // The page is bound to the origin that served it; the
                    // browser never presents the native connection entry.
                    WorkspaceEvent::ChangeServer(_) => {}
                }
            }));
        self.events
            .push(cx.observe_window_appearance(w, |shell, _, cx| {
                if let Some(workspace) = &shell.workspace {
                    workspace.update(cx, Workspace::platform_appearance_changed);
                }
            }));
        match address {
            BrowserAddress::Search => {
                workspace.update(cx, |view, cx| {
                    view.open_search_address(search_input(), w, cx)
                });
            }
            BrowserAddress::Workspace(id) => {
                workspace.update(cx, |view, cx| view.manage_workspace(id, w, cx));
            }
            BrowserAddress::Permissions => {
                workspace.update(cx, |view, cx| view.open_permissions(w, cx));
            }
            BrowserAddress::Ownership => {
                workspace.update(cx, |view, cx| view.open_ownership(w, cx));
            }
            BrowserAddress::ApiKeys => {
                workspace.update(cx, |view, cx| view.open_api_keys(w, cx));
            }
            BrowserAddress::PersonalSettings(section) => {
                workspace.update(cx, |view, cx| view.open_personal_settings(section, w, cx));
            }
            BrowserAddress::Sessions => {
                workspace.update(cx, |view, cx| view.open_sessions(w, cx));
            }
            BrowserAddress::Users => {
                workspace.update(cx, |view, cx| view.open_users(w, cx));
            }
            BrowserAddress::Teams(id) => {
                workspace.update(cx, |view, cx| view.open_teams(id, w, cx));
            }
            BrowserAddress::Notification(id) => {
                workspace.update(cx, |view, cx| view.activate_notification(id, w, cx));
            }
            BrowserAddress::Notifications(dont_miss) => {
                workspace.update(cx, |view, cx| {
                    view.open_notification_address(dont_miss, w, cx)
                });
            }
            BrowserAddress::Chats(id) => {
                workspace.update(cx, |view, cx| view.open_workspace_chats(id, w, cx));
            }
            BrowserAddress::MyWork => {
                workspace.update(cx, |view, cx| view.open_my_work(w, cx));
            }
            BrowserAddress::LinkedItem(destination, item, focus) => {
                workspace.update(cx, |view, cx| {
                    view.open_board_item_target(destination, item, focus, w, cx)
                });
            }
            BrowserAddress::Unavailable(_) => {
                workspace.update(cx, |view, cx| {
                    view.set_message(UNAVAILABLE_ITEM_TAB.into(), cx)
                });
            }
            BrowserAddress::Board(_) | BrowserAddress::Home => (),
        }
        self.workspace = Some(workspace);
        self.start_feed(binding, w, cx);
        self.screen = Screen::SignedIn;
        cx.notify();
    }
    fn start_feed(&mut self, binding: String, w: &mut Window, cx: &mut Context<Self>) {
        self.feed = Some(cx.spawn_in(w, async move |shell, cx| {
            // Resume from the last applied event, so a dropped stream catches
            // up through the host's retained history instead of silently
            // missing a peer's accepted change.
            let mut last = None;
            loop {
                let executor = cx.background_executor().clone();
                let result = session::listen_changes(&binding, last, &executor, |event| {
                    last = Some(event.seq);
                    let _ = shell.update_in(cx, |shell, w, cx| {
                        if let Some(workspace) = &shell.workspace {
                            workspace
                                .update(cx, |workspace, cx| workspace.receive_change(event, w, cx));
                        }
                    });
                })
                .await;
                if result == Err(EditError::SessionRejected) {
                    let _ = shell.update_in(cx, |shell, w, cx| shell.check(w, cx));
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
            }
        }));
    }

    fn logout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.logging_out {
            return;
        }
        let Some(binding) = self.binding.clone() else {
            return;
        };
        if self
            .workspace
            .as_ref()
            .is_some_and(|v| v.read(cx).is_busy(cx))
        {
            return;
        }
        self.logging_out = true;
        if let Some(view) = &self.workspace {
            view.update(cx, |v, cx| v.set_busy(true, cx));
        }
        let executor = cx.background_executor().clone();
        self.request = Some(cx.spawn_in(w, async move |shell, cx| {
            let acknowledged = matches!(
                session::logout(&binding, &executor).await,
                Ok(()) | Err(EditError::SessionRejected)
            );
            let forgotten = acknowledged && binding::forget(&binding).await.is_ok();
            let _ = shell.update_in(cx, |shell, w, cx| {
                shell.logging_out = false;
                if forgotten {
                    shell.signed_out(w, cx);
                } else if acknowledged {
                    shell.screen = Screen::StorageUnavailable;
                    shell.workspace = None;
                    shell.feed = None;
                } else if let Some(view) = &shell.workspace {
                    view.update(cx, |v, cx| {
                        v.set_busy(false, cx);
                        v.set_message("Could not log out. Try again.".into(), cx);
                    });
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
const UNAVAILABLE_ITEM_TAB: &str = "This item tab is unavailable. Open the item to continue.";
const USERS_PATH: &str = "/web/admin/directory/users";
const SESSIONS_PATH: &str = "/web/admin/security/sessions";
const PERMISSIONS_PATH: &str = "/web/admin/permissions/overview";
const OWNERSHIP_PATH: &str = "/web/admin/directory/board-ownership";
const API_KEYS_PATH: &str = "/web/settings/api-keys";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowserAddress {
    Search,
    Users,
    Sessions,
    Permissions,
    Ownership,
    ApiKeys,
    PersonalSettings(&'static str),
    Workspace(Uuid),
    Teams(Option<Uuid>),
    Home,
    Board(BoardDestination),
    LinkedItem(BoardDestination, Uuid, ItemPanelFocus),
    Unavailable(BoardDestination),
    MyWork,
    Chats(Option<Uuid>),
    Notifications(bool),
    Notification(Uuid),
}

impl BrowserAddress {
    fn is_directory(self) -> bool {
        matches!(
            self,
            Self::Teams(_)
                | Self::Users
                | Self::Sessions
                | Self::Permissions
                | Self::Ownership
                | Self::ApiKeys
                | Self::PersonalSettings(_)
        )
    }
}

fn browser_address() -> BrowserAddress {
    let Some(path) = web_sys::window().and_then(|window| window.location().pathname().ok()) else {
        return BrowserAddress::Home;
    };
    let search = web_sys::window()
        .and_then(|window| window.location().search().ok())
        .unwrap_or_default();
    parse_browser_address(&path, &search)
}

fn search_input() -> Option<boardcraft_client::GlobalSearchInput> {
    boardcraft_client::parse_search_path(&current_address(&web_sys::window()?))
}

fn parse_browser_address(path: &str, search: &str) -> BrowserAddress {
    if path == "/web/search" {
        return BrowserAddress::Search;
    }
    if let Some(id) = path
        .strip_prefix("/web/workspaces/")
        .and_then(|s| address_uuid(s.strip_suffix("/home").unwrap_or(s)))
    {
        return BrowserAddress::Workspace(id);
    }
    if path == PERMISSIONS_PATH {
        return BrowserAddress::Permissions;
    }
    if path == OWNERSHIP_PATH {
        return BrowserAddress::Ownership;
    }
    if path == API_KEYS_PATH {
        return BrowserAddress::ApiKeys;
    }
    if matches!(path, "/web/settings" | "/web/settings/") {
        return BrowserAddress::PersonalSettings("profile");
    }
    if let Some(section) = path.strip_prefix("/web/settings/")
        && let Some(section) = [
            "profile",
            "schedule",
            "working-status",
            "notifications",
            "language-region",
            "cli",
            "password",
            "sessions",
        ]
        .into_iter()
        .find(|name| *name == section)
    {
        return BrowserAddress::PersonalSettings(section);
    }
    if path == SESSIONS_PATH {
        return BrowserAddress::Sessions;
    }
    if path == USERS_PATH || path == "/web/settings/users" {
        return BrowserAddress::Users;
    }
    if path == "/web/teams" {
        return BrowserAddress::Teams(None);
    }
    if let Some(id) = path.strip_prefix("/web/teams/").and_then(address_uuid) {
        return BrowserAddress::Teams(Some(id));
    }
    if let Some(id) = path
        .strip_prefix("/web/notifications/")
        .and_then(address_uuid)
    {
        return BrowserAddress::Notification(id);
    }
    if matches!(path, "/web/notifications" | "/web/dont-miss") {
        return BrowserAddress::Notifications(path != "/web/notifications");
    }
    if path == "/web/chats" {
        return BrowserAddress::Chats(None);
    }
    if let Some(id) = Workspace::workspace_chat_web_path(path) {
        return BrowserAddress::Chats(Some(id));
    }
    if path == MY_WORK_WEB_PATH {
        return BrowserAddress::MyWork;
    }
    if let Some((board_path, item_path)) = path.rsplit_once("/pulses/") {
        if let Some(destination) = BoardDestination::parse_web_path(board_path) {
            let (item, post) = item_path
                .split_once("/updates/")
                .map_or((item_path, None), |(item, post)| (item, Some(post)));
            let Some(item) = address_uuid(item) else {
                return BrowserAddress::Home;
            };
            let post_id = match post {
                Some(post) => match address_uuid(post) {
                    Some(post) => Some(post),
                    None => return BrowserAddress::Home,
                },
                None => None,
            };
            let tab = item_tab(search);
            if tab.is_err() || (post_id.is_some() && tab != Ok(None)) {
                return BrowserAddress::Unavailable(destination);
            }
            return BrowserAddress::LinkedItem(
                destination,
                item,
                ItemPanelFocus {
                    post_id,
                    tab: tab.unwrap_or_default(),
                },
            );
        }
        return BrowserAddress::Home;
    }
    BoardDestination::parse_web_path(path).map_or(BrowserAddress::Home, |destination| {
        if item_tab(search) != Ok(None) {
            BrowserAddress::Unavailable(destination)
        } else {
            BrowserAddress::Board(destination)
        }
    })
}

fn address_uuid(value: &str) -> Option<Uuid> {
    let id = Uuid::parse_str(value).ok()?;
    (!id.is_nil() && id.to_string().eq_ignore_ascii_case(value)).then_some(id)
}

fn item_tab(search: &str) -> Result<Option<ItemPanelTab>, ()> {
    // URLSearchParams.get chooses the first value and percent-decodes it.
    // Form decoding here avoids needing another browser feature or dependency.
    for pair in search.trim_start_matches('?').split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if decode_query_component(key).as_deref() != Some("itemTab") {
            continue;
        }
        return match decode_query_component(value).as_deref() {
            Some("updates") => Ok(Some(ItemPanelTab::Updates)),
            Some("files") => Ok(Some(ItemPanelTab::Files)),
            Some("activity") => Ok(Some(ItemPanelTab::Activity)),
            Some("scheduled") => Ok(Some(ItemPanelTab::Scheduled)),
            _ => Err(()),
        };
    }
    Ok(None)
}

fn decode_query_component(value: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(value.len());
    let mut input = value.bytes();
    while let Some(byte) = input.next() {
        bytes.push(match byte {
            b'+' => b' ',
            b'%' => {
                let high = (input.next()? as char).to_digit(16)?;
                let low = (input.next()? as char).to_digit(16)?;
                (high * 16 + low) as u8
            }
            byte => byte,
        });
    }
    String::from_utf8(bytes).ok()
}

fn item_address(destination: BoardDestination, item: Uuid, focus: ItemPanelFocus) -> String {
    let mut path = format!("{}/pulses/{item}", destination.web_path());
    if let Some(post) = focus.post_id {
        path.push_str(&format!("/updates/{post}"));
    } else if let Some(tab) = focus.tab {
        path.push_str(match tab {
            ItemPanelTab::Updates => "?itemTab=updates",
            ItemPanelTab::Files => "?itemTab=files",
            ItemPanelTab::Activity => "?itemTab=activity",
            ItemPanelTab::Scheduled => "?itemTab=scheduled",
        });
    }
    path
}

fn current_address(window: &web_sys::Window) -> String {
    format!(
        "{}{}",
        window.location().pathname().unwrap_or_default(),
        window.location().search().unwrap_or_default()
    )
}

fn history_state(history: &web_sys::History) -> serde_json::Value {
    history
        .state()
        .ok()
        .and_then(|state| web_sys::js_sys::JSON::stringify(&state).ok())
        .and_then(|json| json.as_string())
        .and_then(|json| serde_json::from_str(&json).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}))
}

fn state_value(path: &str, update_parent: Option<&str>) -> JsValue {
    let state = serde_json::json!({"boardcraft": {
        "path": path,
        "updateParent": update_parent,
    }});
    web_sys::js_sys::JSON::parse(&state.to_string()).unwrap_or(JsValue::NULL)
}

fn replace_address(path: &str) {
    let Some(history) = web_sys::window().and_then(|window| window.history().ok()) else {
        return;
    };
    let state = history_state(&history);
    let parent = path
        .contains("/updates/")
        .then(|| state["boardcraft"]["updateParent"].as_str())
        .flatten();
    let _ = history.replace_state_with_url(&state_value(path, parent), "", Some(path));
}

fn push_item_address(destination: BoardDestination, item: Uuid, focus: ItemPanelFocus) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let path = item_address(destination, item, focus);
    let current = current_address(&window);
    if current == path && window.location().hash().unwrap_or_default().is_empty() {
        return;
    }
    let update_parent = (focus.post_id.is_some()
        && matches!(browser_address(), BrowserAddress::LinkedItem(previous, previous_item, previous_focus)
            if previous.board_id == destination.board_id && previous_item == item
                && previous_focus.post_id.is_none()))
    .then_some(current.as_str());
    if let Ok(history) = window.history() {
        let _ = history.push_state_with_url(&state_value(&path, update_parent), "", Some(&path));
    }
}

fn close_update_address(destination: BoardDestination, item: Uuid) {
    let Some(window) = web_sys::window() else {
        return;
    };
    if let Ok(history) = window.history() {
        let state = history_state(&history);
        let own_entry =
            state["boardcraft"]["path"].as_str() == Some(current_address(&window).as_str());
        let parent = state["boardcraft"]["updateParent"].as_str().filter(|parent| {
            let (path, search) = parent.split_once('?').unwrap_or((parent, ""));
            matches!(parse_browser_address(path, search), BrowserAddress::LinkedItem(previous, previous_item, previous_focus)
                if previous.board_id == destination.board_id && previous_item == item
                    && previous_focus.post_id.is_none())
        });
        if own_entry && parent.is_some() && history.back().is_ok() {
            return;
        }
    }
    replace_address(&item_address(destination, item, ItemPanelFocus::default()));
}

// A settings visit may contain multiple section changes. Keep its origin with
// each browser entry so Close can return there even after Back or a reload.
fn settings_parent() -> Option<(String, i32)> {
    let window = web_sys::window()?;
    let history = window.history().ok()?;
    let state = history_state(&history);
    let entry = &state["boardcraft"];
    if entry["path"].as_str()? != current_address(&window) {
        return None;
    }
    let parent = entry["settingsParent"].as_str()?;
    let depth = i32::try_from(entry["settingsDepth"].as_u64()?).ok()?;
    if !parent.starts_with("/web/") || depth <= 0 || depth >= history.length().ok()? as i32 {
        return None;
    }
    Some((parent.to_owned(), depth))
}

fn push_settings_address(section: &str) {
    let path = format!("/web/settings/{section}");
    let Some(window) = web_sys::window() else {
        return;
    };
    let Ok(history) = window.history() else {
        return;
    };
    let (parent, depth) = if matches!(browser_address(), BrowserAddress::PersonalSettings(_)) {
        let Some((parent, depth)) = settings_parent() else {
            // A direct link has no parent in this tab.
            return push_address(&path);
        };
        (parent, depth + 1)
    } else {
        (current_address(&window), 1)
    };
    let state = serde_json::json!({"boardcraft": {
        "path": path, "settingsParent": parent, "settingsDepth": depth,
    }});
    if let Ok(state) = web_sys::js_sys::JSON::parse(&state.to_string()) {
        let _ = history.push_state_with_url(&state, "", Some(&path));
    }
}

fn close_settings_address() {
    if let Some((_, depth)) = settings_parent()
        && let Some(history) = web_sys::window().and_then(|window| window.history().ok())
        && history.go_with_delta(-depth).is_ok()
    {
        return;
    }
    replace_address("/web/");
}

fn push_address(path: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    if current_address(&window) == path && window.location().hash().unwrap_or_default().is_empty() {
        return;
    }
    if let Ok(history) = window.history() {
        let _ = history.push_state_with_url(&state_value(path, None), "", Some(path));
    }
}
impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((form, _)) = &self.setup {
            return form.clone().into_any_element();
        }
        if let Some(workspace) = &self.workspace {
            return workspace.clone().into_any_element();
        }
        if matches!(self.screen, Screen::SignIn) {
            return self.sign_in.clone().into_any_element();
        }
        if matches!(self.screen, Screen::Checking) {
            return LoginForm::loading().into_any_element();
        }
        let action =
            Button::new("continue").on_click(cx.listener(|shell, _, w, cx| shell.check(w, cx)));
        if matches!(self.screen, Screen::StorageUnavailable) {
            LoginForm::status(
                action,
                "Retry storage",
                "Could not access the stored session.",
            )
        } else {
            LoginForm::retry(action, "")
        }
        .into_any_element()
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        if let Some(changes) = &self.changes {
            changes.set_onmessage(None);
        }
        if let Some(browser) = web_sys::window() {
            browser.set_onpopstate(None);
        }
    }
}
