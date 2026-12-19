//! Windows lifecycle and transport adapter for the one shared application UI.
#[cfg(windows)]
use crate::file_picker::pick as pick_files;
use boardcraft_client::{Credentials, EditClient, EditError, ServerAddress, UserTimeFormat};
#[cfg(not(windows))]
use boardcraft_ui::session::native_file_picker as pick_files;
use boardcraft_ui::{
    LoginForm, SignIn, SignInFailure, SignInSubmitted, UiPresentation,
    session::{DateFieldOrder, NativeSessionTransport, Session},
    workspace::{BoardDestination, DesktopMenuAction, Workspace, WorkspaceEvent},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        popover::Popover,
    },
    *,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

fn platform_appearance(window: &Window) -> bool {
    matches!(
        window.appearance(),
        WindowAppearance::Light | WindowAppearance::VibrantLight
    )
}

#[cfg(windows)]
fn local_clock() -> Option<(u8, u8, UserTimeFormat)> {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        _year: u16,
        _month: u16,
        _day_of_week: u16,
        _day: u16,
        hour: u16,
        minute: u16,
        _second: u16,
        _millisecond: u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        #[link_name = "GetLocalTime"]
        fn get_local_time(time: *mut SystemTime);
        #[link_name = "GetLocaleInfoEx"]
        fn get_locale_info(locale: *const u16, kind: u32, data: *mut u16, capacity: i32) -> i32;
    }
    let mut time = SystemTime::default();
    let mut pattern = [0u16; 128];
    // These buffers match SYSTEMTIME and the UTF-16 Windows locale API.
    let count = unsafe {
        get_local_time(&mut time);
        get_locale_info(
            std::ptr::null(),
            0x1003, // LOCALE_STIMEFORMAT, including the user's override.
            pattern.as_mut_ptr(),
            pattern.len() as i32,
        )
    };
    if count <= 1 || count as usize > pattern.len() {
        return None;
    }
    let mut quoted = false;
    let mut units = pattern[..count as usize - 1].iter().copied().peekable();
    let format = loop {
        let unit = units.next()?;
        if unit == u16::from(b'\'') {
            if units.peek() == Some(&unit) {
                units.next();
            } else {
                quoted = !quoted;
            }
        } else if !quoted && unit == u16::from(b'H') {
            break UserTimeFormat::TwentyFourHour;
        } else if !quoted && unit == u16::from(b'h') {
            break UserTimeFormat::TwelveHour;
        }
    };
    Some((
        time.hour.try_into().ok()?,
        time.minute.try_into().ok()?,
        format,
    ))
}

#[cfg(not(windows))]
fn local_clock() -> Option<(u8, u8, UserTimeFormat)> {
    None
}

#[cfg(windows)]
fn date_field_order() -> Option<DateFieldOrder> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        #[link_name = "GetLocaleInfoEx"]
        fn get_locale_info(locale: *const u16, kind: u32, data: *mut u16, capacity: i32) -> i32;
    }
    let mut order = [0u16; 2];
    // LOCALE_IDATE: the current user locale's short-date field ordering.
    let count = unsafe {
        get_locale_info(
            std::ptr::null(),
            0x21,
            order.as_mut_ptr(),
            order.len() as i32,
        )
    };
    if count != 2 {
        return None;
    }
    match order[0] {
        0x30 => Some(DateFieldOrder::MonthDayYear),
        0x31 => Some(DateFieldOrder::DayMonthYear),
        0x32 => Some(DateFieldOrder::YearMonthDay),
        _ => None,
    }
}

#[cfg(not(windows))]
fn date_field_order() -> Option<DateFieldOrder> {
    None
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct SystemTime {
    _year: u16,
    _month: u16,
    _day_of_week: u16,
    _day: u16,
    _hour: u16,
    _minute: u16,
    _second: u16,
    _millisecond: u16,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct TimeZoneInformation {
    bias: i32,
    _standard_name: [u16; 32],
    _standard_date: SystemTime,
    _standard_bias: i32,
    _daylight_name: [u16; 32],
    _daylight_date: SystemTime,
    daylight_bias: i32,
}

#[cfg(windows)]
fn local_offset() -> Option<i32> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        #[link_name = "GetTimeZoneInformation"]
        fn get_time_zone_information(info: *mut TimeZoneInformation) -> u32;
    }
    let mut info = TimeZoneInformation::default();
    // TIME_ZONE_ID_DAYLIGHT; every other result uses the standard bias.
    let daylight = unsafe { get_time_zone_information(&mut info) } == 2;
    Some(-(info.bias + if daylight { info.daylight_bias } else { 0 }))
}

#[cfg(not(windows))]
fn local_offset() -> Option<i32> {
    None
}

#[cfg(windows)]
fn local_offset_at(instant_ms: i64) -> Option<i32> {
    #[repr(C)]
    struct DynamicTimeZoneInformation {
        _information: TimeZoneInformation,
        _key: [u16; 128],
        _daylight_disabled: u8,
    }

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        #[link_name = "GetDynamicTimeZoneInformation"]
        fn get_dynamic_time_zone_information(value: *mut DynamicTimeZoneInformation) -> u32;
        #[link_name = "FileTimeToSystemTime"]
        fn file_time_to_system_time(file: *const FileTime, time: *mut SystemTime) -> i32;
        #[link_name = "SystemTimeToTzSpecificLocalTimeEx"]
        fn utc_to_local(
            zone: *const DynamicTimeZoneInformation,
            utc: *const SystemTime,
            local: *mut SystemTime,
        ) -> i32;
        #[link_name = "SystemTimeToFileTime"]
        fn system_time_to_file_time(time: *const SystemTime, file: *mut FileTime) -> i32;
    }

    // FILETIME counts 100 ns intervals from 1601-01-01 UTC.
    let ticks = instant_ms
        .checked_add(11_644_473_600_000)?
        .checked_mul(10_000)?;
    let file = FileTime {
        low: ticks as u32,
        high: (ticks >> 32) as u32,
    };
    let mut zone = DynamicTimeZoneInformation {
        _information: TimeZoneInformation::default(),
        _key: [0; 128],
        _daylight_disabled: 0,
    };
    let mut utc = SystemTime::default();
    let mut local = SystemTime::default();
    let mut local_file = FileTime::default();
    // Each Win32 call writes only its output value, which stays live through the conversion.
    if unsafe {
        get_dynamic_time_zone_information(&mut zone) == u32::MAX
            || file_time_to_system_time(&file, &mut utc) == 0
            || utc_to_local(&zone, &utc, &mut local) == 0
            || system_time_to_file_time(&local, &mut local_file) == 0
    } {
        return None;
    }
    let local_ticks = (i64::from(local_file.high) << 32) | i64::from(local_file.low);
    i32::try_from(local_ticks.checked_sub(ticks)? / 600_000_000).ok()
}

#[cfg(not(windows))]
fn local_offset_at(_: i64) -> Option<i32> {
    None
}

#[cfg(windows)]
fn try_open_external_url(url: &str) -> Result<bool, ()> {
    use std::{ffi::c_void, ptr};
    #[repr(C)]
    struct ShellExecuteInfo {
        size: u32,
        mask: u32,
        window: *mut c_void,
        verb: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
        instance: *mut c_void,
        id_list: *mut c_void,
        class: *const u16,
        class_key: *mut c_void,
        hot_key: u32,
        icon_or_monitor: *mut c_void,
        process: *mut c_void,
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        #[link_name = "ShellExecuteExW"]
        fn shell_execute(info: *mut ShellExecuteInfo) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        #[link_name = "CoInitializeEx"]
        fn initialize_com(reserved: *mut c_void, mode: u32) -> i32;
        #[link_name = "CoUninitialize"]
        fn uninitialize_com();
    }
    if url.contains('\0') {
        return Err(());
    }
    let target: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    let verb: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
    let mut info = ShellExecuteInfo {
        size: std::mem::size_of::<ShellExecuteInfo>() as u32,
        // Suppress native error UI; complete invocation on this worker without
        // requiring a message loop. The shared screen owns failure feedback.
        mask: 0x0000_0500, // SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC.
        window: ptr::null_mut(),
        verb: verb.as_ptr(),
        file: target.as_ptr(),
        parameters: ptr::null(),
        directory: ptr::null(),
        show: 10, // SW_SHOWDEFAULT.
        instance: ptr::null_mut(),
        id_list: ptr::null_mut(),
        class: ptr::null(),
        class_key: ptr::null_mut(),
        hot_key: 0,
        icon_or_monitor: ptr::null_mut(),
        process: ptr::null_mut(),
    };
    // Shell handlers can use COM. A worker already initialized in the other
    // apartment is usable; balance only the successful initialization here.
    let initialized = unsafe { initialize_com(ptr::null_mut(), 0) };
    if initialized < 0 && initialized != 0x8001_0106u32 as i32 {
        return Err(());
    }
    // All pointers name live UTF-16 buffers or optional null parameters; the
    // layout is SHELLEXECUTEINFOW from the Windows SDK, with no output handle.
    let result = if unsafe { shell_execute(&mut info) } != 0 {
        Ok(true)
    } else if info.instance as usize == 31
        || std::io::Error::last_os_error().raw_os_error() == Some(1155)
    {
        Ok(false)
    } else {
        Err(())
    };
    if initialized >= 0 {
        unsafe { uninitialize_com() };
    }
    result
}

enum Screen {
    SignIn,
    Loading,
    Retry,
    #[cfg(windows)]
    RetryStorage,
    Workspace,
}
pub(super) struct Connected {
    address: ServerAddress,
    destination: Option<BoardDestination>,
    screen: Screen,
    sign_in: Entity<SignIn>,
    client: Option<EditClient>,
    stored_session: Option<String>,
    workspace: Option<Entity<Workspace>>,
    events: Vec<Subscription>,
    feed: Option<Arc<AtomicBool>>,
    request: Option<Task<()>>,
    menu_open: bool,
    history: Vec<Option<BoardDestination>>,
    history_index: usize,
}

fn window_options() -> WindowOptions {
    let mut options = TitleBar::window_options();
    if let Some(titlebar) = options.titlebar.as_mut() {
        titlebar.title = Some(boardcraft_ui::PRODUCT_NAME.into());
    }
    options
}

#[cfg(windows)]
fn configured_session(address: ServerAddress) -> Result<Option<EditClient>, ()> {
    match (
        std::env::var_os("BOARDCRAFT_SESSION_ORIGIN"),
        std::env::var_os("BOARDCRAFT_SESSION_TOKEN"),
    ) {
        (None, None) => Ok(None),
        (Some(origin), Some(token)) if origin.to_str() == Some(&address.origin()) => {
            EditClient::with_bearer_at(address, token.to_str().ok_or(())?)
                .map(Some)
                .map_err(|_| ())
        }
        _ => Err(()),
    }
}

pub(super) fn open(address: ServerAddress, destination: Option<Uuid>, cx: &mut App) {
    let destination = destination.map(BoardDestination::board);
    gpui_kit::open_window(window_options(), cx, |w, cx| {
        w.set_window_title(boardcraft_ui::PRODUCT_NAME);
        #[cfg(windows)]
        if std::env::var_os("BOARDCRAFT_LOG_GPU").is_some()
            && let Some(gpu) = w.gpu_specs()
        {
            eprintln!(
                "{} {} render adapter: {}",
                boardcraft_ui::PRODUCT_NAME,
                boardcraft_ui::VERSION,
                gpu.device_name
            );
        }
        cx.new(|cx| Connected::new(address, destination, w, cx))
    })
    .expect("open connected board window");
    cx.activate(true);
}

impl Connected {
    fn new(
        address: ServerAddress,
        destination: Option<BoardDestination>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sign_in = cx.new(|cx| SignIn::new(UiPresentation::Desktop, w, cx));
        sign_in.update(cx, |form, cx| form.set_server(address.origin(), w, cx));
        let events =
            vec![
                cx.subscribe_in(&sign_in, w, |view, _, event: &SignInSubmitted, w, cx| {
                    if let Some(server) = event.take_server()
                        && server != view.address
                    {
                        view.address = server;
                        crate::remember_server(server);
                        view.stored_session = None;
                    }
                    if let Some(credentials) = event.take_credentials() {
                        view.submit(credentials, w, cx);
                    } else if let Some(login) = event.take_reset_login() {
                        let address = view.address;
                        let work = cx.background_executor().spawn(async move {
                            EditClient::request_password_reset(address, login)
                        });
                        view.request = Some(cx.spawn_in(w, async move |view, cx| {
                            let sent = matches!(work.await, Ok(true));
                            let _ = view.update_in(cx, |view, w, cx| {
                                view.sign_in
                                    .update(cx, |form, cx| form.reset_result(sent, w, cx));
                            });
                        }));
                    }
                }),
            ];
        let mut view = Self {
            address,
            destination,
            screen: Screen::SignIn,
            sign_in,
            client: None,
            stored_session: None,
            workspace: None,
            events,
            feed: None,
            request: None,
            menu_open: false,
            history: vec![destination],
            history_index: 0,
        };
        #[cfg(windows)]
        match configured_session(address) {
            Ok(Some(client)) => view.resolve(client, w, cx),
            Ok(None) => view.restore(w, cx),
            Err(()) => view.sign_in.update(cx, |sign_in, cx| {
                sign_in.set_message("Session configuration ignored. Sign in to continue.", cx)
            }),
        }
        view
    }
    #[cfg(windows)]
    fn credential_target(address: ServerAddress) -> String {
        format!("boardcraft:session:{}", address.origin())
    }

    #[cfg(windows)]
    fn restore(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.screen = Screen::Loading;
        let read = cx.read_credentials(&Self::credential_target(self.address));
        self.request = Some(cx.spawn_in(w, async move |owner, cx| {
            let stored = read.await;
            _ = owner.update_in(cx, |view, w, cx| {
                match stored {
                    Ok(Some((marker, token))) => {
                        view.stored_session = Some(marker);
                        let client = std::str::from_utf8(&token)
                            .ok()
                            .and_then(|token| EditClient::with_bearer_at(view.address, token).ok());
                        if let Some(client) = client {
                            view.resolve(client, w, cx);
                        } else {
                            view.signed_out(w, cx);
                        }
                    }
                    Ok(None) => {
                        view.screen = Screen::SignIn;
                        view.sign_in.update(cx, |form, cx| form.reset("", w, cx));
                    }
                    Err(_) => view.screen = Screen::RetryStorage,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn submit(&mut self, credentials: Credentials, w: &mut Window, cx: &mut Context<Self>) {
        let address = self.address;
        let work = cx.background_executor().spawn(async move {
            let mut issued = String::new();
            let client = EditClient::sign_in_at_with_storage(address, credentials, |token| {
                issued.push_str(token);
                Ok::<(), EditError>(())
            });
            client.map(|client| (client, issued))
        });
        self.request = Some(cx.spawn_in(w, async move |view, cx| {
            let result = match work.await {
                #[cfg(windows)]
                Ok((client, token)) => {
                    // The marker lets a second window recognize a newer sign-in
                    // without putting the bearer or login in the credential name.
                    let marker = Uuid::new_v4().to_string();
                    let write = view.update_in(cx, |_, _, cx| {
                        cx.write_credentials(
                            &Self::credential_target(address),
                            &marker,
                            token.as_bytes(),
                        )
                    });
                    let saved = match write {
                        Ok(task) => task.await.is_ok(),
                        Err(_) => false,
                    };
                    if saved {
                        Ok((client, Some(marker)))
                    } else {
                        let _ = cx
                            .background_executor()
                            .spawn(async move { client.logout() })
                            .await;
                        Err(SignInFailure::Storage)
                    }
                }
                #[cfg(not(windows))]
                Ok((client, _)) => Ok((client, None)),
                Err(EditError::SessionRejected) => Err(SignInFailure::Rejected),
                Err(_) => Err(SignInFailure::Unavailable),
            };
            let _ = view.update_in(cx, |view, w, cx| {
                match result {
                    Ok((client, marker)) => {
                        view.stored_session = marker;
                        view.sign_in
                            .update(cx, |form, cx| form.clear_password(w, cx));
                        view.resolve(client, w, cx);
                    }
                    Err(failure) => {
                        view.screen = Screen::SignIn;
                        view.sign_in
                            .update(cx, |form, cx| form.fail(failure, w, cx));
                    }
                }
                cx.notify();
            });
        }));
    }
    fn resolve(&mut self, client: EditClient, w: &mut Window, cx: &mut Context<Self>) {
        self.screen = Screen::Loading;
        self.client = Some(client.clone());
        let work = cx.background_executor().spawn(async move {
            let result = client.resolve();
            (client, result)
        });
        self.request = Some(cx.spawn_in(w, async move |view, cx| {
            let (client, result) = work.await;
            _ = view.update_in(cx, |view, w, cx| match result {
                Ok(()) => view.mount(client, w, cx),
                Err(EditError::SessionRejected) => view.signed_out(w, cx),
                Err(_) => {
                    view.screen = Screen::Retry;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }
    fn mount(&mut self, client: EditClient, w: &mut Window, cx: &mut Context<Self>) {
        let mut transport =
            NativeSessionTransport::new(client.clone(), cx.background_executor().clone());
        cx.set_app_identity("com.mjc.boardcraft.desktop", boardcraft_ui::PRODUCT_NAME);
        let app = cx.to_async();
        let executor = cx.foreground_executor().clone();
        transport = transport.with_connected_alert(move |row| {
            let app = app.clone();
            let notification = gpui_kit::SystemNotification {
                tag: format!("boardcraft-{}", row.id).into(),
                title: row.title.clone().into(),
                body: row
                    .excerpt
                    .clone()
                    .unwrap_or_else(|| row.message.clone())
                    .into(),
                actions: Vec::new(),
            };
            executor
                .spawn(async move {
                    app.update(|cx| cx.show_system_notification(notification));
                })
                .detach();
        });
        if let Some(root) = std::env::var_os("LOCALAPPDATA") {
            transport = transport.draft_directory(
                std::path::PathBuf::from(root)
                    .join(boardcraft_ui::DATA_DIRECTORY)
                    .join(format!(
                        "origin-{}-{}",
                        self.address.host(),
                        self.address.port()
                    )),
            );
        }
        let transport = Rc::new(transport);
        let appearance = Rc::new(Cell::new(platform_appearance(w)));
        let session = Session::new(transport.clone())
            .with_file_picker(pick_files)
            .with_file_saver(boardcraft_ui::session::native_file_saver)
            .with_audio_out(Rc::new(boardcraft_ui::media::SystemAudio))
            .with_local_clock(local_clock)
            .with_date_field_order(date_field_order)
            .with_local_offset(local_offset)
            .with_local_offset_at(local_offset_at)
            .with_platform_appearance({
                let appearance = appearance.clone();
                move || Some(appearance.get())
            });
        #[cfg(windows)]
        let session = {
            let executor = cx.background_executor().clone();
            let clipboard_executor = executor.clone();
            session
                .with_rich_clipboard_reader(move || {
                    boardcraft_ui::session::native_rich_clipboard(&clipboard_executor)
                })
                .with_rich_clipboard_writer(boardcraft_ui::session::native_write_rich_clipboard)
                .with_text_clipboard_writer(|text| {
                    boardcraft_ui::session::native_write_rich_clipboard(
                        &boardcraft_ui::session::ClipboardPaste {
                            text: text.into(),
                            ..Default::default()
                        },
                    )
                })
                .with_external_url_launcher(move |url| {
                    Box::pin(executor.spawn(async move { try_open_external_url(&url) }))
                })
        };
        let destination = self.destination;
        let workspace = cx.new(|cx| {
            Workspace::new(
                session,
                transport,
                UiPresentation::Desktop,
                destination,
                w,
                cx,
            )
        });
        let weak_workspace = workspace.downgrade();
        let handle = w.window_handle();
        cx.on_system_notification_response(move |response, cx| {
            let Some(id) = response
                .tag
                .strip_prefix("boardcraft-")
                .and_then(|s| Uuid::parse_str(s).ok())
            else {
                return;
            };
            let _ = handle.update(cx, |_, w, cx| {
                w.activate_window();
                let _ = weak_workspace.update(cx, |workspace, cx| {
                    workspace.activate_notification(id, w, cx)
                });
            });
        });
        self.events.truncate(1);
        self.events
            .push(cx.subscribe_in(&workspace, w, |view, _, event, w, cx| {
                match event {
                    WorkspaceEvent::LogOut => view.logout(w, cx),
                    WorkspaceEvent::TeamsChanged(_)
                    | WorkspaceEvent::UsersChanged(_)
                    | WorkspaceEvent::ApiKeysChanged(_)
                    | WorkspaceEvent::PersonalSettingsChanged(_)
                    | WorkspaceEvent::PermissionsChanged(_)
                    | WorkspaceEvent::OwnershipChanged(_)
                    | WorkspaceEvent::SessionsChanged(_)
                    | WorkspaceEvent::SearchClosed(_)
                    | WorkspaceEvent::NotificationsOpened(_) => {}
                    WorkspaceEvent::SessionRejected => view.signed_out(w, cx),
                    WorkspaceEvent::BoardChanged(destination) => {
                        view.destination = *destination;
                        if view.history.get(view.history_index) != Some(destination) {
                            if view.history_index > 0
                                && view.history.get(view.history_index - 1) == Some(destination)
                            {
                                // Shared Back (overlay or its own retained route)
                                // reached the destination before this one: keep
                                // the forward entry reachable from the toolbar.
                                view.history_index -= 1;
                            } else if view.history.get(view.history_index + 1) == Some(destination)
                            {
                                view.history_index += 1;
                            } else {
                                view.history.truncate(view.history_index + 1);
                                view.history.push(*destination);
                                view.history_index = view.history.len() - 1;
                            }
                        }
                    }
                    WorkspaceEvent::LinkedItemChanged { destination, .. } => {
                        view.destination = Some(*destination);
                    }
                    WorkspaceEvent::MyWorkOpened
                    | WorkspaceEvent::ChatsOpened(_)
                    | WorkspaceEvent::WorkspaceOpened(_) => view.destination = None,
                    WorkspaceEvent::OpenWindow(destination) => open_with_client(
                        view.address,
                        *destination,
                        view.client.clone(),
                        view.stored_session.clone(),
                        cx,
                    ),
                    WorkspaceEvent::ChangeServer(address) => view.change_server(*address, w, cx),
                }
            }));
        self.events
            .push(cx.observe_window_appearance(w, move |view, w, cx| {
                appearance.set(platform_appearance(w));
                if let Some(workspace) = &view.workspace {
                    workspace.update(cx, Workspace::platform_appearance_changed);
                }
            }));
        self.client = Some(client.clone());
        self.workspace = Some(workspace);
        self.screen = Screen::Workspace;
        self.start_feed(client, w, cx);
        cx.notify();
    }
    fn signed_out(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.history = vec![None];
        self.history_index = 0;
        if let Some(feed) = self.feed.take() {
            feed.store(true, Ordering::Relaxed);
        }
        self.workspace = None;
        self.client = None;
        self.events.truncate(1);
        #[cfg(windows)]
        if let Some(marker) = self.stored_session.take() {
            let target = Self::credential_target(self.address);
            let read = cx.read_credentials(&target);
            self.screen = Screen::Loading;
            self.request = Some(cx.spawn_in(w, async move |owner, cx| {
                let cleared = match read.await {
                    Ok(Some((current, _))) if current == marker => {
                        match owner.update_in(cx, |_, _, cx| cx.delete_credentials(&target)) {
                            Ok(delete) => delete.await.is_ok(),
                            Err(_) => false,
                        }
                    }
                    Ok(_) => true,
                    Err(_) => false,
                };
                _ = owner.update_in(cx, |view, w, cx| {
                    view.screen = Screen::SignIn;
                    view.sign_in.update(cx, |form, cx| {
                        if !cleared {
                            form.set_message(
                                "Session ended. Could not remove the stored sign-in.",
                                cx,
                            );
                        }
                        form.focus_first(w, cx);
                    });
                    cx.notify();
                });
            }));
        } else {
            self.screen = Screen::SignIn;
        }
        #[cfg(not(windows))]
        {
            self.screen = Screen::SignIn;
        }
        self.sign_in.update(cx, |sign_in, cx| {
            sign_in.reset("Session expired. Sign in again.", w, cx)
        });
        cx.notify();
    }
    fn logout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(client), Some(workspace)) = (self.client.clone(), self.workspace.clone()) else {
            return;
        };
        if workspace.read(cx).is_busy(cx) {
            return;
        }
        workspace.update(cx, |view, cx| view.set_busy(true, cx));
        let work = cx
            .background_executor()
            .spawn(async move { client.logout() });
        self.request = Some(cx.spawn_in(w, async move |view, cx| {
            let result = work.await;
            _ = view.update_in(cx, |view, w, cx| {
                if result.is_ok() {
                    view.signed_out(w, cx);
                    view.sign_in
                        .update(cx, |sign_in, cx| sign_in.set_message("", cx));
                } else if let Some(workspace) = &view.workspace {
                    workspace.update(cx, |view, cx| {
                        view.set_busy(false, cx);
                        view.set_message("Could not log out. Try again.".into(), cx);
                    });
                }
                cx.notify();
            });
        }));
    }
    /// The shared top bar or title-bar menu selected another Boardcraft
    /// server. Stop the current feed, keep the old server's stored sign-in,
    /// and restore or sign in against the new origin.
    fn change_server(&mut self, address: ServerAddress, w: &mut Window, cx: &mut Context<Self>) {
        if address == self.address {
            return;
        }
        if let Some(feed) = self.feed.take() {
            feed.store(true, Ordering::Relaxed);
        }
        self.workspace = None;
        self.client = None;
        self.stored_session = None;
        self.destination = None;
        self.address = address;
        self.menu_open = false;
        self.history = vec![None];
        self.history_index = 0;
        self.events.truncate(1);
        crate::remember_server(address);
        self.sign_in
            .update(cx, |form, cx| form.set_server(address.origin(), w, cx));
        self.sign_in.update(cx, |form, cx| form.reset("", w, cx));
        #[cfg(windows)]
        self.restore(w, cx);
        #[cfg(not(windows))]
        {
            self.screen = Screen::SignIn;
        }
        cx.notify();
    }

    fn history_step(&mut self, delta: i32, w: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let target = self.history_index as i32 + delta;
        if target < 0 || target as usize >= self.history.len() {
            return;
        }
        self.history_index = target as usize;
        let destination = self.history[self.history_index];
        workspace.update(cx, |workspace, cx| {
            workspace.navigate(destination, w, cx);
        });
    }

    fn menu_action(&mut self, action: DesktopMenuAction, w: &mut Window, cx: &mut Context<Self>) {
        self.menu_open = false;
        let Some(workspace) = self.workspace.clone() else {
            cx.notify();
            return;
        };
        match action {
            DesktopMenuAction::Back => {
                let consumed = workspace.update(cx, |workspace, cx| {
                    workspace.desktop_menu(DesktopMenuAction::Back, w, cx)
                });
                if !consumed {
                    self.history_step(-1, w, cx);
                }
            }
            DesktopMenuAction::Forward => self.history_step(1, w, cx),
            other => {
                workspace.update(cx, |workspace, cx| {
                    workspace.desktop_menu(other, w, cx);
                });
            }
        }
        cx.notify();
    }

    fn titlebar_menu(&self, _window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = self.workspace.is_some();
        let can_forward = connected && self.history_index + 1 < self.history.len();
        let can_copy = connected && self.destination.is_some();
        let item = |id: &'static str,
                    label: &'static str,
                    enabled: bool,
                    action: DesktopMenuAction| {
            Button::new(id)
                .ghost()
                .w_full()
                .justify_start()
                .disabled(!enabled)
                .child(div().flex_1().truncate().child(label))
                .on_click(
                    cx.listener(move |view, _, window, cx| view.menu_action(action, window, cx)),
                )
        };
        div()
            .id("desktop-title-menu-content")
            .w(px(230.))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .child(item(
                "desktop-title-menu-back",
                "Back",
                connected,
                DesktopMenuAction::Back,
            ))
            .child(item(
                "desktop-title-menu-forward",
                "Forward",
                can_forward,
                DesktopMenuAction::Forward,
            ))
            .child(item(
                "desktop-title-menu-refresh",
                "Refresh",
                connected,
                DesktopMenuAction::Refresh,
            ))
            .child(div().h(px(1.)).my_1().bg(cx.theme().border))
            .child(item(
                "desktop-title-menu-home",
                "Home",
                connected,
                DesktopMenuAction::Home,
            ))
            .child(item(
                "desktop-title-menu-workspaces",
                "Workspaces",
                connected,
                DesktopMenuAction::Workspaces,
            ))
            .child(item(
                "desktop-title-menu-search",
                "Search",
                connected,
                DesktopMenuAction::Search,
            ))
            .child(item(
                "desktop-title-menu-copy-link",
                "Copy link",
                can_copy,
                DesktopMenuAction::CopyLink,
            ))
            .child(div().h(px(1.)).my_1().bg(cx.theme().border))
            .child(item(
                "desktop-title-menu-connection",
                "Connection settings",
                connected,
                DesktopMenuAction::ConnectionSettings,
            ))
    }

    fn title_bar(&self, _window: &Window, cx: &mut Context<Self>) -> TitleBar {
        let connected = self.workspace.is_some();
        let can_forward = connected && self.history_index + 1 < self.history.len();
        let open_weak = cx.weak_entity();
        let content_weak = cx.weak_entity();
        let menu = Popover::new("desktop-title-menu-popover")
            .anchor(Anchor::TopLeft)
            .offset(px(4.))
            .open(self.menu_open)
            .on_open_change(move |open, _, cx| {
                _ = open_weak.update(cx, |view, cx| {
                    view.menu_open = *open;
                    cx.notify();
                });
            })
            .trigger(
                Button::new("desktop-title-menu")
                    .ghost()
                    .small()
                    .icon(IconName::Menu)
                    .accessibility_label("Menu"),
            )
            .content(move |_, window, cx| {
                let Some(view) = content_weak.upgrade() else {
                    return div().into_any_element();
                };
                view.update(cx, |view, cx| {
                    view.titlebar_menu(window, cx).into_any_element()
                })
            });
        let back = Button::new("desktop-title-back")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .accessibility_label("Back")
            .disabled(!connected)
            .on_click(cx.listener(|view, _, window, cx| {
                view.menu_action(DesktopMenuAction::Back, window, cx)
            }));
        let forward = Button::new("desktop-title-forward")
            .ghost()
            .small()
            .icon(IconName::ArrowRight)
            .accessibility_label("Forward")
            .disabled(!can_forward)
            .on_click(cx.listener(|view, _, window, cx| {
                view.menu_action(DesktopMenuAction::Forward, window, cx)
            }));
        let refresh = Button::new("desktop-title-refresh")
            .ghost()
            .small()
            .icon(IconName::RefreshCw)
            .accessibility_label("Refresh")
            .disabled(!connected)
            .on_click(cx.listener(|view, _, window, cx| {
                view.menu_action(DesktopMenuAction::Refresh, window, cx)
            }));
        TitleBar::new().child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_1()
                .child(menu)
                .child(back)
                .child(forward)
                .child(refresh)
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .justify_center()
                        .child(div().text_sm().child(boardcraft_ui::PRODUCT_NAME)),
                ),
        )
    }

    fn start_feed(&mut self, client: EditClient, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(feed) = self.feed.take() {
            feed.store(true, Ordering::Relaxed);
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.feed = Some(stop.clone());
        let worker_stop = stop.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // A dropped feed reconnects from the last applied sequence. The
            // retained history closes the gap; a rejected session stops.
            let mut last = None;
            while !worker_stop.load(Ordering::Relaxed) {
                match client.subscribe_changes_from(last) {
                    Ok(mut feed) => loop {
                        if worker_stop.load(Ordering::Relaxed) {
                            return;
                        }
                        match feed.next() {
                            Ok(event) => {
                                last = Some(event.seq);
                                if sender.send(Ok(event)).is_err() {
                                    return;
                                }
                            }
                            Err(EditError::SessionRejected) => {
                                let _ = sender.send(Err(EditError::SessionRejected));
                                return;
                            }
                            Err(_) => break,
                        }
                    },
                    Err(EditError::SessionRejected) => {
                        let _ = sender.send(Err(EditError::SessionRejected));
                        return;
                    }
                    Err(_) => (),
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        });
        cx.spawn_in(w, async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let events = receiver.try_iter().collect::<Vec<_>>();
                if view
                    .update_in(cx, |view, w, cx| {
                        for outcome in events {
                            let event = match outcome {
                                Ok(event) => event,
                                Err(_) => {
                                    view.signed_out(w, cx);
                                    return;
                                }
                            };
                            if let Some(workspace) = &view.workspace {
                                workspace.update(cx, |view, cx| view.receive_change(event, w, cx));
                            }
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
    }
}
fn open_with_client(
    address: ServerAddress,
    destination: BoardDestination,
    client: Option<EditClient>,
    marker: Option<String>,
    cx: &mut App,
) {
    gpui_kit::open_window(window_options(), cx, |w, cx| {
        w.set_window_title(boardcraft_ui::PRODUCT_NAME);
        cx.new(|cx| {
            let mut view = Connected::new(address, Some(destination), w, cx);
            if let Some(client) = client {
                view.stored_session = marker;
                view.resolve(client, w, cx);
            }
            view
        })
    })
    .expect("open board window");
}
impl Drop for Connected {
    fn drop(&mut self) {
        if let Some(feed) = &self.feed {
            feed.store(true, Ordering::Relaxed);
        }
    }
}
impl Render for Connected {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body: AnyElement = if let Some(workspace) = &self.workspace {
            workspace.clone().into_any_element()
        } else if matches!(self.screen, Screen::SignIn) {
            self.sign_in.clone().into_any_element()
        } else {
            #[cfg(windows)]
            if matches!(self.screen, Screen::RetryStorage) {
                LoginForm::status(
                    Button::new("continue")
                        .on_click(cx.listener(|view, _, w, cx| view.restore(w, cx))),
                    "Retry storage",
                    "Could not access the stored session.",
                )
                .into_any_element()
            } else if matches!(self.screen, Screen::Retry) {
                LoginForm::retry(
                    Button::new("continue").on_click(cx.listener(|view, _, w, cx| {
                        if let Some(client) = view.client.clone() {
                            view.resolve(client, w, cx);
                        }
                    })),
                    "",
                )
                .into_any_element()
            } else {
                LoginForm::loading().into_any_element()
            }
            #[cfg(not(windows))]
            {
                if matches!(self.screen, Screen::Retry) {
                    LoginForm::retry(
                        Button::new("continue").on_click(cx.listener(|view, _, w, cx| {
                            if let Some(client) = view.client.clone() {
                                view.resolve(client, w, cx);
                            }
                        })),
                        "",
                    )
                    .into_any_element()
                } else {
                    LoginForm::loading().into_any_element()
                }
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.title_bar(window, cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
