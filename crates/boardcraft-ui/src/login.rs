//! Shared sign-in controls. Session and credential handling stay with the host shell.
use crate::UiPresentation;
use boardcraft_mobile_edit_client::Credentials;
use gpui_kit::{
    App, AppContext, Context, ElementId, Entity, EventEmitter, InteractiveElement, IntoElement,
    ParentElement, Render, RenderOnce, SharedString, Styled, Subscription, Window,
    component::{
        Disableable, Sizable,
        button::Button,
        input::{Input, InputEvent, InputState},
        label::Label,
    },
    div,
};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SignInStep {
    Identifier,
    Password,
}

/// A single submitted request. The session shell takes the credentials once.
/// Credentials deliberately have no debug representation.
pub struct SignInSubmitted {
    credentials: RefCell<Option<Credentials>>,
}
impl SignInSubmitted {
    pub fn take_credentials(&self) -> Option<Credentials> {
        self.credentials.borrow_mut().take()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum SignInFailure {
    Rejected,
    Unavailable,
    Storage,
}

/// The same retained two-step sign-in journey on every host. Shells own remote
/// authentication and session storage, and report their result through `fail`.
pub struct SignIn {
    identifier: Entity<InputState>,
    password: Entity<InputState>,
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
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Password")
                .masked(true)
        });
        let events = [&identifier, &password]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(input, window, |view, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        view.advance(window, cx);
                    }
                })
            })
            .collect();
        let view = Self {
            identifier,
            password,
            step: SignInStep::Identifier,
            pending: false,
            message: SharedString::default(),
            presentation,
            _events: events,
        };
        view.focus_first(window, cx);
        view
    }

    pub fn focus_first(&self, window: &mut Window, cx: &mut App) {
        let input = match self.step {
            SignInStep::Identifier => &self.identifier,
            SignInStep::Password => &self.password,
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
            SignInFailure::Rejected => "Incorrect username or password",
            SignInFailure::Unavailable => "Sign-in unavailable. Try again.",
            SignInFailure::Storage => "Could not store session. Try again.",
        }
        .into();
        self.clear_password(window, cx);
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

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        if self.step == SignInStep::Identifier {
            if self.identifier.read(cx).value().is_empty() {
                self.message = "Enter a username or email".into();
            } else {
                self.step = SignInStep::Password;
                self.message = SharedString::default();
                self.focus_first(window, cx);
            }
        } else {
            self.pending = true;
            self.message = SharedString::default();
            cx.emit(SignInSubmitted {
                credentials: RefCell::new(Some(Credentials {
                    identifier: self.identifier.read(cx).value().to_string(),
                    password: self.password.read(cx).value().to_string(),
                })),
            });
        }
        cx.notify();
    }
}

impl Render for SignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (input, id, label) = match self.step {
            SignInStep::Identifier => (&self.identifier, "identifier", "Next"),
            SignInStep::Password => (&self.password, "password", "Sign in"),
        };
        let mut form = LoginForm::new(
            Button::new("continue")
                .label(if self.pending { "Signing in…" } else { label })
                .on_click(cx.listener(|view, _, window, cx| view.advance(window, cx))),
        )
        .input(input, id)
        .pending(self.pending)
        .message(self.message.clone())
        .touch(self.presentation.is_touch());
        if self.step == SignInStep::Password {
            form = form.back(Button::new("back").label("Back").on_click(cx.listener(
                |view, _, window, cx| {
                    view.back(window, cx);
                },
            )))
        }
        div()
            .size_full()
            .p_4()
            .child(form)
            .capture_action(cx.listener(
                |view, _: &gpui_kit::component::input::Escape, window, cx| {
                    if view.back(window, cx) {
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                },
            ))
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

#[derive(IntoElement)]
pub struct LoginForm {
    input: Option<(Entity<InputState>, ElementId)>,
    action: Button,
    back: Option<Button>,
    message: SharedString,
    pending: bool,
    loading: bool,
    touch: bool,
}

impl LoginForm {
    pub fn new(action: Button) -> Self {
        Self {
            input: None,
            action,
            back: None,
            message: SharedString::default(),
            pending: false,
            loading: false,
            touch: false,
        }
    }

    pub fn input(mut self, input: &Entity<InputState>, id: impl Into<ElementId>) -> Self {
        self.input = Some((input.clone(), id.into()));
        self
    }

    pub fn back(mut self, button: Button) -> Self {
        self.back = Some(button);
        self
    }

    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = message.into();
        self
    }

    pub fn pending(mut self, pending: bool) -> Self {
        self.pending = pending;
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn touch(mut self, touch: bool) -> Self {
        self.touch = touch;
        self
    }
}

impl RenderOnce for LoginForm {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut form = div().flex().flex_col().gap_3();
        if self.loading {
            return form.child(Label::new("Loading…"));
        }
        if let Some((state, id)) = self.input {
            let input = Input::new(&state).id(id).disabled(self.pending);
            form = form.child(if self.touch {
                input.large().min_h(gpui_kit::rems(3.25))
            } else {
                input
            });
        }
        let action = self.action.disabled(self.pending);
        form = form.child(if self.touch {
            action.large().min_h(gpui_kit::rems(3.25))
        } else {
            action
        });
        if let Some(back) = self.back {
            let back = back.disabled(self.pending);
            form = form.child(if self.touch {
                back.large().min_h(gpui_kit::rems(3.25))
            } else {
                back
            });
        }
        if !self.message.is_empty() {
            form = form.child(Label::new(self.message));
        }
        form
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{
        Bounds, TestAppContext, WindowBounds, WindowOptions, px, size, test::TestWindowExt,
    };
    use std::rc::Rc;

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
        let _events = cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &SignInSubmitted, _| {
                emitted
                    .borrow_mut()
                    .push(event.take_credentials().expect("one owned request"));
                assert!(event.take_credentials().is_none());
            })
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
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
            if presentation.is_touch() {
                assert!(window.find("continue").bounds().size.height >= px(40.));
            }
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
            assert!(view.read(cx).password.read(cx).value().is_empty());
            assert_eq!(window.find("password").focused(), Some(true));
            assert_eq!(
                view.read(cx).message.as_ref(),
                "Incorrect username or password"
            );
            window.press("escape", cx);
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
    fn desktop_sign_in_owns_validation_submit_pending_failure_back_and_focus(
        cx: &mut TestAppContext,
    ) {
        sign_in_flow(cx, UiPresentation::Desktop);
    }
    #[gpui_kit::test]
    fn mobile_sign_in_uses_the_same_state_and_keyboard_journey(cx: &mut TestAppContext) {
        sign_in_flow(cx, UiPresentation::Mobile);
    }
}
