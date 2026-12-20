#![cfg(target_os = "android")]

mod notification_alert;

mod clipboard;
mod connection;
mod file_opener;
mod file_picker;
mod file_saver;
mod login;
mod realtime;
mod session;
mod session_record;
mod session_store;

use boardcraft_client::{EditClient, EditError, ServerAddress, UserTimeFormat};
use boardcraft_ui::{
    UiPresentation,
    session::{DateFieldOrder, NativeSessionTransport, Session},
    workspace::{BoardDestination, Workspace, WorkspaceEvent},
};
use connection::{Connection, launch_connection};
use gpui_kit::{
    component::{ActiveTheme, Root, button::Button},
    *,
};
use gpui_mobile::android::{host, jni};
use login::Login;
use std::{net::Ipv4Addr, path::PathBuf, rc::Rc};

gpui_kit::assets::icon_assets!(
    AndroidControlIcons,
    [
        Check,
        Minus,
        StarFill,
        Calendar,
        TriangleAlert,
        Plus,
        Settings,
        ChartColumn,
        ChartPie,
        ChartNoAxesCombined,
        ListOrdered,
        Maximize,
        Clock,
        Keyboard,
        File,
        Paperclip,
        Download,
        Copy,
        Archive,
        Trash,
        ArrowRightLeft,
        ArrowRight,
        Close,
        Settings2,
        Search,
        ListFilter,
        ChevronLeft,
        ChevronRight,
        ChevronDown,
        GripVertical,
        ChevronsUpDown,
        ArrowUp,
        ArrowDown,
        Ellipsis,
        ThumbsUp,
        SquarePen,
        Asterisk,
        User,
        ExternalLink,
        Star,
        Palette,
        Globe,
        Map,
        FileText,
        House,
        Bell,
        Loader,
        AppWindow,
        ArrowLeft,
        Shield,
        Sparkles,
        BookOpen,
        MessageCircle,
        MessageSquare,
        Mail,
        Cake,
        Key,
        MapPin,
        Smartphone,
        UserRound,
        Users,
        Flag,
        CircleQuestionMark,
        Play,
        Pause,
        Languages,
        CircleUser
    ]
);

struct AndroidAssets;

impl AssetSource for AndroidAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = AndroidControlIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(AndroidControlIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Android owns the OS session and activity lifetime. Workspace owns all product UI.
struct BoardView {
    connection: Option<Connection>,
    client: Option<EditClient>,
    login: Option<Login>,
    workspace: Option<Entity<Workspace>>,
    workspace_events: Option<Subscription>,
    _window_bounds: Subscription,
    _insets_monitor: Option<Task<()>>,
    last_insets: Option<(f32, f32, f32)>,
    changes: Option<realtime::Changes>,
    development_reconnect_available: bool,
    logging_out: bool,
    message: &'static str,
}

impl BoardView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_appearance(window, |view, _, cx| {
            if let Some(workspace) = &view.workspace {
                workspace.update(cx, Workspace::platform_appearance_changed);
            }
        })
        .detach();
        let mut view = Self {
            connection: None,
            client: None,
            login: None,
            workspace: None,
            workspace_events: None,
            _window_bounds: cx.observe_window_bounds(window, |view, window, cx| {
                view.refresh_safe_area(window, cx);
            }),
            _insets_monitor: None,
            last_insets: None,
            changes: None,
            development_reconnect_available: true,
            logging_out: false,
            message: "",
        };
        match launch_connection() {
            Ok(Some(connection)) => {
                view.connection = Some(connection);
                view.restore(connection, window, cx);
            }
            Ok(None) => {
                view.message = "No board connection configured";
                view.login = Some(Login::Denied);
            }
            Err(_) => {
                view.message = "Invalid board connection";
                view.login = Some(Login::Denied);
            }
        }
        // The pinned NativeActivity host does not publish WindowInsets/IME
        // callbacks. Sample that OS geometry without repainting unchanged UI.
        let executor = cx.background_executor().clone();
        view._insets_monitor = Some(cx.spawn_in(window, async move |owner, cx| {
            loop {
                executor.timer(std::time::Duration::from_millis(100)).await;
                if owner
                    .update_in(cx, |view, window, cx| {
                        view.refresh_safe_area(window, cx);
                        if let Some(workspace) = &view.workspace
                            && !view.logging_out
                            && !workspace.read(cx).is_busy(cx)
                            && let Ok(mut pending) = CHAT_LINK.try_lock()
                            && let Some(url) = pending.take()
                        {
                            if let Some(id) = url
                                .strip_prefix("boardcraft://notifications/")
                                .and_then(|s| uuid::Uuid::parse_str(s).ok())
                            {
                                workspace.update(cx, |view, cx| {
                                    view.activate_notification(id, window, cx)
                                });
                            } else if let Some(id) = workspace.read(cx).workspace_chat_link_id(&url)
                            {
                                workspace.update(cx, |view, cx| {
                                    view.open_workspace_chats(Some(id), window, cx)
                                });
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
        view
    }

    fn install_workspace(
        &mut self,
        client: EditClient,
        destination: Option<BoardDestination>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let port = client.port();
        let address = client.address();
        let mut transport =
            NativeSessionTransport::new(client.clone(), cx.background_executor().clone())
                .with_file_saver(|_, download| file_saver::save(download));
        transport = transport.with_notification_permission(notification_alert::request_permission);
        if let Some(directory) = draft_directory(client.address()) {
            let legacy_directory = directory.parent().map(std::path::Path::to_path_buf);
            transport = transport.draft_directory(directory);
            // Android's older releases kept status-label drafts beside the
            // per-connection directory. The shared UI still selects only the
            // local-server `status-labels:` keys that used the legacy filename.
            if let Some(legacy_directory) = legacy_directory {
                transport = transport.with_legacy_draft_path(move |suffix| {
                    Some(legacy_directory.join(format!("status-labels-{port}-{suffix}.json")))
                });
            }
        }
        let transport = Rc::new(transport);
        let workspace = cx.new(|cx| {
            Workspace::new(
                Session::new(transport.clone())
                    .with_file_picker(file_picker::pick)
                    .with_file_saver(|_, download| file_saver::save(download))
                    .with_file_opener({
                        let executor = cx.background_executor().clone();
                        move |download| file_opener::open(download, &executor)
                    })
                    .with_virtual_keyboard_request(gpui_mobile::show_keyboard)
                    .with_text_clipboard_writer(clipboard::write)
                    .with_rich_clipboard_writer(clipboard::write_rich)
                    .with_rich_clipboard_reader({
                        let executor = cx.background_executor().clone();
                        move || clipboard::read(&executor)
                    })
                    .with_audio_out(Rc::new(boardcraft_ui::media::SystemAudio))
                    .with_local_clock(local_clock)
                    .with_date_field_order(date_field_order)
                    .with_local_offset(local_offset)
                    .with_local_offset_at(local_offset_at)
                    .with_platform_appearance(platform_appearance)
                    .with_external_url_launcher(move |url| {
                        Box::pin(async move { try_open_external_url(&url, address) })
                    }),
                transport,
                UiPresentation::Mobile,
                destination,
                window,
                cx,
            )
        });
        let events = cx.subscribe_in(
            &workspace,
            window,
            |view, source, event: &WorkspaceEvent, window, cx| {
                if view.logging_out
                    || !view
                        .workspace
                        .as_ref()
                        .is_some_and(|current| current.entity_id() == source.entity_id())
                {
                    return;
                }
                match event {
                    WorkspaceEvent::LogOut => view.logout(window, cx),
                    WorkspaceEvent::SessionRejected => view.reject_session(window, cx),
                    WorkspaceEvent::BoardChanged(_)
                    | WorkspaceEvent::SearchClosed(_)
                    | WorkspaceEvent::LinkedItemChanged { .. }
                    | WorkspaceEvent::MyWorkOpened
                    | WorkspaceEvent::WorkspaceOpened(_)
                    | WorkspaceEvent::TeamsChanged(_)
                    | WorkspaceEvent::UsersChanged(_)
                    | WorkspaceEvent::ApiKeysChanged(_)
                    | WorkspaceEvent::PersonalSettingsChanged(_)
                    | WorkspaceEvent::PermissionsChanged(_)
                    | WorkspaceEvent::OwnershipChanged(_)
                    | WorkspaceEvent::SessionsChanged(_)
                    | WorkspaceEvent::ChatsOpened(_)
                    | WorkspaceEvent::NotificationsOpened(_)
                    | WorkspaceEvent::OpenWindow(_)
                    | WorkspaceEvent::ChangeServer(_) => {}
                }
            },
        );
        self.client = Some(client);
        self.workspace = Some(workspace);
        self.last_insets = None;
        self.refresh_safe_area(window, cx);
        self.workspace_events = Some(events);
        self.login = None;
        self.message = "";
        if port != 0 {
            self.start_changes(window, cx);
        }
        cx.notify();
    }

    fn refresh_safe_area(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(workspace) = &self.workspace
            && let Some((top, bottom, keyboard)) =
                window_insets(f32::from(window.viewport_size().height))
        {
            if self.last_insets == Some((top, bottom, keyboard)) {
                return;
            }
            self.last_insets = Some((top, bottom, keyboard));
            workspace.update(cx, |workspace, cx| {
                workspace.set_safe_area(top, bottom, cx);
                workspace.set_keyboard_occlusion(keyboard, cx);
            });
        }
    }

    fn clear_workspace(&mut self) {
        self.logging_out = false;
        self.client = None;
        self.workspace = None;
        self.workspace_events = None;
        self.changes = None;
    }

    fn logout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.logging_out
            || self
                .workspace
                .as_ref()
                .is_some_and(|workspace| workspace.read(cx).is_busy(cx))
        {
            return;
        }
        let (Some(client), Some(connection)) = (self.client.clone(), self.connection) else {
            return;
        };
        self.logging_out = true;
        self.message = "";
        if let Some(workspace) = &self.workspace {
            workspace.update(cx, |workspace, cx| workspace.set_busy(true, cx));
        }
        let development = login::development_identity_enabled();
        let identifier = if development {
            Login::RetryLoad
        } else {
            Login::sign_in(connection.address, window, cx)
        };
        let work = cx
            .background_executor()
            .spawn(async move { client.logout() });
        cx.spawn_in(window, async move |view, cx| {
            let result = work.await;
            _ = view.update_in(cx, |view, window, cx| {
                if !view.logging_out || view.workspace.is_none() {
                    return;
                }
                view.logging_out = false;
                if result.is_ok() || matches!(result, Err(EditError::SessionRejected)) {
                    if development {
                        view.clear_workspace();
                        view.login = Some(identifier);
                        view.message = "Development session ended.";
                    } else {
                        view.forget_session(connection, identifier, window, cx);
                    }
                } else if let Some(workspace) = &view.workspace {
                    workspace.update(cx, |workspace, cx| {
                        workspace.set_busy(false, cx);
                        workspace.set_message("Could not log out".to_owned(), cx);
                    });
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for BoardView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The shared theme owns appearance; the shell applies its status-icon
        // contrast through the existing OS adapter, including the item composer.
        gpui_mobile::set_system_chrome(&gpui_mobile::SystemChromeStyle {
            status_bar_style: if cx.theme().mode.is_dark() {
                gpui_mobile::StatusBarContentStyle::Light
            } else {
                gpui_mobile::StatusBarContentStyle::Dark
            },
            ..Default::default()
        });
        if let Some(login) = &self.login {
            return login.form(self.message, cx);
        }
        div().size_full().children(self.workspace.clone())
    }
}

fn try_open_external_url(url: &str, address: ServerAddress) -> Result<bool, ()> {
    use ::jni::{JValue, jni_sig, jni_str};
    let chat = url
        .strip_prefix(&address.origin())
        .and_then(Workspace::workspace_chat_web_path)
        .map(|id| format!("boardcraft://chats/workspaces/{id}"));
    jni::with_env(|env| {
        let activity = jni::activity(env)?;
        let result: ::jni::errors::Result<bool> = env.with_local_frame(12, |env| {
            let context = env
                .call_method(
                    &activity,
                    jni_str!("getApplicationContext"),
                    jni_sig!("()Landroid/content/Context;"),
                    &[],
                )?
                .l()?;
            let manager = env
                .call_method(
                    &context,
                    jni_str!("getPackageManager"),
                    jni_sig!("()Landroid/content/pm/PackageManager;"),
                    &[],
                )?
                .l()?;
            if manager.is_null() {
                return Ok(false);
            }
            let text = env.new_string(chat.as_deref().unwrap_or(url))?;
            let uri = env
                .call_static_method(
                    jni_str!("android/net/Uri"),
                    jni_str!("parse"),
                    jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                    &[JValue::Object(&text)],
                )?
                .l()?;
            let action = env.new_string("android.intent.action.VIEW")?;
            let intent = env.new_object(
                jni_str!("android/content/Intent"),
                jni_sig!("(Ljava/lang/String;Landroid/net/Uri;)V"),
                &[JValue::Object(&action), JValue::Object(&uri)],
            )?;
            if chat.is_some() {
                let package = env.new_string("com.mjc.boardcraft")?;
                env.call_method(
                    &intent,
                    jni_str!("setPackage"),
                    jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
                    &[JValue::Object(&package)],
                )?;
            }
            // Resolve through the caller's package visibility before starting the intent.
            let handler = env
                .call_method(
                    &intent,
                    jni_str!("resolveActivity"),
                    jni_sig!(
                        "(Landroid/content/pm/PackageManager;)Landroid/content/ComponentName;"
                    ),
                    &[JValue::Object(&manager)],
                )?
                .l()?;
            if handler.is_null() {
                return Ok(false);
            }
            env.call_method(
                &intent,
                jni_str!("setFlags"),
                jni_sig!("(I)Landroid/content/Intent;"),
                &[JValue::Int(0x1400_0000)], // CLEAR_TOP | NEW_TASK.
            )?;
            env.call_method(
                &context,
                jni_str!("startActivity"),
                jni_sig!("(Landroid/content/Intent;)V"),
                &[JValue::Object(&intent)],
            )?;
            Ok(true)
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| "External application launch failed".to_owned())
    })
    .map_err(|_| ())
}

/// Actual OS bar/cutout clearance and keyboard coverage of this drawable area.
fn window_insets(viewport_height: f32) -> Option<(f32, f32, f32)> {
    use ::jni::{JValue, jni_sig, jni_str};
    jni::with_env(|env| {
        let activity = jni::activity(env)?;
        let result: ::jni::errors::Result<Option<(f32, f32, f32)>> =
            env.with_local_frame(40, |env| {
                let resources = env
                    .call_method(
                        &activity,
                        jni_str!("getResources"),
                        jni_sig!("()Landroid/content/res/Resources;"),
                        &[],
                    )?
                    .l()?;
                let metrics = env
                    .call_method(
                        &resources,
                        jni_str!("getDisplayMetrics"),
                        jni_sig!("()Landroid/util/DisplayMetrics;"),
                        &[],
                    )?
                    .l()?;
                let density: f32 = env
                    .get_field(&metrics, jni_str!("density"), jni_sig!("F"))?
                    .f()?;
                if !density.is_finite() || density <= 0.0 {
                    return Ok(None);
                }
                let window = env
                    .call_method(
                        &activity,
                        jni_str!("getWindow"),
                        jni_sig!("()Landroid/view/Window;"),
                        &[],
                    )?
                    .l()?;
                let decor = env
                    .call_method(
                        &window,
                        jni_str!("getDecorView"),
                        jni_sig!("()Landroid/view/View;"),
                        &[],
                    )?
                    .l()?;
                let insets = env
                    .call_method(
                        &decor,
                        jni_str!("getRootWindowInsets"),
                        jni_sig!("()Landroid/view/WindowInsets;"),
                        &[],
                    )?
                    .l()?;
                if insets.is_null() {
                    return Ok(None);
                }
                // These stable-inset APIs are available at the Android 29 minimum
                // and exclude the IME from the board's system-bar clearance.
                let mut top = env
                    .call_method(&insets, jni_str!("getStableInsetTop"), jni_sig!("()I"), &[])?
                    .i()?;
                let mut bottom = env
                    .call_method(
                        &insets,
                        jni_str!("getStableInsetBottom"),
                        jni_sig!("()I"),
                        &[],
                    )?
                    .i()?;
                let cutout = env
                    .call_method(
                        &insets,
                        jni_str!("getDisplayCutout"),
                        jni_sig!("()Landroid/view/DisplayCutout;"),
                        &[],
                    )?
                    .l()?;
                if !cutout.is_null() {
                    top = top.max(
                        env.call_method(
                            &cutout,
                            jni_str!("getSafeInsetTop"),
                            jni_sig!("()I"),
                            &[],
                        )?
                        .i()?,
                    );
                    bottom = bottom.max(
                        env.call_method(
                            &cutout,
                            jni_str!("getSafeInsetBottom"),
                            jni_sig!("()I"),
                            &[],
                        )?
                        .i()?,
                    );
                }
                let api = env
                    .get_static_field(
                        jni_str!("android/os/Build$VERSION"),
                        jni_str!("SDK_INT"),
                        jni_sig!("I"),
                    )?
                    .i()?;
                let keyboard_visible = if api >= 30 {
                    let ime = env
                        .call_static_method(
                            jni_str!("android/view/WindowInsets$Type"),
                            jni_str!("ime"),
                            jni_sig!("()I"),
                            &[],
                        )?
                        .i()?;
                    env.call_method(
                        &insets,
                        jni_str!("isVisible"),
                        jni_sig!("(I)Z"),
                        &[JValue::Int(ime)],
                    )?
                    .z()?
                } else {
                    env.call_method(
                        &insets,
                        jni_str!("getSystemWindowInsetBottom"),
                        jni_sig!("()I"),
                        &[],
                    )?
                    .i()?
                        > bottom
                };
                let keyboard = if keyboard_visible {
                    let frame =
                        env.new_object(jni_str!("android/graphics/Rect"), jni_sig!("()V"), &[])?;
                    env.call_method(
                        &decor,
                        jni_str!("getWindowVisibleDisplayFrame"),
                        jni_sig!("(Landroid/graphics/Rect;)V"),
                        &[JValue::Object(&frame)],
                    )?;
                    let visible_bottom = env
                        .get_field(&frame, jni_str!("bottom"), jni_sig!("I"))?
                        .i()?;
                    let location = env.new_int_array(2)?;
                    env.call_method(
                        &decor,
                        jni_str!("getLocationOnScreen"),
                        jni_sig!("([I)V"),
                        &[JValue::Object(&location)],
                    )?;
                    let mut origin = [0; 2];
                    env.get_int_array_region(&location, 0, &mut origin)?;
                    // If Android already resized the surface, this is zero rather
                    // than applying the IME height a second time.
                    (viewport_height - (visible_bottom - origin[1]) as f32 / density).max(0.)
                } else {
                    0.
                };
                Ok(Some((
                    top.max(0) as f32 / density,
                    bottom.max(0) as f32 / density,
                    keyboard,
                )))
            });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|error| error.to_string())
    })
    .ok()
    .flatten()
}

fn local_clock() -> Option<(u8, u8, UserTimeFormat)> {
    use ::jni::{JValue, jni_sig, jni_str};
    jni::with_env(|env| {
        let app = jni::activity(env)?;
        let result: ::jni::errors::Result<_> = env.with_local_frame(8, |env| {
            let calendar = env
                .call_static_method(
                    jni_str!("java/util/Calendar"),
                    jni_str!("getInstance"),
                    jni_sig!("()Ljava/util/Calendar;"),
                    &[],
                )?
                .l()?;
            let hour = env
                .call_method(&calendar, jni_str!("get"), jni_sig!("(I)I"), &[11.into()])?
                .i()?;
            let minute = env
                .call_method(&calendar, jni_str!("get"), jni_sig!("(I)I"), &[12.into()])?
                .i()?;
            let twenty_four = env
                .call_static_method(
                    jni_str!("android/text/format/DateFormat"),
                    jni_str!("is24HourFormat"),
                    jni_sig!("(Landroid/content/Context;)Z"),
                    &[JValue::Object(&app)],
                )?
                .z()?;
            Ok((hour, minute, twenty_four))
        });
        if result.is_err() {
            env.exception_clear();
        }
        let (hour, minute, twenty_four) = result.map_err(|error| error.to_string())?;
        Ok((
            u8::try_from(hour).map_err(|error| error.to_string())?,
            u8::try_from(minute).map_err(|error| error.to_string())?,
            if twenty_four {
                UserTimeFormat::TwentyFourHour
            } else {
                UserTimeFormat::TwelveHour
            },
        ))
    })
    .ok()
}

fn date_field_order() -> Option<DateFieldOrder> {
    use ::jni::{JValue, jni_sig, jni_str, objects::JCharArray};
    jni::with_env(|env| {
        let app = jni::activity(env)?;
        let result: ::jni::errors::Result<_> = env.with_local_frame(8, |env| {
            let order = env
                .call_static_method(
                    jni_str!("android/text/format/DateFormat"),
                    jni_str!("getDateFormatOrder"),
                    jni_sig!("(Landroid/content/Context;)[C"),
                    &[JValue::Object(&app)],
                )?
                .l()?;
            let order = env.cast_local::<JCharArray>(order)?;
            if order.len(env)? != 3 {
                return Ok(None);
            }
            let mut fields = [0u16; 3];
            order.get_region(env, 0, &mut fields)?;
            Ok(match fields {
                [0x4d, 0x64, 0x79] => Some(DateFieldOrder::MonthDayYear),
                [0x64, 0x4d, 0x79] => Some(DateFieldOrder::DayMonthYear),
                [0x79, 0x4d, 0x64] => Some(DateFieldOrder::YearMonthDay),
                _ => None,
            })
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|error| error.to_string())
    })
    .ok()
    .flatten()
}

/// `Configuration.uiMode`'s night bit: `Some(true)` is light, `Some(false)` is
/// dark, and `None` when the platform reports no mode.
fn platform_appearance() -> Option<bool> {
    use ::jni::{jni_sig, jni_str};
    jni::with_env(|env| {
        let activity = jni::activity(env)?;
        let result: ::jni::errors::Result<Option<bool>> = env.with_local_frame(16, |env| {
            let resources = env
                .call_method(
                    &activity,
                    jni_str!("getResources"),
                    jni_sig!("()Landroid/content/res/Resources;"),
                    &[],
                )?
                .l()?;
            let configuration = env
                .call_method(
                    &resources,
                    jni_str!("getConfiguration"),
                    jni_sig!("()Landroid/content/res/Configuration;"),
                    &[],
                )?
                .l()?;
            // UI_MODE_NIGHT_MASK = 0x30, UI_MODE_NIGHT_NO = 0x10,
            // UI_MODE_NIGHT_YES = 0x20, UI_MODE_NIGHT_UNDEFINED = 0.
            let mode = env
                .get_field(&configuration, jni_str!("uiMode"), jni_sig!("I"))?
                .i()?
                & 0x30;
            Ok(match mode {
                0x10 => Some(true),
                0x20 => Some(false),
                _ => None,
            })
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|error| error.to_string())
    })
    .ok()
    .flatten()
}

fn local_offset() -> Option<i32> {
    let instant = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    local_offset_at(i64::try_from(instant.as_millis()).ok()?)
}

fn local_offset_at(instant_ms: i64) -> Option<i32> {
    use ::jni::{JValue, jni_sig, jni_str};
    jni::with_env(|env| {
        let result: ::jni::errors::Result<_> = env.with_local_frame(8, |env| {
            let zone = env
                .call_static_method(
                    jni_str!("java/util/TimeZone"),
                    jni_str!("getDefault"),
                    jni_sig!("()Ljava/util/TimeZone;"),
                    &[],
                )?
                .l()?;
            // TimeZone.getOffset reports milliseconds; the shared UI wants minutes east.
            let offset = env
                .call_method(
                    &zone,
                    jni_str!("getOffset"),
                    jni_sig!("(J)I"),
                    &[JValue::Long(instant_ms)],
                )?
                .i()?;
            Ok(offset / 60_000)
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|error| error.to_string())
    })
    .ok()
}

fn draft_directory(address: ServerAddress) -> Option<PathBuf> {
    use ::jni::{jni_sig, jni_str};
    use gpui_mobile::android::jni::{activity, get_string, with_env};
    with_env(|env| {
        let app = activity(env)?;
        let directory = env
            .call_method(
                &app,
                jni_str!("getNoBackupFilesDir"),
                jni_sig!("()Ljava/io/File;"),
                &[],
            )
            .and_then(|value| value.l())
            .map_err(|error| error.to_string())?;
        let name = env
            .call_method(
                &directory,
                jni_str!("getAbsolutePath"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )
            .and_then(|value| value.l())
            .map_err(|error| error.to_string())?;
        let directory = PathBuf::from(get_string(env, &name));
        let name = if address.host() == Ipv4Addr::LOCALHOST {
            format!("status-labels-{}", address.port())
        } else {
            format!("status-labels-{}-{}", address.host(), address.port())
        };
        Ok(directory.join(name))
    })
    .ok()
}

// The upstream IME activity inherits NativeActivity's empty onNewIntent.
// A no-display NativeActivity forwards just the URL. Keep it until sign-in
// completes and let the existing GPUI window consume it on its UI thread.
static CHAT_LINK: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

// Stable prefix of ANativeActivity from android/native_activity.h.
#[repr(C)]
struct LinkActivity {
    callbacks: *mut std::ffi::c_void,
    vm: *mut ::jni::sys::JavaVM,
    env: *mut ::jni::sys::JNIEnv,
    clazz: ::jni::sys::jobject,
}

#[unsafe(no_mangle)]
unsafe extern "C" fn boardcraft_chat_link(
    activity: *mut LinkActivity,
    _: *mut std::ffi::c_void,
    _: usize,
) {
    use ::jni::{EnvUnowned, JValue, jni_sig, jni_str, objects::JObject};
    // SAFETY: NativeActivity calls the manifest entry point synchronously
    // with its live main-thread environment and activity object.
    let activity = unsafe { &*activity };
    let mut env = unsafe { EnvUnowned::from_raw(activity.env) };
    let _ = env
        .with_env(|env| -> ::jni::errors::Result<()> {
            let context = unsafe { JObject::from_raw(env, activity.clazz) };
            let result = (|| -> ::jni::errors::Result<()> {
                let intent = env
                    .call_method(
                        &context,
                        jni_str!("getIntent"),
                        jni_sig!("()Landroid/content/Intent;"),
                        &[],
                    )?
                    .l()?;
                let action = env
                    .call_method(
                        &intent,
                        jni_str!("getAction"),
                        jni_sig!("()Ljava/lang/String;"),
                        &[],
                    )?
                    .l()?;
                if jni::get_string(env, &action) != "android.intent.action.VIEW" {
                    return Ok(());
                }
                let data = env
                    .call_method(
                        &intent,
                        jni_str!("getDataString"),
                        jni_sig!("()Ljava/lang/String;"),
                        &[],
                    )?
                    .l()?;
                let url = jni::get_string(env, &data);
                if url.is_empty() || url.len() > 160 {
                    return Ok(());
                }
                let launch =
                    env.new_object(jni_str!("android/content/Intent"), jni_sig!("()V"), &[])?;
                let class = env.new_string("dev.gpui.mobile.GpuiInputActivity")?;
                env.call_method(
                    &launch,
                    jni_str!("setClassName"),
                    jni_sig!(
                        "(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;"
                    ),
                    &[JValue::Object(&context), JValue::Object(&class)],
                )?;
                // NEW_TASK | REORDER_TO_FRONT | SINGLE_TOP. Never recreate the GPUI window.
                env.call_method(
                    &launch,
                    jni_str!("setFlags"),
                    jni_sig!("(I)Landroid/content/Intent;"),
                    &[JValue::Int(0x3002_0000)],
                )?;
                env.call_method(
                    &context,
                    jni_str!("startActivity"),
                    jni_sig!("(Landroid/content/Intent;)V"),
                    &[JValue::Object(&launch)],
                )?;
                if let Ok(mut pending) = CHAT_LINK.lock() {
                    *pending = Some(url);
                }
                Ok(())
            })();
            if result.is_err() {
                env.exception_clear();
            }
            env.call_method(&context, jni_str!("finish"), jni_sig!("()V"), &[])?;
            Ok(())
        })
        .into_outcome();
}

#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    // Emulator verification uses GL; physical devices try Vulkan with GL fallback.
    host::set_gpu_backend(if cfg!(target_arch = "aarch64") {
        host::GpuBackend::Auto
    } else {
        host::GpuBackend::Gl
    });
    jni::install_panic_hook();
    let _platform = jni::init_platform(&app);
    let platform = jni::shared_platform().expect("Android platform initialized");
    Application::with_platform(platform.into_rc())
        .with_assets(AndroidAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            // New Android system emoji fonts use COLRv1, which the pinned
            // renderer cannot rasterize. Its prepared host already supplies a
            // bitmap fallback; register it through the native text adapter.
            if let Err(error) = cx.text_system().add_fonts(vec![std::borrow::Cow::Borrowed(
                include_bytes!("../.deps/gpui-mobile/example/android/gradle/app/src/main/assets/fonts/NotoColorEmoji.ttf"),
            )]) {
                eprintln!("cannot register the native emoji fallback: {error:#}");
            }
            boardcraft_ui::apply_board_theme(platform_appearance(), cx);
            cx.open_window(WindowOptions::default(), |window, cx| {
                let view = cx.new(|cx| BoardView::new(window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            })
            .expect("open board application window");
            cx.activate(true);
        });
}
