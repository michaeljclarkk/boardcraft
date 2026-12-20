use super::*;
use boardcraft_client::Credentials;
use boardcraft_ui::{LoginForm, SignIn, SignInFailure, SignInSubmitted};
use session::{Open, SessionError};

fn development_password() -> Option<&'static str> {
    #[cfg(debug_assertions)]
    {
        option_env!("BOARDCRAFT_ANDROID_DEVELOPMENT_PASSWORD")
            .filter(|password| !password.is_empty())
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}

/// Opt-in debug APKs keep the demo session in memory, never Android storage.
pub(super) fn development_identity_enabled() -> bool {
    development_password().is_some()
}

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
    pub(super) fn sign_in(
        address: ServerAddress,
        window: &mut Window,
        cx: &mut Context<BoardView>,
    ) -> Self {
        let form = cx.new(|cx| SignIn::new(UiPresentation::Mobile, window, cx));
        form.update(cx, |form, cx| form.set_server(address.origin(), window, cx));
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

    pub(super) fn form(&self, message: &'static str, cx: &mut Context<BoardView>) -> Div {
        if let Self::SignIn(form) = self {
            return div().size_full().child(form.clone());
        }
        let action = Button::new("continue")
            .on_click(cx.listener(|view, _, window, cx| view.advance_login(window, cx)));
        let form = match self {
            Self::Loading => LoginForm::loading(),
            Self::RetryLoad => LoginForm::retry(action, message),
            Self::RetryStorage => LoginForm::status(action, "Retry storage", message),
            Self::RetryForget => LoginForm::status(action, "Retry cleanup", message),
            Self::Denied => LoginForm::status(action, "Log out", message),
            Self::SignIn(_) => unreachable!(),
        };
        div().size_full().child(form)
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
        // The mobile sign-in carries the Boardcraft origin. A new server is
        // remembered and used for this attempt and every later launch.
        let address = event.take_server().unwrap_or(connection.address);
        let connection = if address != connection.address {
            let changed = Connection {
                board: None,
                address,
            };
            self.connection = Some(changed);
            connection::remember_server(address);
            changed
        } else {
            connection
        };
        if let Some(login) = event.take_reset_login() {
            let work = cx
                .background_executor()
                .spawn(async move { EditClient::request_password_reset(address, login) });
            cx.spawn_in(window, async move |view, cx| {
                let sent = matches!(work.await, Ok(true));
                let _ = view.update_in(cx, |view, window, cx| {
                    if matches!(&view.login,Some(Login::SignIn(current)) if current==&form) {
                        form.update(cx, |form, cx| form.reset_result(sent, window, cx));
                    }
                });
            })
            .detach();
            return;
        }
        let Some(credentials) = event.take_credentials() else {
            return;
        };
        self.message = "";
        let work = cx.background_executor().spawn(async move {
            EditClient::sign_in_at_with_storage(address, credentials, |token| {
                session::save(address, token)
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
                        let signed_out = Login::sign_in(address, window, cx);
                        view.load_board(connection, Some(client), signed_out, window, cx);
                    }
                    Err(error) => form.update(cx, |form, cx| {
                        form.fail(
                            match error {
                                SessionError::Remote(EditError::SessionRejected) => {
                                    SignInFailure::Rejected
                                }
                                SessionError::Remote(EditError::Conflict) => {
                                    SignInFailure::ChangePassword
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
            Some(Login::RetryLoad | Login::RetryStorage) => {
                self.development_reconnect_available = true;
                self.restore(connection, window, cx);
            }
            Some(Login::RetryForget) => {
                let sign_in = Login::sign_in(connection.address, window, cx);
                self.forget_session(connection, sign_in, window, cx);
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
        if let Some(password) = development_password() {
            self.connect_development(conn, password, window, cx);
            return;
        }
        let identifier = Login::sign_in(conn.address, window, cx);
        self.load_board(conn, None, identifier, window, cx);
    }

    fn connect_development(
        &mut self,
        conn: Connection,
        password: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_workspace();
        self.login = Some(Login::Loading);
        self.message = "";
        let work = cx.background_executor().spawn(async move {
            let client = EditClient::sign_in_at_with_storage(
                conn.address,
                Credentials {
                    new_password: None,
                    identifier: "Review".to_owned(),
                    password: password.to_owned(),
                },
                |_| Ok::<_, EditError>(()),
            )?;
            // This development-only bearer is deliberately not saved through JNI.
            let destination = (|| {
                client.resolve()?;
                if let Some(board) = conn.board {
                    return Ok(board);
                }
                client
                    .list_boards()?
                    .into_iter()
                    .find(|board| board.name == "Review")
                    .map(|board| board.id)
                    .ok_or(EditError::Missing)
            })();
            match destination {
                Ok(board) => Ok((client, board)),
                Err(error) => {
                    let _ = client.logout();
                    Err(error)
                }
            }
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = work.await;
            _ = view.update_in(cx, |view, window, cx| {
                match result {
                    Ok((client, board)) => {
                        view.install_workspace(
                            client,
                            Some(BoardDestination::board(board)),
                            window,
                            cx,
                        );
                    }
                    Err(error) => {
                        view.login = Some(Login::RetryLoad);
                        view.message = match error {
                            EditError::SessionRejected => "Development sign-in was rejected.",
                            EditError::Missing => "The Review board is unavailable.",
                            _ => "Could not connect to the development server.",
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn reject_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection else {
            return;
        };
        if development_identity_enabled() {
            if self.development_reconnect_available {
                // A freshly issued session can also be rejected. Reconnect once,
                // then leave recovery to the explicit retry action, not a loop.
                self.development_reconnect_available = false;
                self.restore(connection, window, cx);
            } else {
                self.clear_workspace();
                self.login = Some(Login::RetryLoad);
                self.message = "Development session was rejected. Retry connection.";
                cx.notify();
            }
        } else {
            let identifier = Login::sign_in(connection.address, window, cx);
            self.forget_session(connection, identifier, window, cx);
        }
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
                        view.install_workspace(
                            client,
                            conn.board.map(BoardDestination::board),
                            window,
                            cx,
                        );
                    }
                    Open::Rejected => {
                        view.forget_session(conn, identifier, window, cx);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_workspace();
        self.message = "";
        self.login = Some(Login::Loading);
        let work = cx
            .background_executor()
            .spawn(async move { session::forget(conn.address) });
        cx.spawn_in(window, async move |view, cx| {
            let result = work.await;
            _ = view.update_in(cx, |view, window, cx| {
                view.login = Some(if result.is_ok() {
                    if let Login::SignIn(form) = &identifier {
                        form.update(cx, |form, cx| form.focus_first(window, cx));
                    }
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
