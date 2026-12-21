use boardcraft_client::EditClient;
use boardcraft_ui::workspace::{BoardDestination, Workspace};
use gpui_kit::{App, Entity, Window};
use serde_json::{Value, json};
use std::{
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};
use uuid::Uuid;

type Frame = Result<(BoardDestination, image::RgbaImage), String>;

struct Capture {
    target: Option<BoardDestination>,
    requested: Instant,
    navigating: bool,
    reply: mpsc::Sender<Frame>,
}

pub struct Mounted {
    pub(super) client: EditClient,
    capture: Mutex<Option<Capture>>,
}

impl Mounted {
    pub(super) fn new(client: EditClient) -> Self {
        Self {
            client,
            capture: Mutex::default(),
        }
    }

    pub(super) fn screenshot(
        &self,
        target: Option<(Uuid, Uuid)>,
        bytes: &mut Vec<u8>,
    ) -> Result<Value, String> {
        let (reply, response) = mpsc::channel();
        let target = target.map(|(board, view)| BoardDestination::view(board, Some(view)));
        *self.capture.lock().unwrap() = Some(Capture {
            target,
            requested: Instant::now(),
            navigating: false,
            reply,
        });
        let (view, image) = response.recv_timeout(Duration::from_secs(15)).map_err(
            |_| "View unavailable. Restore the desktop and check the selected board and view.",
        )??;
        image
            .write_to(
                &mut std::io::Cursor::new(&mut *bytes),
                image::ImageFormat::Png,
            )
            .map_err(|_| "Could not encode PNG.")?;
        Ok(
            json!({"board_id":view.board_id,"view_id":view.view_id,"width":image.width(),"height":image.height(),"size":bytes.len()}),
        )
    }

    pub fn capture_if_requested(
        &self,
        workspace: &Entity<Workspace>,
        w: &mut Window,
        cx: &mut App,
    ) {
        let mut slot = self.capture.lock().unwrap();
        let Some(request) = slot.as_mut() else { return };
        if request.requested.elapsed() >= Duration::from_secs(15) {
            slot.take();
            return;
        }
        let current = workspace.read(cx);
        if current.is_busy(cx) {
            return;
        }
        if let Some(target) = request.target
            && (current.destination() != Some(target) || current.displayed_board().is_none())
        {
            if !request.navigating {
                request.navigating = true;
                workspace.update(cx, |workspace, cx| workspace.navigate(Some(target), w, cx));
            }
            return;
        }
        let Some(destination) = current
            .destination()
            .filter(|_| current.displayed_board().is_some())
        else {
            let request = slot.take().unwrap();
            let _ = request
                .reply
                .send(Err("Open a board view before taking a screenshot.".into()));
            return;
        };
        // The board shell mounts before its visual report arrives.
        let Some(area) = current.board_bounds(cx) else {
            return;
        };
        let request = slot.take().unwrap();
        let scale = w.scale_factor();
        let px = move |v: gpui_kit::Pixels| (f32::from(v) * scale).round() as u32;
        let session = workspace.downgrade();
        gpui_windows::capture_next_frame(w.window_handle(), move |frame| {
            let result = frame.map_err(|e| e.to_string()).and_then(|frame| {
                let (x, y) = (px(area.origin.x), px(area.origin.y));
                let width = px(area.size.width).min(frame.width().saturating_sub(x));
                let height = px(area.size.height).min(frame.height().saturating_sub(y));
                if session.upgrade().is_none() || width == 0 || height == 0 {
                    return Err("Board view is unavailable.".into());
                }
                Ok((
                    destination,
                    image::imageops::crop_imm(&frame, x, y, width, height).to_image(),
                ))
            });
            let _ = request.reply.send(result);
        });
        w.refresh();
    }
}
