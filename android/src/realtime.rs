//! Android's blocking event feed adapter. The shared client reconnects and
//! the shared UI policy decides which delivered notifications may alert.
use crate::BoardView;
use boardcraft_client::{ChangeEvent, ChangeKind, EditClient, EditError};
use boardcraft_ui::notification_policy::{self, AppVisibility};
use gpui_kit::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::Duration,
};

pub(super) struct Changes {
    stop: Arc<AtomicBool>,
}

impl Drop for Changes {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn open(client: EditClient) -> (Receiver<Result<ChangeEvent, EditError>>, Changes) {
    let (sender, events) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
    std::thread::spawn(move || {
        // Reconnect from the last applied sequence; retained history closes
        // the gap. A rejected session stops the feed and asks for sign-in.
        boardcraft_client::follow_changes(
            &client,
            &worker_stop,
            |mut event| {
                // Android suspends GPUI frames when the activity is stopped.
                // Post from the connected feed and let the shared UI refresh
                // its inbox on resume without issuing a second OS alert.
                if let ChangeKind::NotificationDelivered(id) = event.kind {
                    event.kind = ChangeKind::NotificationsChanged;
                    if !worker_stop.load(Ordering::Relaxed)
                        && visibility() == AppVisibility::Background
                        && let Ok(page) = client.list_notifications(true)
                        && let Some(row) = page.notifications.iter().find(|row| row.id == id)
                        && notification_policy::push_eligible(row)
                        && let Ok(settings) = client.notification_settings()
                        && !worker_stop.load(Ordering::Relaxed)
                        && notification_policy::should_alert(row, &settings, visibility())
                    {
                        crate::notification_alert::show(row);
                    }
                }
                sender.send(Ok(event)).is_ok()
            },
            || {
                let _ = sender.send(Err(EditError::SessionRejected));
            },
        );
    });
    (events, Changes { stop })
}

fn visibility() -> AppVisibility {
    if crate::notification_alert::backgrounded() {
        AppVisibility::Background
    } else {
        AppVisibility::Foreground
    }
}

impl BoardView {
    pub(super) fn start_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes.is_some() {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let (events, changes) = open(client);
        let stop = changes.stop.clone();
        self.changes = Some(changes);
        cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let drained = view.update_in(cx, |view, window, cx| {
                    if !view
                        .changes
                        .as_ref()
                        .is_some_and(|changes| Arc::ptr_eq(&changes.stop, &stop))
                    {
                        return false;
                    }
                    loop {
                        match events.try_recv() {
                            Ok(Ok(event)) => {
                                if let Some(workspace) = &view.workspace {
                                    workspace.update(cx, |workspace, cx| {
                                        workspace.receive_change(event, window, cx)
                                    });
                                }
                            }
                            Ok(Err(_)) => {
                                view.reject_session(window, cx);
                                return false;
                            }
                            Err(TryRecvError::Empty) => return true,
                            Err(TryRecvError::Disconnected) => return false,
                        }
                    }
                });
                if !matches!(drained, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
}
