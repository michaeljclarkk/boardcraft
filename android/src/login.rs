use super::*;
use boardcraft_ui::{SignIn, SignInFailure, SignInSubmitted};
use session::{Open, SessionError};

/// Android-only storage and restore states; credential phases belong to SignIn.
pub(super) enum Login {
    SignIn(Entity<SignIn>),
    Loading,
    RetryLoad,
    RetryStorage,
    RetryForget,
    Denied,
}

impl Login {
    pub(super) fn sign_in(window: &mut Window, cx: &mut Context<BoardView>) -> Self {
        let form = cx.new(|cx| SignIn::new(UiPresentation::Mobile, window, cx));
        cx.subscribe_in(
            &form,
            window,
            |view, form, event: &SignInSubmitted, window, cx| {
                view.submit_sign_in(form.clone(), event, window, cx);
            },
        )
        .detach();
        Self::SignIn(form)
    }

    pub(super) fn form(
        &self,
        column: Div,
        message: &'static str,
        cx: &mut Context<BoardView>,
    ) -> Div {
        if let Self::SignIn(form) = self {
            return div().size_full().child(form.clone());
        }
        if matches!(self, Self::Loading) {
            return column
                .child(boardcraft_ui::LoginForm::new(Button::new("continue")).loading(true));
        }
        let button = match self {
            Self::RetryLoad => "Retry connection",
            Self::RetryStorage => "Retry storage",
            Self::RetryForget => "Retry cleanup",
            Self::Denied => "Log out",
            _ => unreachable!("credential and loading views returned above"),
        };
        column.child(
            boardcraft_ui::LoginForm::new(
                Button::new("continue")
                    .label(button)
                    .on_click(cx.listener(|view, _, window, cx| view.advance_login(window, cx))),
            )
            .touch(true)
            .message(message),
        )
    }
}

impl BoardView {
    fn submit_sign_in(
        &mut self,
        form: Entity<SignIn>,
        event: &SignInSubmitted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(&self.login,Some(Login::SignIn(current)) if current==&form) {
            return;
        }
        let Some(connection) = self.connection else {
            return;
        };
        let Some(credentials) = event.take_credentials() else {
            return;
        };
        self.message = "";
        let work = cx.background_executor().spawn(async move {
            EditClient::sign_in_with_storage(connection.port, credentials, |token| {
                session::save(connection.port, token)
            })
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = work.await;
            _ = view.update_in(cx, |view, window, cx| {
                if !matches!(&view.login,Some(Login::SignIn(current)) if current==&form) {
                    return;
                }
                match result {
                    Ok(client) => {
                        form.update(cx, |form, cx| form.clear_password(window, cx));
                        let signed_out = Login::sign_in(window, cx);
                        view.load_board(connection, Some(client), signed_out, window, cx);
                    }
                    Err(error) => form.update(cx, |form, cx| {
                        form.fail(
                            match error {
                                SessionError::Remote(EditError::SessionRejected) => {
                                    SignInFailure::Rejected
                                }
                                SessionError::Remote(_) => SignInFailure::Unavailable,
                                SessionError::Local => SignInFailure::Storage,
                            },
                            window,
                            cx,
                        )
                    }),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn advance_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection else {
            return;
        };
        self.message = "";
        match &self.login {
            Some(Login::RetryLoad | Login::RetryStorage) => self.restore(connection, window, cx),
            Some(Login::RetryForget) => {
                let sign_in = Login::sign_in(window, cx);
                self.forget_session(connection, sign_in, cx);
            }
            Some(Login::Denied) => self.logout(window, cx),
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn restore(
        &mut self,
        conn: Connection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let identifier = Login::sign_in(window, cx);
        self.load_board(conn, None, identifier, window, cx);
    }

    fn load_board(
        &mut self,
        conn: Connection,
        issued: Option<EditClient>,
        identifier: Login,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.login = Some(Login::Loading);
        let work = cx
            .background_executor()
            .spawn(async move { session::open(conn, issued) });
        cx.spawn_in(window, async move |view, cx| {
            let result = work.await;
            _ = view.update_in(cx, |view, window, cx| {
                match result {
                    Open::Missing => {
                        if let Login::SignIn(sign_in) = &identifier {
                            sign_in.update(cx, |sign_in, cx| sign_in.focus_first(window, cx));
                        }
                        view.login = Some(identifier);
                    }
                    Open::Unreadable => {
                        view.login = Some(Login::RetryStorage);
                        view.message = "Could not read stored session.";
                    }
                    Open::Ready(client) => {
                        view.install_workspace(client, window, cx);
                    }
                    Open::Rejected => {
                        view.forget_session(conn, identifier, cx);
                    }
                    Open::Unavailable => {
                        view.login = Some(Login::RetryLoad);
                        view.message = "";
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn forget_session(
        &mut self,
        conn: Connection,
        identifier: Login,
        cx: &mut Context<Self>,
    ) {
        self.client = None;
        self.workspace = None;
        self.workspace_events = None;
        self.changes = None;
        self.message = "";
        self.login = Some(Login::Loading);
        let work = cx
            .background_executor()
            .spawn(async move { session::forget(conn.port) });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            _ = view.update(cx, |view, cx| {
                view.login = Some(if result.is_ok() {
                    identifier
                } else {
                    view.message = "Could not remove stored session.";
                    Login::RetryForget
                });
                cx.notify();
            });
        })
        .detach();
    }
}
