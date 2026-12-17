//! Android's blocking event feed. Shared Workspace applies the accepted change.
use crate::BoardView;
use boardcraft_mobile_edit_client::{ChangeEvent, EditClient, EditError};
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
        let mut last = None;
        while !worker_stop.load(Ordering::Relaxed) {
            match client.subscribe_changes_from(last) {
                Ok(mut feed) => loop {
                    if worker_stop.load(Ordering::Relaxed) {
                        return;
                    }
                    match feed.next() {
                        Ok(mut event) => {
                            last = Some(event.seq);
                            // Android suspends GPUI frames when the activity is stopped.
                            // Post from the connected feed and let the shared UI refresh
                            // its inbox on resume without issuing a second OS alert.
                            use boardcraft_mobile_edit_client::ChangeKind;
                            if let ChangeKind::NotificationDelivered(id) = event.kind {
                                event.kind = ChangeKind::NotificationsChanged;
                                if !worker_stop.load(Ordering::Relaxed)
                                    && crate::notification_alert::backgrounded()
                                    && let Ok(page) = client.list_notifications(true)
                                    && let Some(row) =
                                        page.notifications.iter().find(|row| row.id == id)
                                    && row.push_eligible
                                    && row.seen_at.is_none()
                                    && client.notification_settings().is_ok_and(|s| s.push_enabled)
                                    && !worker_stop.load(Ordering::Relaxed)
                                    && crate::notification_alert::backgrounded()
                                {
                                    crate::notification_alert::show(row);
                                }
                            }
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
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    (events, Changes { stop })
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
