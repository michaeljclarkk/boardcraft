//! Decoded audio and the output adapter the Files preview plays through.
//!
//! The shared UI owns the transport (play, pause, seek, volume, position) and
//! the shells only supply the output device. Native shells and the browser both
//! use the same `SystemAudio` adapter: WASAPI on Windows, AAudio on Android and
//! Web Audio on wasm, with the resampling and the playhead in one place.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};

/// One decoded audio track: interleaved `f32` frames at the file's own rate.
#[derive(Clone, Debug)]
pub struct AudioClip {
    sample_rate: u32,
    channels: u16,
    samples: Arc<[f32]>,
}

impl AudioClip {
    pub fn new(sample_rate: u32, channels: u16, samples: Vec<f32>) -> Option<Self> {
        let channels = channels.max(1);
        if sample_rate == 0 || samples.is_empty() || samples.len() % usize::from(channels) != 0 {
            return None;
        }
        Some(Self {
            sample_rate,
            channels,
            samples: samples.into(),
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn frames(&self) -> u64 {
        (self.samples.len() / usize::from(self.channels)) as u64
    }

    pub fn duration_secs(&self) -> f64 {
        self.frames() as f64 / f64::from(self.sample_rate)
    }
}

/// The shell's output device. Opening is synchronous so the browser can create
/// and resume its audio context inside the Play gesture.
pub trait AudioOut {
    fn open(&self, clip: AudioClip, start_frame: u64) -> Result<Box<dyn AudioPlayback>, String>;
}

/// One open output stream. Dropping it releases the device.
pub trait AudioPlayback {
    fn set_paused(&mut self, paused: bool);
    fn set_volume(&mut self, volume: f32);
    fn seek(&mut self, frame: u64);
    fn position_frames(&self) -> u64;
    fn is_finished(&self) -> bool;
}

/// Where the preview transport is in its own lifecycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioPhase {
    Ready,
    Playing,
    Paused,
    Ended,
    Failed,
}

/// The shared audio transport for one previewed file. It owns the decoded clip
/// and the optional open output stream; the preview only reads it and calls the
/// commands.
pub struct AudioSession {
    clip: AudioClip,
    out: Rc<dyn AudioOut>,
    playback: RefCell<Option<Box<dyn AudioPlayback>>>,
    phase: Cell<AudioPhase>,
    /// Playhead in clip frames. Authoritative while no stream is open; the
    /// stream's consumed-frame counter takes over once output starts.
    position: Cell<u64>,
    volume: Cell<f32>,
    muted: Cell<bool>,
    error: RefCell<Option<String>>,
}

impl PartialEq for AudioSession {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl std::fmt::Debug for AudioSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioSession")
            .field("phase", &self.phase.get())
            .field("duration_secs", &self.duration_secs())
            .field("position_secs", &self.position_secs())
            .finish()
    }
}

impl AudioSession {
    pub fn new(clip: AudioClip, out: Rc<dyn AudioOut>) -> Self {
        Self {
            clip,
            out,
            playback: RefCell::new(None),
            phase: Cell::new(AudioPhase::Ready),
            position: Cell::new(0),
            volume: Cell::new(1.),
            muted: Cell::new(false),
            error: RefCell::new(None),
        }
    }

    pub fn duration_secs(&self) -> f64 {
        self.clip.duration_secs()
    }

    pub fn phase(&self) -> AudioPhase {
        self.phase.get()
    }

    pub fn is_playing(&self) -> bool {
        self.phase.get() == AudioPhase::Playing
    }

    pub fn error(&self) -> Option<String> {
        self.error.borrow().clone()
    }

    pub fn position_secs(&self) -> f64 {
        self.position_frames() as f64 / f64::from(self.clip.sample_rate())
    }

    pub fn position_frames(&self) -> u64 {
        self.playback
            .borrow()
            .as_ref()
            .map_or(self.position.get(), |playback| playback.position_frames())
    }

    pub fn volume(&self) -> f32 {
        self.volume.get()
    }

    pub fn muted(&self) -> bool {
        self.muted.get()
    }

    /// Starts or resumes output. The browser's audio context is created here, so
    /// this must run inside the Play click rather than when the file opens.
    pub fn play(&self) -> bool {
        match self.phase.get() {
            AudioPhase::Playing => return false,
            AudioPhase::Ended => {
                self.seek_frames(0);
            }
            _ => (),
        }
        let effective = self.effective_volume();
        if self.playback.borrow().is_none() {
            match self
                .out
                .open(self.clip.clone(), self.position.get())
                .map_err(|error| error)
            {
                Ok(mut playback) => {
                    playback.set_volume(effective);
                    *self.playback.borrow_mut() = Some(playback);
                }
                Err(error) => {
                    self.phase.set(AudioPhase::Failed);
                    *self.error.borrow_mut() = Some(error);
                    return true;
                }
            }
        }
        if let Some(playback) = self.playback.borrow_mut().as_mut() {
            playback.set_paused(false);
            playback.set_volume(effective);
        }
        self.phase.set(AudioPhase::Playing);
        true
    }

    /// Pauses without releasing the device, matching the reference player's
    /// Play/Pause toggle.
    pub fn pause(&self) -> bool {
        if self.phase.get() != AudioPhase::Playing {
            return false;
        }
        self.capture_position();
        if let Some(playback) = self.playback.borrow_mut().as_mut() {
            playback.set_paused(true);
        }
        self.phase.set(AudioPhase::Paused);
        true
    }

    pub fn toggle(&self) -> bool {
        if self.is_playing() {
            self.pause()
        } else {
            self.play()
        }
    }

    /// Moves the playhead. Scrubbing while paused keeps the stream open so a
    /// resume starts at the new place.
    pub fn seek_secs(&self, seconds: f64) -> bool {
        let frames = (seconds.max(0.) * f64::from(self.clip.sample_rate())).round() as u64;
        self.seek_frames(frames)
    }

    pub fn seek_frames(&self, frame: u64) -> bool {
        let frame = frame.min(self.clip.frames());
        self.position.set(frame);
        {
            let mut playback = self.playback.borrow_mut();
            if let Some(playback) = playback.as_mut() {
                playback.seek(frame);
            }
        }
        if frame >= self.clip.frames() {
            if self.phase.get() == AudioPhase::Playing {
                *self.playback.borrow_mut() = None;
                self.phase.set(AudioPhase::Ended);
            }
        } else if self.phase.get() == AudioPhase::Ended {
            self.phase.set(AudioPhase::Paused);
        }
        true
    }

    pub fn set_volume(&self, volume: f32) -> bool {
        self.volume.set(volume.clamp(0., 1.));
        if self.muted.get() {
            self.muted.set(false);
        }
        let effective = self.effective_volume();
        if let Some(playback) = self.playback.borrow_mut().as_mut() {
            playback.set_volume(effective);
        }
        true
    }

    pub fn toggle_mute(&self) -> bool {
        self.muted.set(!self.muted.get());
        let effective = self.effective_volume();
        if let Some(playback) = self.playback.borrow_mut().as_mut() {
            playback.set_volume(effective);
        }
        true
    }

    /// Samples the open stream. Returns whether the visible state changed, so
    /// the preview repaints only while the playhead moves or playback ends.
    pub fn poll(&self) -> bool {
        if self.phase.get() != AudioPhase::Playing {
            return false;
        }
        let finished = self
            .playback
            .borrow()
            .as_ref()
            .is_some_and(|playback| playback.is_finished());
        if finished {
            self.position.set(self.clip.frames());
            self.playback.borrow_mut().take();
            self.phase.set(AudioPhase::Ended);
            return true;
        }
        true
    }

    /// Stops output and releases the device.
    pub fn stop(&self) {
        *self.playback.borrow_mut() = None;
        self.phase.set(AudioPhase::Ready);
        self.position.set(0);
    }

    fn capture_position(&self) {
        if let Some(playback) = self.playback.borrow().as_ref() {
            self.position.set(playback.position_frames());
        }
    }

    fn effective_volume(&self) -> f32 {
        if self.muted.get() {
            0.
        } else {
            self.volume.get()
        }
    }
}

/// The one output adapter: a cpal stream with the transport's resampling,
/// playhead and volume in its callback.
pub struct SystemAudio;

impl AudioOut for SystemAudio {
    fn open(&self, clip: AudioClip, start_frame: u64) -> Result<Box<dyn AudioPlayback>, String> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "No audio output device is available.".to_string())?;
        let supported = device
            .default_output_config()
            .map_err(|error| error.to_string())?;
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();

        let shared = Arc::new(Shared {
            clip: clip.clone(),
            pos: AtomicU64::new(start_frame.min(clip.frames())),
            seek: AtomicU64::new(u64::MAX),
            volume: AtomicU32::new(1f32.to_bits()),
            finished: AtomicBool::new(false),
        });
        let renderer = Renderer {
            shared: shared.clone(),
            step: f64::from(clip.sample_rate()) / f64::from(config.sample_rate),
            out_channels: usize::from(config.channels),
            cursor: start_frame.min(clip.frames()) as f64,
        };
        let stream = build_stream(&device, config, sample_format, renderer)?;
        stream.play().map_err(|error| error.to_string())?;
        Ok(Box::new(SystemPlayback { shared, stream }))
    }
}

fn build_stream(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    format: cpal::SampleFormat,
    renderer: Renderer,
) -> Result<cpal::Stream, String> {
    match format {
        cpal::SampleFormat::F32 => stream_with::<f32>(device, config, renderer),
        cpal::SampleFormat::I16 => stream_with::<i16>(device, config, renderer),
        cpal::SampleFormat::U16 => stream_with::<u16>(device, config, renderer),
        cpal::SampleFormat::I32 => stream_with::<i32>(device, config, renderer),
        cpal::SampleFormat::U32 => stream_with::<u32>(device, config, renderer),
        cpal::SampleFormat::I8 => stream_with::<i8>(device, config, renderer),
        cpal::SampleFormat::U8 => stream_with::<u8>(device, config, renderer),
        cpal::SampleFormat::F64 => stream_with::<f64>(device, config, renderer),
        cpal::SampleFormat::I64 => stream_with::<i64>(device, config, renderer),
        cpal::SampleFormat::U64 => stream_with::<u64>(device, config, renderer),
        other => Err(format!("Audio output format {other} is not supported.")),
    }
}

fn stream_with<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut renderer: Renderer,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32> + cpal::Sample,
{
    use cpal::traits::DeviceTrait;

    let error = |_error| ();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| renderer.fill(data),
            error,
            None,
        )
        .map_err(|error| error.to_string())
}

struct Shared {
    clip: AudioClip,
    pos: AtomicU64,
    seek: AtomicU64,
    volume: AtomicU32,
    finished: AtomicBool,
}

impl Shared {
    fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }
}

struct Renderer {
    shared: Arc<Shared>,
    /// Clip frames advanced per output frame.
    step: f64,
    out_channels: usize,
    /// Playhead in clip frames, including the resampling fraction.
    cursor: f64,
}

impl Renderer {
    fn fill<T: cpal::FromSample<f32> + cpal::Sample>(&mut self, data: &mut [T]) {
        let Shared {
            clip,
            pos,
            seek,
            finished,
            ..
        } = &*self.shared;
        let requested = seek.swap(u64::MAX, Ordering::Relaxed);
        if requested != u64::MAX {
            self.cursor = requested as f64;
            finished.store(false, Ordering::Relaxed);
        }
        let volume = self.shared.volume();
        let frames = clip.frames();
        let clip_channels = usize::from(clip.channels());
        let out_channels = self.out_channels.max(1);
        for frame in data.chunks_mut(out_channels) {
            if self.cursor >= frames as f64 {
                for sample in frame.iter_mut() {
                    *sample = T::from_sample(0f32);
                }
                finished.store(true, Ordering::Relaxed);
                continue;
            }
            let index = self.cursor.floor() as u64;
            let frac = (self.cursor - index as f64) as f32;
            let base = index as usize * clip_channels;
            let next = if index + 1 < frames {
                base + clip_channels
            } else {
                base
            };
            for (channel, sample) in frame.iter_mut().enumerate() {
                let source = if clip_channels == 1 {
                    0
                } else {
                    channel.min(clip_channels - 1)
                };
                let first = clip.samples[base + source];
                let second = clip.samples[next + source];
                *sample = T::from_sample((first + (second - first) * frac) * volume);
            }
            self.cursor += self.step;
            pos.store(self.cursor.min(frames as f64) as u64, Ordering::Relaxed);
        }
        if self.cursor >= frames as f64 {
            finished.store(true, Ordering::Relaxed);
        }
    }
}

struct SystemPlayback {
    shared: Arc<Shared>,
    stream: cpal::Stream,
}

impl AudioPlayback for SystemPlayback {
    fn set_paused(&mut self, paused: bool) {
        use cpal::traits::StreamTrait;

        let _ = if paused {
            self.stream.pause()
        } else {
            self.stream.play()
        };
    }

    fn set_volume(&mut self, volume: f32) {
        self.shared
            .volume
            .store(volume.clamp(0., 1.).to_bits(), Ordering::Relaxed);
    }

    fn seek(&mut self, frame: u64) {
        self.shared
            .seek
            .store(frame.min(self.shared.clip.frames()), Ordering::Relaxed);
        self.shared
            .pos
            .store(frame.min(self.shared.clip.frames()), Ordering::Relaxed);
        self.shared.finished.store(false, Ordering::Relaxed);
    }

    fn position_frames(&self) -> u64 {
        self.shared
            .pos
            .load(Ordering::Relaxed)
            .min(self.shared.clip.frames())
    }

    fn is_finished(&self) -> bool {
        self.shared.finished.load(Ordering::Relaxed)
    }
}

/// One video track's samples, kept as byte offsets into the file so a seek only
/// reads the packets it decodes. The container headers and the packet table are
/// parsed once, on the shell's background executor.
#[derive(Clone, Debug)]
pub struct VideoClip {
    bytes: Arc<Vec<u8>>,
    params: craft_media::CodecParams,
    samples: Vec<VideoSample>,
    timescale: u32,
    width: u32,
    height: u32,
    duration_secs: f64,
    extension: String,
}

#[derive(Clone, Copy, Debug)]
struct VideoSample {
    offset: u64,
    size: u32,
    pts: i64,
    duration: u32,
    key: bool,
}

impl VideoClip {
    /// Demux the first video track of an MP4/MOV. Only H.264 is built into this
    /// preview; another codec or container returns the reference's playback note.
    pub fn open(bytes: Vec<u8>, name: &str) -> Result<Self, String> {
        let extension = name
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !matches!(extension.as_str(), "mp4" | "m4v" | "mov") {
            return Err(VIDEO_UNAVAILABLE.into());
        }
        let file = craft_media::isobmff::open(bytes.as_slice())
            .map_err(|_| VIDEO_UNAVAILABLE.to_string())?;
        let track_index = file
            .track_of_kind(craft_media::isobmff::TrackKind::Video)
            .ok_or_else(|| VIDEO_UNAVAILABLE.to_string())?;
        let track = &file.tracks[track_index];
        let params = track.codec_params();
        if params.codec != craft_media::CodecId::H264 || track.samples.is_empty() {
            return Err(VIDEO_UNAVAILABLE.into());
        }
        let timescale = track.timescale.max(1);
        let samples: Vec<VideoSample> = track
            .samples
            .iter()
            .map(|sample| VideoSample {
                offset: sample.offset,
                size: sample.size,
                pts: sample.pts,
                duration: sample.duration,
                key: sample.is_sync,
            })
            .collect();
        let end = samples
            .iter()
            .map(|sample| sample.pts.saturating_add(i64::from(sample.duration)))
            .max()
            .unwrap_or(0)
            .max(0);
        let duration_secs = if end > 0 {
            end as f64 / f64::from(timescale)
        } else {
            track.duration as f64 / f64::from(timescale)
        };
        let width = params
            .width
            .or_else(|| track.video().map(|video| u32::from(video.width)))
            .unwrap_or(track.width)
            .max(1);
        let height = params
            .height
            .or_else(|| track.video().map(|video| u32::from(video.height)))
            .unwrap_or(track.height)
            .max(1);
        Ok(Self {
            bytes: Arc::new(bytes),
            params,
            samples,
            timescale,
            width,
            height,
            duration_secs,
            extension,
        })
    }

    pub fn duration_secs(&self) -> f64 {
        self.duration_secs
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    /// The soundtrack, when the container has one. The same clip bytes are decoded
    /// through craft-audio's MP4 track reader; a silent video is not an error.
    pub fn audio_clip(&self) -> Option<AudioClip> {
        let (info, buffer) = craft_audio::decode(&self.bytes, Some(&self.extension)).ok()?;
        AudioClip::new(info.sample_rate, info.channels, buffer.interleaved())
    }

    fn sample_bytes(&self, index: usize) -> Option<&[u8]> {
        let sample = self.samples.get(index)?;
        let start = usize::try_from(sample.offset).ok()?;
        let end = start.checked_add(sample.size as usize)?;
        self.bytes.get(start..end)
    }

    fn secs(&self, pts: i64) -> f64 {
        pts.max(0) as f64 / f64::from(self.timescale)
    }

    /// Decode order index of the sample presented at `seconds`, then the random
    /// access point that precedes it so a seek starts with a clean reference set.
    fn seek_sample(&self, seconds: f64) -> usize {
        let target = (seconds.max(0.) * f64::from(self.timescale)) as i64;
        let index = self
            .samples
            .iter()
            .enumerate()
            .filter(|(_, sample)| sample.pts <= target)
            .map(|(index, _)| index)
            .max()
            .unwrap_or(0);
        let mut start = index;
        while start > 0 && !self.samples[start].key {
            start -= 1;
        }
        start
    }
}

/// One decoded frame as the preview paints it. Straight-alpha RGBA8 is swizzled
/// to the BGRA bytes GPUI's raster path expects.
#[derive(Clone, Debug)]
pub struct VideoFrameImage {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub pts_secs: f64,
}

/// Decodes one video track sequentially, returning display-order frames. It is
/// built and used only on the shell's background executor; the UI owns no codec.
pub struct VideoReader {
    clip: VideoClip,
    decoder: craft_video::TrackDecoder,
    next_sample: usize,
    pending: VecDeque<craft_video::frame::VideoFrame>,
    flushed: bool,
    skip_before: f64,
}

impl VideoReader {
    pub fn new(clip: VideoClip, start_secs: f64) -> Result<Self, String> {
        let decoder = craft_video::TrackDecoder::with_threads(&clip.params, 1)
            .map_err(|_| VIDEO_UNAVAILABLE.to_string())?;
        let next_sample = clip.seek_sample(start_secs);
        Ok(Self {
            skip_before: start_secs - 0.001,
            clip,
            decoder,
            next_sample,
            pending: VecDeque::new(),
            flushed: false,
        })
    }

    /// The next frame at or after the requested start, or `None` at end of track.
    pub fn next_frame(&mut self) -> Option<Result<VideoFrameImage, String>> {
        loop {
            while let Some(frame) = self.pending.pop_front() {
                if self.clip.secs(frame.pts.unwrap_or(0)) + 0.001 < self.skip_before {
                    continue;
                }
                return Some(
                    frame_image(&frame, self.clip.timescale)
                        .ok_or_else(|| VIDEO_UNAVAILABLE.to_string()),
                );
            }
            if self.next_sample < self.clip.samples.len() {
                let index = self.next_sample;
                self.next_sample += 1;
                let Some(sample) = self.clip.samples.get(index) else {
                    continue;
                };
                let Some(bytes) = self.clip.sample_bytes(index) else {
                    return Some(Err(VIDEO_UNAVAILABLE.into()));
                };
                match self.decoder.decode(bytes, sample.pts) {
                    Ok(frames) => self.pending.extend(frames),
                    Err(_) => return Some(Err(VIDEO_UNAVAILABLE.into())),
                }
                continue;
            }
            if self.flushed {
                return None;
            }
            self.flushed = true;
            match self.decoder.flush() {
                Ok(frames) => self.pending.extend(frames),
                Err(_) => return Some(Err(VIDEO_UNAVAILABLE.into())),
            }
        }
    }
}

/// The shared video transport for one previewed file. Frames are produced by
/// [`VideoReader`] off the UI thread; this holds the current picture, the clock,
/// and the soundtrack's audio session when the container has one.
pub struct VideoSession {
    clip: VideoClip,
    audio: Option<Arc<AudioSession>>,
    phase: Cell<VideoPhase>,
    position: Cell<f64>,
    frame: RefCell<Option<Arc<RenderImage>>>,
    volume: Cell<f32>,
    muted: Cell<bool>,
    error: RefCell<Option<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoPhase {
    Ready,
    Playing,
    Paused,
    Ended,
    Failed,
}

impl PartialEq for VideoSession {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl std::fmt::Debug for VideoSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoSession")
            .field("phase", &self.phase.get())
            .field("duration_secs", &self.duration_secs())
            .finish()
    }
}

impl VideoSession {
    pub fn new(
        clip: VideoClip,
        audio: Option<Arc<AudioSession>>,
        first: Option<VideoFrameImage>,
    ) -> Self {
        let position = first.as_ref().map_or(0., |frame| frame.pts_secs);
        Self {
            clip,
            audio,
            phase: Cell::new(VideoPhase::Ready),
            position: Cell::new(position),
            frame: RefCell::new(first.map(|frame| frame.image)),
            volume: Cell::new(1.),
            muted: Cell::new(false),
            error: RefCell::new(None),
        }
    }

    pub fn duration_secs(&self) -> f64 {
        self.clip.duration_secs().max(
            self.audio
                .as_ref()
                .map_or(0., |audio| audio.duration_secs()),
        )
    }

    pub fn clip(&self) -> VideoClip {
        self.clip.clone()
    }

    pub fn phase(&self) -> VideoPhase {
        self.phase.get()
    }

    pub fn is_playing(&self) -> bool {
        self.phase.get() == VideoPhase::Playing
    }

    pub fn error(&self) -> Option<String> {
        self.error.borrow().clone()
    }

    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    pub fn frame(&self) -> Option<Arc<RenderImage>> {
        self.frame.borrow().clone()
    }

    pub fn width(&self) -> u32 {
        self.clip.width()
    }

    pub fn height(&self) -> u32 {
        self.clip.height()
    }

    pub fn position_secs(&self) -> f64 {
        if let Some(audio) = &self.audio
            && audio.phase() != AudioPhase::Ended
        {
            return audio.position_secs().min(self.duration_secs());
        }
        self.position.get()
    }

    pub fn volume(&self) -> f32 {
        self.audio
            .as_ref()
            .map_or(self.volume.get(), |audio| audio.volume())
    }

    pub fn muted(&self) -> bool {
        self.audio
            .as_ref()
            .map_or(self.muted.get(), |audio| audio.muted())
    }

    pub fn play(&self) {
        if self.is_playing() {
            return;
        }
        if self.phase.get() == VideoPhase::Ended {
            self.position.set(0.);
        }
        if let Some(audio) = &self.audio {
            audio.play();
            if audio.phase() == AudioPhase::Failed {
                self.phase.set(VideoPhase::Failed);
                *self.error.borrow_mut() = audio.error();
                return;
            }
        }
        self.phase.set(VideoPhase::Playing);
    }

    pub fn pause(&self) {
        if self.phase.get() != VideoPhase::Playing {
            return;
        }
        if let Some(audio) = &self.audio {
            audio.pause();
        }
        self.phase.set(VideoPhase::Paused);
    }

    pub fn toggle(&self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn seek_secs(&self, seconds: f64) {
        let seconds = seconds.clamp(0., self.duration_secs());
        self.position.set(seconds);
        if let Some(audio) = &self.audio {
            audio.seek_secs(seconds);
        }
        if self.phase.get() == VideoPhase::Ended {
            self.phase.set(VideoPhase::Paused);
        }
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume.set(volume.clamp(0., 1.));
        if let Some(audio) = &self.audio {
            audio.set_volume(volume);
        }
    }

    pub fn toggle_mute(&self) {
        self.muted.set(!self.muted.get());
        if let Some(audio) = &self.audio {
            audio.toggle_mute();
        }
    }

    pub fn set_frame(&self, frame: VideoFrameImage) {
        self.position.set(frame.pts_secs);
        *self.frame.borrow_mut() = Some(frame.image);
    }

    pub fn finish(&self) {
        self.position.set(self.duration_secs());
        self.phase.set(VideoPhase::Ended);
    }

    pub fn fail(&self, error: String) {
        self.phase.set(VideoPhase::Failed);
        *self.error.borrow_mut() = Some(error);
    }

    pub fn poll_audio(&self) {
        if let Some(audio) = &self.audio {
            audio.poll();
        }
    }

    pub fn audio_session(&self) -> Option<Arc<AudioSession>> {
        self.audio.clone()
    }
}

pub const VIDEO_UNAVAILABLE: &str =
    "This browser cannot play this video. Download the original to open it in another app.";

/// Convert one decoded frame to the straight-alpha RGBA8 GPUI stores as BGRA.
fn frame_image(frame: &craft_video::frame::VideoFrame, timescale: u32) -> Option<VideoFrameImage> {
    use craft_video::frame::ColorFamily;

    let width = frame.width();
    let height = frame.height();
    if width == 0 || height == 0 || frame.bit_depth() != 8 {
        return None;
    }
    let pixels = (width as usize).checked_mul(height as usize)?;
    let mut rgba = vec![0u8; pixels.checked_mul(4)?];
    match frame.family() {
        ColorFamily::Rgb => {
            let (red, green, blue) = (frame.plane(0)?, frame.plane(1)?, frame.plane(2)?);
            let alpha = frame.alpha();
            for y in 0..height {
                let (r, g, b) = (red.row_u8(y)?, green.row_u8(y)?, blue.row_u8(y)?);
                let a = alpha.and_then(|plane| plane.row_u8(y));
                for x in 0..width as usize {
                    let out = (y as usize * width as usize + x) * 4;
                    rgba[out] = r[x];
                    rgba[out + 1] = g[x];
                    rgba[out + 2] = b[x];
                    rgba[out + 3] = a.map_or(255, |row| row[x]);
                }
            }
        }
        ColorFamily::Gray => {
            let luma = frame.plane(0)?;
            let alpha = frame.alpha();
            for y in 0..height {
                let row = luma.row_u8(y)?;
                let a = alpha.and_then(|plane| plane.row_u8(y));
                for x in 0..width as usize {
                    let value = scale_luma(row[x], frame.color.full_range);
                    let out = (y as usize * width as usize + x) * 4;
                    rgba[out..out + 3].fill(clamp_sample(value));
                    rgba[out + 3] = a.map_or(255, |row| row[x]);
                }
            }
        }
        ColorFamily::YCbCr => {
            let luma = frame.plane(0)?;
            let cb = frame.plane(1)?;
            let cr = frame.plane(2)?;
            let alpha = frame.alpha();
            let (kr, kb) = matrix_coefficients(frame.color.matrix, width, height);
            let kg = 1.0 - kr - kb;
            let shifts = frame.subsampling();
            for y in 0..height {
                let yrow = luma.row_u8(y)?;
                let cbrow = cb.row_u8(y >> shifts.y)?;
                let crrow = cr.row_u8(y >> shifts.y)?;
                let arow = alpha.and_then(|plane| plane.row_u8(y));
                for x in 0..width as usize {
                    let yy = scale_luma(yrow[x], frame.color.full_range);
                    let u = scale_chroma(cbrow[x >> shifts.x], frame.color.full_range);
                    let v = scale_chroma(crrow[x >> shifts.x], frame.color.full_range);
                    let red = yy + 2.0 * (1.0 - kr) * v;
                    let green =
                        yy - 2.0 * (1.0 - kr) * kr / kg * v - 2.0 * (1.0 - kb) * kb / kg * u;
                    let blue = yy + 2.0 * (1.0 - kb) * u;
                    let out = (y as usize * width as usize + x) * 4;
                    rgba[out] = clamp_sample(red);
                    rgba[out + 1] = clamp_sample(green);
                    rgba[out + 2] = clamp_sample(blue);
                    rgba[out + 3] = arow.map_or(255, |row| row[x]);
                }
            }
        }
    }
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let buffer = RgbaImage::from_raw(width, height, rgba)?;
    Some(VideoFrameImage {
        image: Arc::new(RenderImage::new(vec![Frame::new(buffer)])),
        width,
        height,
        pts_secs: frame.pts.map_or(0., |pts| pts.max(0) as f64) / f64::from(timescale.max(1)),
    })
}

fn scale_luma(sample: u8, full: bool) -> f32 {
    if full {
        f32::from(sample)
    } else {
        (f32::from(sample) - 16.) * 255. / 219.
    }
}

fn scale_chroma(sample: u8, full: bool) -> f32 {
    if full {
        f32::from(sample) - 128.
    } else {
        (f32::from(sample) - 128.) * 255. / 224.
    }
}

fn clamp_sample(value: f32) -> u8 {
    value.round().clamp(0., 255.) as u8
}

/// ITU-T H.273 matrix coefficients for the colours a preview decodes, defaulting
/// to Rec. 709 at HD sizes and Rec. 601 below, like the reference's browser.
fn matrix_coefficients(matrix: u8, width: u32, height: u32) -> (f32, f32) {
    match matrix {
        1 => (0.2126, 0.0722),
        4 => (0.30, 0.11),
        5 | 6 => (0.299, 0.114),
        7 => (0.212, 0.087),
        9 | 10 => (0.2627, 0.0593),
        _ if width <= 1024 && height <= 576 => (0.299, 0.114),
        _ => (0.2126, 0.0722),
    }
}

/// Chrome's media clock reads `m:ss`, growing to `h:mm:ss` past an hour.
pub fn format_media_time(seconds: f64) -> String {
    let total = seconds.max(0.).floor() as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::cell::Cell as TestCell;

    #[derive(Default)]
    struct FakeState {
        opened: TestCell<usize>,
        start: TestCell<u64>,
        paused: TestCell<bool>,
        volume: TestCell<f32>,
        position: TestCell<u64>,
        finished: TestCell<bool>,
    }

    struct FakeOut(Rc<FakeState>);

    impl AudioOut for FakeOut {
        fn open(
            &self,
            clip: AudioClip,
            start_frame: u64,
        ) -> Result<Box<dyn AudioPlayback>, String> {
            self.0.opened.set(self.0.opened.get() + 1);
            self.0.start.set(start_frame);
            self.0.position.set(start_frame);
            self.0.finished.set(false);
            let _ = clip;
            Ok(Box::new(FakePlayback(self.0.clone())))
        }
    }

    struct FakePlayback(Rc<FakeState>);

    impl AudioPlayback for FakePlayback {
        fn set_paused(&mut self, paused: bool) {
            self.0.paused.set(paused);
        }
        fn set_volume(&mut self, volume: f32) {
            self.0.volume.set(volume);
        }
        fn seek(&mut self, frame: u64) {
            self.0.position.set(frame);
            self.0.finished.set(false);
        }
        fn position_frames(&self) -> u64 {
            self.0.position.get()
        }
        fn is_finished(&self) -> bool {
            self.0.finished.get()
        }
    }

    fn clip() -> AudioClip {
        AudioClip::new(1_000, 1, vec![0.; 2_000]).expect("two seconds")
    }

    #[test]
    fn media_time_matches_the_reference_clock() {
        assert_eq!(format_media_time(0.), "0:00");
        assert_eq!(format_media_time(2.4), "0:02");
        assert_eq!(format_media_time(65.9), "1:05");
        assert_eq!(format_media_time(3725.), "1:02:05");
    }

    #[test]
    fn clip_rejects_incomplete_frames_and_reports_duration() {
        assert!(AudioClip::new(0, 1, vec![0.]).is_none());
        assert!(AudioClip::new(22_050, 2, vec![0., 0., 1.]).is_none());
        let clip = AudioClip::new(22_050, 1, vec![0.; 44_100]).expect("clip");
        assert_eq!(clip.frames(), 44_100);
        assert!((clip.duration_secs() - 2.).abs() < 1e-9);
    }

    #[test]
    fn transport_opens_once_starts_at_the_playhead_and_resumes() {
        let state = Rc::new(FakeState::default());
        let session = AudioSession::new(clip(), Rc::new(FakeOut(state.clone())));
        assert_eq!(session.phase(), AudioPhase::Ready);
        assert_eq!(session.position_secs(), 0.);

        assert!(session.play());
        assert_eq!(session.phase(), AudioPhase::Playing);
        assert_eq!(state.opened.get(), 1);
        assert_eq!(state.start.get(), 0);
        assert!(!state.paused.get());

        assert!(session.pause());
        assert_eq!(session.phase(), AudioPhase::Paused);
        assert!(state.paused.get());

        assert!(session.play());
        assert_eq!(state.opened.get(), 1, "resume reuses the open stream");
        assert!(!state.paused.get());
    }

    #[test]
    fn transport_seek_volume_and_mute_reach_the_open_stream() {
        let state = Rc::new(FakeState::default());
        let session = AudioSession::new(clip(), Rc::new(FakeOut(state.clone())));
        session.play();

        assert!(session.seek_secs(1.25));
        assert_eq!(state.position.get(), 1_250);
        assert!((session.position_secs() - 1.25).abs() < 1e-9);

        assert!(session.set_volume(0.4));
        assert!((state.volume.get() - 0.4).abs() < 1e-6);
        assert!(!session.muted());

        assert!(session.toggle_mute());
        assert_eq!(state.volume.get(), 0.);
        assert!(session.toggle_mute());
        assert!((state.volume.get() - 0.4).abs() < 1e-6);
    }

    #[test]
    fn transport_ends_at_the_last_frame_and_play_restarts_from_zero() {
        let state = Rc::new(FakeState::default());
        let session = AudioSession::new(clip(), Rc::new(FakeOut(state.clone())));
        session.play();
        session.seek_secs(5.);
        assert_eq!(state.position.get(), 2_000, "seeking clamps to the clip");
        assert_eq!(session.phase(), AudioPhase::Ended);
        assert_eq!(session.position_secs(), 2.);

        assert!(session.play());
        assert_eq!(session.phase(), AudioPhase::Playing);
        assert_eq!(state.opened.get(), 2, "restarting opens a fresh stream");
        assert_eq!(state.start.get(), 0);
    }

    #[test]
    fn transport_poll_marks_the_end_and_releases_the_stream() {
        let state = Rc::new(FakeState::default());
        let session = AudioSession::new(clip(), Rc::new(FakeOut(state.clone())));
        session.play();
        state.finished.set(true);
        assert!(session.poll());
        assert_eq!(session.phase(), AudioPhase::Ended);
        assert_eq!(session.position_secs(), 2.);
        assert!(!session.poll(), "a closed stream stops the repaint loop");
    }

    #[test]
    fn transport_reports_a_failed_output_device() {
        struct Broken;
        impl AudioOut for Broken {
            fn open(&self, _: AudioClip, _: u64) -> Result<Box<dyn AudioPlayback>, String> {
                Err("no device".into())
            }
        }
        let session = AudioSession::new(clip(), Rc::new(Broken));
        assert!(session.play());
        assert_eq!(session.phase(), AudioPhase::Failed);
        assert_eq!(session.error().as_deref(), Some("no device"));
    }

    const VIDEO_SAMPLE: &[u8] = include_bytes!("../tests/fixtures/video-sample.mp4");

    #[test]
    fn video_session_plays_pauses_seeks_and_mutes_without_a_soundtrack() {
        let clip = VideoClip::open(VIDEO_SAMPLE.to_vec(), "video-sample.mp4")
            .expect("the fixture demuxes");
        let first = VideoReader::new(clip.clone(), 0.)
            .expect("a reader")
            .next_frame()
            .expect("a frame")
            .expect("it decodes");
        assert_eq!((first.width, first.height), (320, 180));
        let session = VideoSession::new(clip, None, Some(first));
        assert!(!session.has_audio());
        assert!(!session.is_playing());
        assert_eq!(session.phase(), VideoPhase::Ready);
        assert!((session.duration_secs() - 2.).abs() < 0.05);

        session.play();
        assert!(session.is_playing());
        session.pause();
        assert_eq!(session.phase(), VideoPhase::Paused);

        session.seek_secs(1.);
        assert!((session.position_secs() - 1.).abs() < 1e-6);

        let before = session.volume();
        session.toggle_mute();
        assert!(session.muted());
        session.toggle_mute();
        assert!(!session.muted());
        assert!((session.volume() - before).abs() < 1e-6);

        session.finish();
        assert_eq!(session.phase(), VideoPhase::Ended);
        assert!((session.position_secs() - session.duration_secs()).abs() < 1e-6);
    }
}
