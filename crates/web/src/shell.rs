//! Browser binding, history and transport adapter. Product screens live in boardcraft-ui.
use crate::{binding, board_transport::BrowserSessionTransport, session};
use boardcraft_mobile_edit_client::{
    CellValue, Credentials, DISPOSABLE_VIEWER, EditError, UserTimeFormat,
};
use boardcraft_ui::{
    LoginForm, SignIn, SignInFailure, SignInSubmitted, UiPresentation,
    session::{ExternalUrlTarget, Session},
    workspace::{Workspace, WorkspaceEvent},
};
use gpui_kit::{component::button::Button, *};
use std::rc::Rc;
use uuid::Uuid;
use wasm_bindgen::{JsCast, closure::Closure};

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
#[derive(Clone, Copy, PartialEq, Eq)]
enum HostKind {
    Unknown,
    Authenticated,
    Viewer,
}
pub(super) struct Shell {
    host: HostKind,
    screen: Screen,
    destination: Option<Uuid>,
    binding: Option<String>,
    sign_in: Entity<SignIn>,
    workspace: Option<Entity<Workspace>>,
    message: &'static str,
    logging_out: bool,
    request: Option<Task<()>>,
    events: Vec<Subscription>,
    changes: Option<web_sys::BroadcastChannel>,
    _changed: Closure<dyn FnMut()>,
    history: Closure<dyn FnMut()>,
}
impl Shell {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let sign_in = cx.new(|cx| SignIn::new(UiPresentation::Desktop, w, cx));
        let events =
            vec![
                cx.subscribe_in(&sign_in, w, |shell, _, event: &SignInSubmitted, w, cx| {
                    if let Some(credentials) = event.take_credentials() {
                        shell.submit(credentials, w, cx);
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
                let _ = weak.update(cx, |s: &mut Self, cx| {
                    s.destination = address();
                    if let Some(view) = &s.workspace {
                        view.update(cx, |view, cx| view.navigate(s.destination, w, cx));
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
            host: HostKind::Unknown,
            screen: Screen::Checking,
            destination: address(),
            binding: None,
            sign_in,
            workspace: None,
            message: "",
            logging_out: false,
            request: None,
            events,
            changes,
            _changed: changed,
            history,
        };
        shell.check(w, cx);
        shell
    }
    fn signed_out(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.workspace = None;
        self.binding = None;
        self.events.truncate(1);
        self.logging_out = false;
        self.message = "";
        self.screen = Screen::SignIn;
        self.sign_in
            .update(cx, |sign_in, cx| sign_in.reset("", w, cx));
        cx.notify();
    }
    fn check(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.logging_out = false;
        self.screen = Screen::Checking;
        self.events.truncate(1);
        if self.host == HostKind::Viewer {
            self.screen = Screen::SignedIn;
            self.load(w, cx);
            return;
        }
        let executor = cx.background_executor().clone();
        let discover = self.host == HostKind::Unknown;
        self.request = Some(cx.spawn_in(w, async move |view, cx| {
            if discover {
                let host = session::viewer_board(&executor).await;
                let _ = view.update_in(cx, |view, w, cx| match host {
                    Ok(board) => {
                        view.host = if board.is_some() {
                            view.binding = Some(DISPOSABLE_VIEWER.to_owned());
                            HostKind::Viewer
                        } else {
                            HostKind::Authenticated
                        };
                        view.check(w, cx);
                    }
                    Err(_) => {
                        view.screen = Screen::Unavailable;
                        cx.notify();
                    }
                });
                return;
            }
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

    fn submit(&mut self, credentials: Credentials, w: &mut Window, cx: &mut Context<Self>) {
        self.message = "";
        let executor = cx.background_executor().clone();
        self.request = Some(cx.spawn_in(w, async move |view, cx| {
            let result = session::sign_in(&credentials, &executor).await;
            drop(credentials);
            let result = match result {
                Ok(binding) => {
                    if binding::save(&binding).await.is_err() {
                        let _ = session::logout(&binding, &executor).await;
                        Err(SignInFailure::Storage)
                    } else {
                        Ok(binding)
                    }
                }
                Err(error) => Err(if error == EditError::SessionRejected {
                    SignInFailure::Rejected
                } else {
                    SignInFailure::Unavailable
                }),
            };
            let _ = view.update_in(cx, |view, w, cx| {
                view.sign_in
                    .update(cx, |sign_in, cx| sign_in.clear_password(w, cx));
                match result {
                    Ok(_) => view.check(w, cx),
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
            binding,
            cx.background_executor().clone(),
        ));
        let session = Session::new(adapter.clone())
            .with_file_picker(crate::file_picker::pick)
            .with_local_clock(local_clock)
            .with_external_url_opener(open_external_url);
        let session = if has_screen_color_picker() {
            session.with_screen_color_picker(pick_screen_color)
        } else {
            session
        };
        let destination = self.destination;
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
            .push(cx.subscribe_in(&workspace, w, |shell, _, event, w, cx| {
                match event {
                    WorkspaceEvent::BoardChanged(board) => {
                        if shell.destination != *board {
                            shell.destination = *board;
                            let path = board.map_or_else(
                                || "/web/".to_owned(),
                                |id| format!("/web/boards/{id}"),
                            );
                            if let Some(history) = web_sys::window().and_then(|b| b.history().ok())
                            {
                                let _ = history.push_state_with_url(
                                    &wasm_bindgen::JsValue::NULL,
                                    "",
                                    Some(&path),
                                );
                            }
                        }
                    }
                    WorkspaceEvent::LogOut => shell.logout(w, cx),
                    WorkspaceEvent::SessionRejected => shell.check(w, cx),
                    WorkspaceEvent::OpenWindow(address) => {
                        if let Some(id) = address
                            .rsplit('/')
                            .next()
                            .and_then(|s| Uuid::parse_str(s).ok())
                        {
                            if let Some(browser) = web_sys::window() {
                                let _ = browser.open_with_url(&format!("/web/boards/{id}"));
                            }
                        }
                    }
                }
            }));
        self.workspace = Some(workspace);
        self.screen = Screen::SignedIn;
        cx.notify();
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
            let acknowledged = session::logout(&binding, &executor).await.is_ok();
            let forgotten = acknowledged && binding::forget(&binding).await.is_ok();
            let _ = shell.update_in(cx, |shell, w, cx| {
                shell.logging_out = false;
                if forgotten {
                    shell.signed_out(w, cx);
                } else if acknowledged {
                    shell.screen = Screen::StorageUnavailable;
                    shell.workspace = None;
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
fn address() -> Option<Uuid> {
    web_sys::window()?
        .location()
        .pathname()
        .ok()?
        .strip_prefix("/web/boards/")
        .and_then(|id| Uuid::parse_str(id).ok())
}
impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(workspace) = &self.workspace {
            return workspace.clone().into_any_element();
        }
        if matches!(self.screen, Screen::SignIn) {
            return self.sign_in.clone().into_any_element();
        }
        let form = if matches!(self.screen, Screen::Checking) {
            LoginForm::new(Button::new("continue")).loading(true)
        } else {
            LoginForm::new(
                Button::new("continue")
                    .label("Retry")
                    .on_click(cx.listener(|shell, _, w, cx| shell.check(w, cx))),
            )
            .message(self.message)
        };
        div().size_full().p_4().child(form).into_any_element()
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
        let _ = &self.history;
    }
}
