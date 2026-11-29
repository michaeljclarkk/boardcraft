//! Windows lifecycle and transport adapter for the one shared application UI.
use boardcraft_mobile_edit_client::{Credentials, EditClient, EditError, UserTimeFormat};
use boardcraft_ui::{
    LoginForm, SignIn, SignInFailure, SignInSubmitted, UiPresentation,
    session::{NativeSessionTransport, Session},
    workspace::{Workspace, WorkspaceEvent},
};
use gpui_kit::{component::button::Button, *};
use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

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

enum Screen {
    SignIn,
    Loading,
    Retry,
    Workspace,
}
pub(super) struct Connected {
    port: u16,
    destination: Option<Uuid>,
    screen: Screen,
    sign_in: Entity<SignIn>,
    client: Option<EditClient>,
    workspace: Option<Entity<Workspace>>,
    events: Vec<Subscription>,
    message: String,
    feed: Option<Arc<AtomicBool>>,
    request: Option<Task<()>>,
}

#[cfg(windows)]
fn configured_session(port: u16) -> Result<Option<EditClient>, ()> {
    match (
        std::env::var_os("BOARDCRAFT_SESSION_ORIGIN"),
        std::env::var_os("BOARDCRAFT_SESSION_TOKEN"),
    ) {
        (None, None) => Ok(None),
        (Some(origin), Some(token))
            if origin.to_str() == Some(&format!("http://127.0.0.1:{port}")) =>
        {
            EditClient::with_bearer(port, token.to_str().ok_or(())?)
                .map(Some)
                .map_err(|_| ())
        }
        _ => Err(()),
    }
}

pub(super) fn open(port: u16, destination: Option<Uuid>, cx: &mut App) {
    gpui_kit::open_window(WindowOptions::default(), cx, |w, cx| {
        cx.new(|cx| Connected::new(port, destination, w, cx))
    })
    .expect("open connected board window");
    cx.activate(true);
}

impl Connected {
    fn new(port: u16, destination: Option<Uuid>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let sign_in = cx.new(|cx| SignIn::new(UiPresentation::Desktop, w, cx));
        let events =
            vec![
                cx.subscribe_in(&sign_in, w, |view, _, event: &SignInSubmitted, w, cx| {
                    if let Some(credentials) = event.take_credentials() {
                        view.submit(credentials, w, cx);
                    }
                }),
            ];
        let mut view = Self {
            port,
            destination,
            screen: Screen::SignIn,
            sign_in,
            client: None,
            workspace: None,
            events,
            message: String::new(),
            feed: None,
            request: None,
        };
        #[cfg(windows)]
        match configured_session(port) {
            Ok(Some(client)) => view.resolve(client, w, cx),
            Ok(None) => (),
            Err(()) => view.sign_in.update(cx, |sign_in, cx| {
                sign_in.set_message("Session configuration ignored. Sign in to continue.", cx)
            }),
        }
        view
    }
    fn submit(&mut self, credentials: Credentials, w: &mut Window, cx: &mut Context<Self>) {
        let port = self.port;
        self.message.clear();
        let work = cx
            .background_executor()
            .spawn(async move { EditClient::sign_in(port, credentials) });
        self.request = Some(cx.spawn_in(w, async move |view, cx| {
            let result = work.await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.sign_in
                    .update(cx, |sign_in, cx| sign_in.clear_password(w, cx));
                match result {
                    Ok(client) => view.resolve(client, w, cx),
                    Err(error) => {
                        view.screen = Screen::SignIn;
                        view.sign_in.update(cx, |sign_in, cx| {
                            sign_in.fail(
                                if error == EditError::SessionRejected {
                                    SignInFailure::Rejected
                                } else {
                                    SignInFailure::Unavailable
                                },
                                w,
                                cx,
                            )
                        });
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
                    view.message = "Could not load session. Try again.".into();
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }
    fn mount(&mut self, client: EditClient, w: &mut Window, cx: &mut Context<Self>) {
        let mut transport =
            NativeSessionTransport::new(client.clone(), cx.background_executor().clone());
        if let Some(root) = std::env::var_os("LOCALAPPDATA") {
            transport = transport.draft_directory(
                std::path::PathBuf::from(root)
                    .join("boardcraft")
                    .join(format!("origin-{}", self.port)),
            );
        }
        let transport = Rc::new(transport);
        let session = Session::new(transport.clone()).with_local_clock(local_clock);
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
        self.events.truncate(1);
        self.events
            .push(cx.subscribe_in(&workspace, w, |view, _, event, w, cx| {
                match event {
                    WorkspaceEvent::LogOut => view.logout(w, cx),
                    WorkspaceEvent::SessionRejected => view.signed_out(w, cx),
                    WorkspaceEvent::BoardChanged(board) => view.destination = *board,
                    WorkspaceEvent::OpenWindow(address) => {
                        if let Some(id) = address
                            .rsplit('/')
                            .next()
                            .and_then(|s| Uuid::parse_str(s).ok())
                        {
                            let port = view.port;
                            open_with_client(port, id, view.client.clone(), cx);
                        }
                    }
                }
            }));
        self.client = Some(client.clone());
        self.workspace = Some(workspace);
        self.screen = Screen::Workspace;
        self.message.clear();
        self.start_feed(client, w, cx);
        cx.notify();
    }
    fn signed_out(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(feed) = self.feed.take() {
            feed.store(true, Ordering::Relaxed);
        }
        self.workspace = None;
        self.client = None;
        self.events.truncate(1);
        self.screen = Screen::SignIn;
        self.message.clear();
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
    fn start_feed(&mut self, client: EditClient, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(feed) = self.feed.take() {
            feed.store(true, Ordering::Relaxed);
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.feed = Some(stop.clone());
        let worker_stop = stop.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let Ok(mut feed) = client.subscribe_changes() else {
                return;
            };
            while !worker_stop.load(Ordering::Relaxed) {
                match feed.next() {
                    Ok(event) => {
                        if sender.send(event).is_err() {
                            return;
                        }
                    }
                    Err(_) => return,
                }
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
                        if let Some(workspace) = &view.workspace {
                            for event in events {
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
fn open_with_client(port: u16, board: Uuid, client: Option<EditClient>, cx: &mut App) {
    gpui_kit::open_window(WindowOptions::default(), cx, |w, cx| {
        cx.new(|cx| {
            let mut view = Connected::new(port, Some(board), w, cx);
            if let Some(client) = client {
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(workspace) = &self.workspace {
            return workspace.clone().into_any_element();
        }
        if matches!(self.screen, Screen::SignIn) {
            return self.sign_in.clone().into_any_element();
        }
        let form =
            if matches!(self.screen, Screen::Retry) {
                LoginForm::new(Button::new("continue").label("Retry loading").on_click(
                    cx.listener(|view, _, w, cx| {
                        if let Some(client) = view.client.clone() {
                            view.resolve(client, w, cx);
                        }
                    }),
                ))
                .message(self.message.clone())
            } else {
                LoginForm::new(Button::new("continue")).loading(true)
            };
        div().size_full().p_4().child(form).into_any_element()
    }
}
