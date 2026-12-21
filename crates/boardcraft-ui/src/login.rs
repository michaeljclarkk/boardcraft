//! Shared sign-in controls. Session and credential handling stay with the host shell.
use crate::UiPresentation;
use boardcraft_client::{Credentials, ServerAddress};
use gpui_kit::{
    App, AppContext, Context, Div, Entity, EventEmitter, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, RenderOnce, SharedString, StatefulInteractiveElement,
    Styled, StyledImage, Subscription, TestSupportExt, Window,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
    },
    div, px, relative,
};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SignInStep {
    Identifier,
    Password,
    ChangePassword,
    Forgot,
    Sent,
}

/// A single submitted request. The session shell takes the credentials once.
/// Credentials deliberately have no debug representation.
pub struct SignInSubmitted {
    credentials: RefCell<Option<Credentials>>,
    reset_login: RefCell<Option<String>>,
    server: RefCell<Option<ServerAddress>>,
}
impl SignInSubmitted {
    pub fn take_reset_login(&self) -> Option<String> {
        self.reset_login.borrow_mut().take()
    }
    pub fn take_credentials(&self) -> Option<Credentials> {
        self.credentials.borrow_mut().take()
    }
    /// The parsed server typed on the mobile sign-in screen, when that host
    /// offers the field. Native shells use it to select their connection.
    pub fn take_server(&self) -> Option<ServerAddress> {
        self.server.borrow_mut().take()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum SignInFailure {
    ChangePassword,
    Rejected,
    Unavailable,
    Storage,
}

/// The same retained two-step sign-in journey on every host. Shells own remote
/// authentication and session storage, and report their result through `fail`.
pub struct SignIn {
    identifier: Entity<InputState>,
    password: Entity<InputState>,
    replacement: Entity<InputState>,
    server: Option<Entity<InputState>>,
    step: SignInStep,
    pending: bool,
    message: SharedString,
    presentation: UiPresentation,
    _events: Vec<Subscription>,
}
impl EventEmitter<SignInSubmitted> for SignIn {}

impl SignIn {
    pub fn new(presentation: UiPresentation, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let identifier = cx.new(|cx| InputState::new(window, cx).placeholder("Username or email"));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let replacement = cx.new(|cx| InputState::new(window, cx).masked(true));
        let events: Vec<Subscription> = [&identifier, &password, &replacement]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(input, window, |view, source, event, window, cx| {
                    // A queued event from the previous input must not submit the next step.
                    let active = match view.step {
                        SignInStep::Identifier | SignInStep::Forgot => &view.identifier,
                        SignInStep::Password => &view.password,
                        SignInStep::ChangePassword => &view.replacement,
                        SignInStep::Sent => return,
                    };
                    if source != active || view.pending {
                        return;
                    }
                    match event {
                        InputEvent::PressEnter { .. } => view.advance(window, cx),
                        InputEvent::Change if !view.message.is_empty() => {
                            view.message = SharedString::default();
                            cx.notify();
                        }
                        _ => {}
                    }
                })
            })
            .collect();
        let mut view = Self {
            identifier,
            password,
            replacement,
            server: None,
            step: SignInStep::Identifier,
            pending: false,
            message: SharedString::default(),
            presentation,
            _events: events,
        };
        // The Android shell reaches a PC server over the LAN, so the
        // mobile sign-in offers the Boardcraft origin beside the account.
        if presentation.is_touch() {
            view.ensure_server(window, cx);
        }
        view.focus_first(window, cx);
        view
    }

    fn ensure_server(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(server) = &self.server {
            return server.clone();
        }
        let server =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://192.168.1.20:5085"));
        let subscription = cx.subscribe_in(&server, window, |view, _, event, window, cx| {
            if view.pending || view.step != SignInStep::Identifier {
                return;
            }
            match event {
                InputEvent::PressEnter { .. } => view.advance(window, cx),
                InputEvent::Change if !view.message.is_empty() => {
                    view.message = SharedString::default();
                    cx.notify();
                }
                _ => {}
            }
        });
        self._events.push(subscription);
        self.server = Some(server.clone());
        server
    }

    /// Prefill the mobile server field with the address this shell is using.
    pub fn set_server(
        &mut self,
        value: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let server = self.ensure_server(window, cx);
        server.update(cx, |server, cx| {
            server.set_value(value.into(), window, cx);
        });
    }

    fn submitted_server(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ServerAddress> {
        let value = self.server.as_ref()?.read(cx).value().to_string();
        match ServerAddress::parse_input(&value) {
            Ok(address) => Some(address),
            Err(message) => {
                self.step = SignInStep::Identifier;
                self.message = message.into();
                self.pending = false;
                cx.notify();
                None
            }
        }
    }

    pub fn focus_first(&self, window: &mut Window, cx: &mut App) {
        let input = match self.step {
            SignInStep::Identifier | SignInStep::Forgot => &self.identifier,
            SignInStep::Sent => return,
            SignInStep::Password => &self.password,
            SignInStep::ChangePassword => &self.replacement,
        };
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn set_pending(&mut self, pending: bool, cx: &mut Context<Self>) {
        self.pending = pending;
        cx.notify();
    }
    pub fn set_message(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.message = message.into();
        cx.notify();
    }
    pub fn clear_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replacement
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.password
            .update(cx, |password, cx| password.set_value("", window, cx));
    }

    pub fn reset(
        &mut self,
        message: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending = false;
        self.step = SignInStep::Identifier;
        self.message = message.into();
        self.identifier
            .update(cx, |identifier, cx| identifier.set_value("", window, cx));
        self.clear_password(window, cx);
        self.focus_first(window, cx);
        cx.notify();
    }

    pub fn fail(&mut self, failure: SignInFailure, window: &mut Window, cx: &mut Context<Self>) {
        self.pending = false;
        self.step = SignInStep::Password;
        self.message = match failure {
            SignInFailure::ChangePassword => {
                self.step = SignInStep::ChangePassword;
                self.replacement
                    .update(cx, |field, cx| field.set_value("", window, cx));
                self.focus_first(window, cx);
                cx.notify();
                return;
            }
            SignInFailure::Rejected => "Incorrect username or password.",
            SignInFailure::Unavailable => "Sign-in unavailable. Try again.",
            SignInFailure::Storage => "Could not store session. Try again.",
        }
        .into();
        if !matches!(failure, SignInFailure::Rejected) {
            self.clear_password(window, cx);
        }
        self.focus_first(window, cx);
        cx.notify();
    }

    /// Consume Back while a request is pending; otherwise return to identifier.
    /// `false` means the shell may leave this screen.
    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.pending {
            return true;
        }
        if self.step == SignInStep::Identifier {
            return false;
        }
        self.step = SignInStep::Identifier;
        self.message = SharedString::default();
        self.clear_password(window, cx);
        self.focus_first(window, cx);
        cx.notify();
        true
    }

    fn forgot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.clear_password(window, cx);
        self.step = SignInStep::Forgot;
        self.message = SharedString::default();
        self.focus_first(window, cx);
        cx.notify();
    }

    pub fn reset_result(&mut self, sent: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.step != SignInStep::Forgot || !self.pending {
            return;
        }
        self.pending = false;
        if sent {
            self.step = SignInStep::Sent;
            self.message = "If your account is active, your administrator can see your reset request. Contact them for your new password.".into();
        } else {
            self.message = "Could not complete this request. Please retry.".into();
            self.focus_first(window, cx);
        }
        cx.notify();
    }

    fn replacement_error(&self, cx: &App) -> Option<&'static str> {
        let value = self.replacement.read(cx).value();
        if value == self.password.read(cx).value() {
            Some("Choose a password different from your temporary password.")
        } else if value.chars().count() < 8 {
            Some("Use at least 8 characters.")
        } else if value.encode_utf16().count() > 1024 {
            Some("That password is too long. Try a shorter one.")
        } else {
            None
        }
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        if self.step == SignInStep::Sent {
            self.back(window, cx);
        } else if matches!(self.step, SignInStep::Identifier | SignInStep::Forgot) {
            let login = self.identifier.read(cx).value().to_string();
            if login.trim().is_empty() {
                self.message = "Enter a username or email".into();
            } else if self.step == SignInStep::Identifier
                && let Some(server) = &self.server
                && let Err(message) = ServerAddress::parse_input(&server.read(cx).value())
            {
                self.message = message.into();
            } else if self.step == SignInStep::Forgot {
                let server = self.submitted_server(window, cx);
                if self.server.is_some() && server.is_none() {
                    cx.notify();
                    return;
                }
                self.pending = true;
                self.message = SharedString::default();
                cx.emit(SignInSubmitted {
                    credentials: RefCell::new(None),
                    reset_login: RefCell::new(Some(login)),
                    server: RefCell::new(server),
                });
            } else {
                self.step = SignInStep::Password;
                self.message = SharedString::default();
                self.focus_first(window, cx);
            }
        } else if self.step == SignInStep::ChangePassword
            && let Some(message) = self.replacement_error(cx)
        {
            self.message = message.into();
            self.focus_first(window, cx);
        } else if self.password.read(cx).value().is_empty() {
            self.message = "Enter your password".into();
            self.focus_first(window, cx);
        } else {
            let server = self.submitted_server(window, cx);
            if self.server.is_some() && server.is_none() {
                self.focus_first(window, cx);
                cx.notify();
                return;
            }
            self.pending = true;
            self.message = SharedString::default();
            cx.emit(SignInSubmitted {
                reset_login: RefCell::new(None),
                server: RefCell::new(server),
                credentials: RefCell::new(Some(Credentials {
                    new_password: (self.step == SignInStep::ChangePassword)
                        .then(|| self.replacement.read(cx).value().to_string()),
                    identifier: self.identifier.read(cx).value().to_string(),
                    password: self.password.read(cx).value().to_string(),
                })),
            });
        }
        cx.notify();
    }
}

impl Render for SignIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut form = div().flex().flex_col().w_full().gap_2();
        let touch = self.presentation.is_touch();
        let back = || {
            Button::new("back")
                .link()
                .disabled(self.pending)
                .on_click(cx.listener(|view, _, window, cx| {
                    view.back(window, cx);
                }))
        };
        if matches!(self.step, SignInStep::Password | SignInStep::ChangePassword) {
            form =
                form.child(back().label(format!("{} · Change", self.identifier.read(cx).value())));
        }
        if self.step != SignInStep::Sent {
            let (input, id, label) = if self.step == SignInStep::ChangePassword {
                (&self.replacement, "new-password", "Choose a new password")
            } else if self.step == SignInStep::Password {
                (&self.password, "password", "Enter your password")
            } else {
                (
                    &self.identifier,
                    "identifier",
                    "Enter your username or email address",
                )
            };
            if let Some(server) = &self.server
                && self.step == SignInStep::Identifier
            {
                form = form
                    .child(
                        div()
                            .text_center()
                            .text_color(cx.theme().muted_foreground)
                            .child("Boardcraft server URL"),
                    )
                    .child(
                        div().mb_3().child(
                            Input::new(server)
                                .id("server")
                                .disabled(self.pending)
                                .large()
                                .min_h(px(if touch { 48. } else { 42. })),
                        ),
                    );
            }
            form = form
                .child(
                    div()
                        .text_center()
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                )
                .child(
                    div().mb_3().child(
                        Input::new(input)
                            .id(id)
                            .disabled(self.pending)
                            .large()
                            .min_h(px(if touch { 48. } else { 42. })),
                    ),
                );
        }
        if !self.message.is_empty() {
            form = form.child(
                div()
                    .text_center()
                    .text_color(if self.step == SignInStep::Sent {
                        cx.theme().muted_foreground
                    } else {
                        cx.theme().danger
                    })
                    .child(self.message.clone()),
            );
        }
        let label = match self.step {
            SignInStep::Identifier => "Next →",
            SignInStep::Password => "Log in",
            SignInStep::ChangePassword => "Set password and log in",
            SignInStep::Forgot => "Request password reset",
            SignInStep::Sent => "Back to login",
        };
        form = form.child(
            Button::new("continue")
                .large()
                .primary()
                .w_full()
                .min_h(px(if touch { 48. } else { 42. }))
                .label(if self.pending {
                    "Please wait…"
                } else {
                    label
                })
                .disabled(self.pending)
                .on_click(cx.listener(|view, _, window, cx| view.advance(window, cx))),
        );
        let link = match self.step {
            SignInStep::Identifier | SignInStep::Password => Some(
                Button::new("forgot-password")
                    .link()
                    .label("Forgot password?")
                    .disabled(self.pending)
                    .on_click(cx.listener(|view, _, window, cx| view.forgot(window, cx))),
            ),
            SignInStep::Forgot => Some(back().label("Back to login")),
            SignInStep::Sent | SignInStep::ChangePassword => None,
        };
        if let Some(link) = link {
            form = form.child(
                div()
                    .mt_2()
                    .flex()
                    .justify_center()
                    .child(link.min_h(px(if touch { 44. } else { 32. }))),
            );
        }
        login_page(
            form,
            if matches!(self.step, SignInStep::Forgot | SignInStep::Sent) {
                "Reset your password"
            } else {
                "Log in to your account"
            },
            window,
            cx,
        )
        .capture_action(
            cx.listener(|view, _: &gpui_kit::component::input::Escape, window, cx| {
                if view.back(window, cx) {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }),
        )
        .on_action(
            cx.listener(|view, _: &gpui_kit::base::actions::Cancel, window, cx| {
                if view.back(window, cx) {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }),
        )
        .on_key_down(
            cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && view.back(window, cx) {
                    cx.stop_propagation();
                }
            }),
        )
    }
}

pub struct SetupSubmitted(pub RefCell<Option<boardcraft_client::WorkspaceSetup>>);

pub struct SetupForm {
    token: String,
    fields: [Entity<InputState>; 5],
    pending: bool,
    message: &'static str,
    _events: Vec<Subscription>,
}

impl EventEmitter<SetupSubmitted> for SetupForm {}

impl SetupForm {
    pub fn new(token: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields: [_; 5] = std::array::from_fn(|i| {
            cx.new(|cx| InputState::new(window, cx).masked(matches!(i, 2 | 3)))
        });
        let events = fields
            .iter()
            .enumerate()
            .map(|(i, field)| {
                cx.subscribe_in(field, window, move |form, _, event, window, cx| {
                    if form.pending {
                        return;
                    }
                    match event {
                        InputEvent::PressEnter { .. } => {
                            if let Some(next) = form.fields.get(i + 1) {
                                next.update(cx, |input, cx| input.focus(window, cx));
                            } else {
                                form.submit(cx);
                            }
                        }
                        InputEvent::Change if !form.message.is_empty() => {
                            form.message = "";
                            cx.notify();
                        }
                        _ => {}
                    }
                })
            })
            .collect();
        fields[0].update(cx, |input, cx| input.focus(window, cx));
        Self {
            token,
            fields,
            pending: false,
            message: "",
            _events: events,
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let [name, email, password, confirm, workspace] = self
            .fields
            .each_ref()
            .map(|f| f.read(cx).value().to_string());
        let request = boardcraft_client::WorkspaceSetup {
            token: self.token.clone(),
            name: name.trim().into(),
            email: email.trim().into(),
            password,
            workspace: workspace.trim().into(),
        };
        if let Err(message) = request.validate() {
            self.message = message;
        } else if request.password != confirm {
            self.message = "The passwords do not match.";
        } else {
            self.pending = true;
            self.message = "";
            cx.emit(SetupSubmitted(RefCell::new(Some(request))));
        }
        cx.notify();
    }

    pub fn fail(&mut self, failure: SignInFailure, cx: &mut Context<Self>) {
        self.pending = false;
        self.message = match failure {
            SignInFailure::Rejected | SignInFailure::ChangePassword => {
                "This setup link is invalid or expired. Open Finish setup again or request a new link from the server administrator."
            }
            SignInFailure::Storage => {
                "Workspace created. Enable browser storage and sign in with your email."
            }
            SignInFailure::Unavailable => {
                "Could not confirm setup. Check your connection and try again."
            }
        };
        cx.notify();
    }
}

impl Render for SetupForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut form = div().flex().flex_col().gap_2().w_full();
        for (field, (id, label)) in self.fields.iter().zip([
            ("owner-name", "Your name"),
            ("owner-email", "Email address"),
            ("owner-password", "Password (at least 8 characters)"),
            ("owner-confirm", "Confirm password"),
            ("workspace-name", "Workspace name"),
        ]) {
            form = form
                .child(div().text_sm().child(label))
                .child(Input::new(field).id(id).large().disabled(self.pending));
        }
        if !self.message.is_empty() {
            form = form.child(div().text_color(cx.theme().danger).child(self.message));
        }
        form = form.child(
            Button::new("create-workspace")
                .primary()
                .large()
                .w_full()
                .disabled(self.pending)
                .label(if self.pending {
                    "Creating workspace…"
                } else {
                    "Create workspace"
                })
                .on_click(cx.listener(|form, _, _, cx| form.submit(cx))),
        );
        login_page(form, "Welcome to Boardcraft", window, cx)
    }
}

fn login_page(form: Div, title: &'static str, window: &Window, cx: &App) -> Div {
    let wide = window.viewport_size().width > px(760.);
    let theme = cx.theme();
    let brand = div()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .mb_6()
        .child(
            div().id("boardcraft-brand-icon").test_support().child(
                gpui_kit::img(std::sync::Arc::new(gpui_kit::Image::from_bytes(
                    gpui_kit::ImageFormat::Png,
                    include_bytes!("../assets/boardcraft-icon.png").to_vec(),
                )))
                .size(px(32.))
                .object_fit(gpui_kit::ObjectFit::Contain),
            ),
        )
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(20.))
                .child(crate::PRODUCT_NAME),
        );
    let content = div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(360.))
        .child(brand)
        .child(
            div()
                .text_center()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(if wide { 32. } else { 28. }))
                .line_height(px(38.))
                .mb(px(22.))
                .child(title),
        )
        .child(form);
    let mut page = div()
        .flex()
        .size_full()
        .bg(theme.background)
        .text_color(theme.foreground)
        .text_size(px(16.))
        .child(
            div()
                .id("login-side")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_h_full()
                        .items_center()
                        .justify_center()
                        .p_6()
                        .child(content),
                ),
        );
    if wide {
        let mut board = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .w(relative(0.78))
            .max_w(px(460.))
            .p(px(30.))
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .rounded(px(14.))
            .shadow_lg()
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(25.))
                    .mb(px(16.))
                    .child("Boardcraft"),
            );
        for (label, color) in [
            ("Planning", gpui_kit::rgb(0xa25ddc).into()),
            ("In progress", theme.warning),
            ("Done", theme.success),
        ] {
            board = board.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p(px(6.))
                    .bg(theme.muted)
                    .child(div().flex_1().rounded_sm().h(px(8.)).bg(theme.border))
                    .child(
                        div()
                            .w(px(105.))
                            .p(px(6.))
                            .rounded_sm()
                            .text_center()
                            .bg(color)
                            .text_color(theme.primary_foreground)
                            .child(label),
                    ),
            );
        }
        page = page.child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .border_l_1()
                .border_color(theme.border)
                .bg(theme.muted)
                .p_6()
                .flex()
                .items_center()
                .justify_center()
                .child(board),
        );
    }
    page
}

#[derive(IntoElement)]
pub struct LoginForm {
    action: Option<Button>,
    message: &'static str,
}

impl LoginForm {
    pub fn loading() -> Self {
        Self {
            action: None,
            message: "Connecting to Boardcraft…",
        }
    }
    pub fn retry(action: Button, message: &'static str) -> Self {
        Self::status(
            action,
            "Retry connection",
            if message.is_empty() {
                "Could not reach Boardcraft."
            } else {
                message
            },
        )
    }
    pub fn status(action: Button, label: &'static str, message: &'static str) -> Self {
        Self {
            action: Some(action.label(label).primary().large().min_h(px(44.))),
            message,
        }
    }
}

impl RenderOnce for LoginForm {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let form = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .child(
                div()
                    .text_center()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.message),
            )
            .children(self.action);
        login_page(form, "Log in to your account", window, cx)
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{
        Bounds, TestAppContext, WindowBounds, WindowOptions, px, size, test::TestWindowExt,
    };
    use std::rc::Rc;

    #[gpui_kit::test]
    fn workspace_setup_checks_confirmation_and_submits_once(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, view) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |w, cx| {
                cx.new(|cx| SetupForm::new("test-link".into(), w, cx))
            })
            .unwrap()
        });
        let requests = Rc::new(RefCell::new(Vec::new()));
        let emitted = requests.clone();
        let _events = cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &SetupSubmitted, _| {
                emitted
                    .borrow_mut()
                    .push(event.0.borrow_mut().take().unwrap());
            })
        });
        for (id, value) in [
            ("owner-name", "Alex"),
            ("owner-email", "alex@example.test"),
            ("owner-password", "password1"),
            ("owner-confirm", "password"),
            ("workspace-name", "Development"),
        ] {
            cx.update_window(handle, |_, w, cx| {
                w.render_frame(cx);
                assert_eq!(w.find(id).focused(), Some(true), "{id}");
                w.input(value, cx);
                w.press("enter", cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
        cx.update_window(handle, |_, w, cx| {
            assert_eq!(view.read(cx).message, "The passwords do not match.");
            view.read(cx).fields[3].clone().update(cx, |field, cx| {
                field.set_value("password1", w, cx);
            });
            w.render_frame(cx);
            w.click("create-workspace", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("create-workspace").disabled(), Some(true));
        })
        .unwrap();
        cx.run_until_parked();
        let requests = requests.borrow();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].workspace, "Development");
    }

    fn sign_in_flow(cx: &mut TestAppContext, presentation: UiPresentation) {
        cx.update(gpui_kit::init);
        let (handle, view) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(390.), px(820.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| SignIn::new(presentation, window, cx)),
            )
            .unwrap()
        });
        let requests = Rc::new(RefCell::new(Vec::new()));
        let emitted = requests.clone();
        let touch = presentation.is_touch();
        let _events = cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &SignInSubmitted, _| {
                emitted
                    .borrow_mut()
                    .push(event.take_credentials().expect("one owned request"));
                assert!(event.take_credentials().is_none());
                if touch {
                    assert_eq!(
                        event.take_server(),
                        Some(ServerAddress::parse_input("http://192.168.1.20:5085").unwrap())
                    );
                } else {
                    assert!(event.take_server().is_none());
                }
            })
        });
        cx.update_window(handle, |_, window, cx| {
            if touch {
                view.update(cx, |view, cx| {
                    view.set_server("http://192.168.1.20:5085", window, cx)
                });
            }
            window.render_frame(cx);
            assert!(window.find("boardcraft-brand-icon").visible());
            assert_eq!(window.find("identifier").focused(), Some(true));
            window.click("continue", cx);
            assert_eq!(view.read(cx).message.as_ref(), "Enter a username or email");
            window.click("identifier", cx);
            window.input("member@example.test", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("password").focused(), Some(true));
            assert!(view.read(cx).message.is_empty());
            if presentation.is_touch() {
                assert!(window.find("continue").bounds().size.height >= px(40.));
            }
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(view.read(cx).message.as_ref(), "Enter your password");
            assert!(requests.borrow().is_empty());
            window.input("test-only-password", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("continue").disabled(), Some(true));
            assert_eq!(window.find("back").disabled(), Some(true));
            window.press("enter", cx);
            view.update(cx, |view, cx| {
                assert!(view.back(window, cx));
                assert!(view.step == SignInStep::Password);
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(requests.borrow().len(), 1);
        assert_eq!(requests.borrow()[0].identifier, "member@example.test");
        assert_eq!(requests.borrow()[0].password, "test-only-password");
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.fail(SignInFailure::Rejected, window, cx)
            });
            window.render_frame(cx);
            assert_eq!(
                view.read(cx).password.read(cx).value().as_ref(),
                "test-only-password"
            );
            assert_eq!(window.find("password").focused(), Some(true));
            assert_eq!(
                view.read(cx).message.as_ref(),
                "Incorrect username or password."
            );
            view.update(cx, |view, cx| {
                view.fail(SignInFailure::ChangePassword, window, cx)
            });
            window.render_frame(cx);
            assert_eq!(window.find("new-password").focused(), Some(true));
            window.input("1234567", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(requests.borrow().len(), 1);
        cx.update_window(handle, |_, window, cx| {
            assert_eq!(view.read(cx).message.as_ref(), "Use at least 8 characters.");
            window.input("8", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            requests.borrow()[1].new_password.as_deref(),
            Some("12345678")
        );
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.fail(SignInFailure::Unavailable, window, cx)
            });
            assert!(view.read(cx).replacement.read(cx).value().is_empty());
            window.render_frame(cx);
            window.press("escape", cx);
            assert!(view.read(cx).password.read(cx).value().is_empty());
            assert_eq!(
                window.find("identifier").value(),
                Some("member@example.test")
            );
            assert_eq!(window.find("identifier").focused(), Some(true));
            view.update(cx, |view, cx| {
                view.reset("Session expired. Sign in again.", window, cx)
            });
            window.render_frame(cx);
            assert_eq!(window.find("identifier").value(), Some(""));
            assert_eq!(view.read(cx).password.read(cx).value().as_ref(), "");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn forgot_password_retains_login_retries_and_never_submits_credentials(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (handle, view) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |w, cx| {
                cx.new(|cx| SignIn::new(UiPresentation::Mobile, w, cx))
            })
            .unwrap()
        });
        let requests = Rc::new(RefCell::new(Vec::new()));
        let emitted = requests.clone();
        let _events = cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &SignInSubmitted, _| {
                assert!(event.take_credentials().is_none());
                emitted.borrow_mut().push(event.take_reset_login().unwrap());
            })
        });
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |v, cx| v.set_server("http://127.0.0.1:5085", w, cx));
            w.render_frame(cx);
            w.input("member", cx);
            w.click("continue", cx);
            w.render_frame(cx);
            w.input("secret", cx);
            w.click("forgot-password", cx);
            w.render_frame(cx);
            assert!(view.read(cx).password.read(cx).value().is_empty());
            assert_eq!(w.find("identifier").value(), Some("member"));
            w.click("continue", cx);
            w.render_frame(cx);
            assert_eq!(w.find("continue").disabled(), Some(true));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |v, cx| v.reset_result(false, w, cx));
            w.render_frame(cx);
            assert_eq!(w.find("identifier").focused(), Some(true));
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(requests.borrow().as_slice(), ["member", "member"]);
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |v, cx| v.reset_result(true, w, cx));
            w.render_frame(cx);
            assert!(view.read(cx).step == SignInStep::Sent);
            w.click("continue", cx);
            w.render_frame(cx);
            assert_eq!(w.find("identifier").value(), Some("member"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn desktop_sign_in_owns_validation_submit_pending_failure_back_and_focus(
        cx: &mut TestAppContext,
    ) {
        sign_in_flow(cx, UiPresentation::Desktop);
    }
    #[gpui_kit::test]
    fn mobile_sign_in_uses_the_same_state_and_keyboard_journey(cx: &mut TestAppContext) {
        sign_in_flow(cx, UiPresentation::Mobile);
    }

    #[gpui_kit::test]
    fn mobile_sign_in_rejects_an_invalid_server_and_keeps_the_typed_value(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, view) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| SignIn::new(UiPresentation::Mobile, window, cx))
            })
            .unwrap()
        });
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |view, cx| view.set_server("ftp://phone", window, cx));
            window.render_frame(cx);
            window.click("identifier", cx);
            window.input("member", cx);
            window.click("continue", cx);
            window.render_frame(cx);
            assert!(view.read(cx).step == SignInStep::Identifier);
            assert_eq!(
                view.read(cx).message.as_ref(),
                "Start the server URL with http://, for example http://192.168.1.20:5085."
            );
            assert_eq!(window.find("server").value(), Some("ftp://phone"));
            view.update(cx, |view, cx| {
                view.set_server("http://127.0.0.1:5085", window, cx)
            });
            window.click("continue", cx);
            window.render_frame(cx);
            assert!(view.read(cx).step == SignInStep::Password);
        })
        .unwrap();
    }
}
