//! Android's blocking event feed. Shared Workspace applies the accepted change.
use crate::BoardView;
use boardcraft_mobile_edit_client::{ChangeEvent, EditClient};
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

fn open(client: EditClient) -> (Receiver<ChangeEvent>, Changes) {
    let (sender, events) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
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
                            Ok(event) => {
                                if let Some(workspace) = &view.workspace {
                                    workspace.update(cx, |workspace, cx| {
                                        workspace.receive_change(event, window, cx)
                                    });
                                }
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
