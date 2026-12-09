use std::{cell::Cell, time::Instant};

use crate::vsync::QPC_TICKS_PER_SECOND;

pub(crate) const FRAME_TIMING_TIMER_ID: usize = 2;
pub(crate) const FRAME_TIMING_INTERVAL_MS: u32 = 500;

thread_local! {
    pub(crate) static SHOW_FRAME_TIMING: Cell<bool> = const { Cell::new(false) };
}

/// Enable DXGI frame timing in the native titles of windows on this UI thread.
pub fn enable_frame_timing_titles() {
    SHOW_FRAME_TIMING.set(true);
}

#[derive(Clone, Copy)]
pub(crate) struct FrameCounts {
    pub submitted: u64,
    pub displayed: Option<(u32, i64)>,
}

pub(crate) struct FrameTiming {
    base_title: String,
    title: String,
    last_sample: Option<(Instant, FrameCounts)>,
}

impl FrameTiming {
    pub fn new(base_title: &str) -> Self {
        Self {
            base_title: base_title.to_owned(),
            title: format!("{base_title} | DXGI frame timing"),
            last_sample: None,
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn update(&mut self, counts: Option<FrameCounts>) -> Option<&str> {
        let now = Instant::now();
        let last = std::mem::replace(&mut self.last_sample, counts.map(|counts| (now, counts)));
        let title = if let (Some((then, previous)), Some((_, current))) = (last, self.last_sample)
            && let Some(frames) = current.submitted.checked_sub(previous.submitted)
            && frames > 1
        {
            let submitted = (frames as f64 / (now - then).as_secs_f64()).round() as u64;
            let displayed = previous.displayed.zip(current.displayed).and_then(
                |((before, before_ticks), (after, after_ticks))| {
                    let count = after.checked_sub(before)?;
                    let ticks = after_ticks - before_ticks;
                    if count == 0 || ticks <= 0 {
                        return None;
                    }
                    let seconds = ticks as f64 / *QPC_TICKS_PER_SECOND as f64;
                    Some((f64::from(count) / seconds).round() as u64)
                },
            );
            match displayed {
                Some(displayed) => format!(
                    "{} | {submitted} FPS submitted | {displayed} FPS displayed (DXGI)",
                    self.base_title
                ),
                None => format!(
                    "{} | {submitted} FPS submitted | Display timing unavailable",
                    self.base_title
                ),
            }
        } else {
            format!("{} | DXGI frame timing", self.base_title)
        };
        if title == self.title {
            return None;
        }
        self.title = title;
        Some(&self.title)
    }
}
