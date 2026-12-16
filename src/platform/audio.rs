//! Microphone capture adapter: cpal default input device -> 16 kHz mono
//! 16-bit PCM WAV with a live RMS level meter.
//!
//! `cpal::Stream` is `!Send` on some platforms, so the recorder runs on a
//! dedicated OS thread that owns the stream. The public `AudioRecorder`
//! handle itself is `Send + Sync` (atomic RMS + `mpsc` stop channel only),
//! so it can be held safely by async/Iced application state.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// Target sample rate of the written WAV files.
pub const TARGET_SAMPLE_RATE: u32 = 16_000;

/// Errors surfaced by the recording lifecycle or WAV writing.
#[derive(Debug)]
pub enum AudioError {
    /// No default input device is available on the host.
    NoInputDevice,
    /// cpal could not build the input stream (or the format is unsupported).
    StreamBuild(String),
    /// Recording cancelled before a destination was supplied (dropped).
    Cancelled,
    /// The recorder worker thread panicked.
    WorkerPanic,
    /// Writing the WAV file failed.
    Io(std::io::Error),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AudioError::NoInputDevice => write!(f, "no default audio input device"),
            AudioError::StreamBuild(message) => write!(f, "audio stream build failed: {message}"),
            AudioError::Cancelled => write!(f, "recording cancelled before stop"),
            AudioError::WorkerPanic => write!(f, "audio recorder worker panicked"),
            AudioError::Io(err) => write!(f, "audio file write failed: {err}"),
        }
    }
}

impl std::error::Error for AudioError {}

impl From<std::io::Error> for AudioError {
    fn from(err: std::io::Error) -> Self {
        AudioError::Io(err)
    }
}

/// A finished recording written to disk as a WAV file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedAudio {
    /// Absolute-or-as-given destination path of the WAV file.
    pub path: PathBuf,
    /// Recording length in milliseconds at [`TARGET_SAMPLE_RATE`].
    pub duration_ms: u64,
    /// Number of mono PCM samples written.
    pub sample_count: usize,
}

/// Active microphone recorder; start with [`AudioRecorder::start`] and
/// finish with [`AudioRecorder::stop`].
///
/// The handle is `Send + Sync`: the non-`Send` `cpal::Stream` lives on the
/// worker thread, and cross-thread communication uses atomics plus an
/// `mpsc` stop channel.
pub struct AudioRecorder {
    rms: Arc<AtomicU32>,
    stop_tx: Sender<Option<PathBuf>>,
    worker: Option<thread::JoinHandle<Result<RecordedAudio, AudioError>>>,
}

impl AudioRecorder {
    /// Open the cpal default input device and begin capturing immediately.
    pub fn start() -> Result<Self, AudioError> {
        if cpal::default_host().default_input_device().is_none() {
            return Err(AudioError::NoInputDevice);
        }
        let rms = Arc::new(AtomicU32::new(0));
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<Option<PathBuf>>();
        let worker_rms = Arc::clone(&rms);
        let worker = thread::spawn(move || run_recording(stop_rx, worker_rms));
        Ok(Self {
            rms,
            stop_tx,
            worker: Some(worker),
        })
    }

    /// Live input RMS level in `0.0..=1.0` (silence is `0.0`).
    pub fn rms_level(&self) -> f32 {
        f32::from_bits(self.rms.load(Ordering::Relaxed))
    }

    /// Stop capturing and write a 16 kHz mono 16-bit PCM WAV file to `dest`.
    pub fn stop(mut self, dest: PathBuf) -> Result<RecordedAudio, AudioError> {
        let _ = self.stop_tx.send(Some(dest));
        let Some(worker) = self.worker.take() else {
            return Err(AudioError::Cancelled);
        };
        match worker.join() {
            Ok(result) => result,
            Err(_panic) => Err(AudioError::WorkerPanic),
        }
    }
}

/// Worker thread body: build the input stream, capture until the stop
/// signal carries a destination, then resample and write the WAV file.
fn run_recording(
    stop_rx: Receiver<Option<PathBuf>>,
    rms: Arc<AtomicU32>,
) -> Result<RecordedAudio, AudioError> {
    let host = cpal::default_host();
    let Some(device) = host.default_input_device() else {
        return Err(AudioError::NoInputDevice);
    };
    let config = device
        .default_input_config()
        .map_err(|_| AudioError::NoInputDevice)?;
    let channels = config.channels() as usize;
    let source_rate = config.sample_rate().0;
    let stream_config = config.config();
    let buffer: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let err_fn = |_err: cpal::StreamError| {};

    let build = |sample_format: cpal::SampleFormat| -> Result<cpal::Stream, AudioError> {
        match sample_format {
            cpal::SampleFormat::F32 => device
                .build_input_stream(
                    &stream_config,
                    input_callback(Arc::clone(&buffer), Arc::clone(&rms), channels, |s: f32| s),
                    err_fn,
                    None,
                )
                .map_err(|err| AudioError::StreamBuild(err.to_string())),
            cpal::SampleFormat::I16 => device
                .build_input_stream(
                    &stream_config,
                    input_callback(Arc::clone(&buffer), Arc::clone(&rms), channels, |s: i16| {
                        s as f32 / 32_768.0
                    }),
                    err_fn,
                    None,
                )
                .map_err(|err| AudioError::StreamBuild(err.to_string())),
            cpal::SampleFormat::U16 => device
                .build_input_stream(
                    &stream_config,
                    input_callback(Arc::clone(&buffer), Arc::clone(&rms), channels, |s: u16| {
                        (s as f32 - 32_768.0) / 32_768.0
                    }),
                    err_fn,
                    None,
                )
                .map_err(|err| AudioError::StreamBuild(err.to_string())),
            other => Err(AudioError::StreamBuild(format!(
                "unsupported input sample format {other:?}"
            ))),
        }
    };

    let stream = build(config.sample_format())?;
    let Ok(Some(dest)) = stop_rx.recv() else {
        drop(stream);
        return Err(AudioError::Cancelled);
    };
    // Dropping the stream on the owning thread stops capture; the callback
    // thread may still push a final chunk, which is included below.
    drop(stream);

    let mono = {
        let mut guard = buffer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::take(&mut *guard)
    };
    let resampled = resample_linear(&mono, source_rate, TARGET_SAMPLE_RATE);
    let pcm: Vec<i16> = resampled
        .iter()
        .map(|&sample| clamp_to_i16(sample))
        .collect();
    write_wav(&dest, &pcm)?;
    Ok(RecordedAudio {
        path: dest,
        duration_ms: (pcm.len() as u64 * 1_000) / TARGET_SAMPLE_RATE as u64,
        sample_count: pcm.len(),
    })
}

/// Build the cpal data callback: convert to f32, downmix to mono, update
/// the live RMS atomics, and append to the shared sample buffer.
fn input_callback<T: Copy + 'static>(
    buffer: Arc<Mutex<Vec<f32>>>,
    rms: Arc<AtomicU32>,
    channels: usize,
    to_f32: fn(T) -> f32,
) -> impl FnMut(&[T], &cpal::InputCallbackInfo) + Send + 'static {
    move |data: &[T], _info| {
        if data.is_empty() {
            return;
        }
        let converted: Vec<f32> = data.iter().map(|sample| to_f32(*sample)).collect();
        let mono = downmix_to_mono(&converted, channels);
        rms.store(
            frame_rms(&mono).clamp(0.0, 1.0).to_bits(),
            Ordering::Relaxed,
        );
        // A poisoned lock only means another capture thread panicked; the
        // samples already in the buffer are still valid, so keep recording
        // instead of tearing down the callback.
        let mut guard = buffer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.extend_from_slice(&mono);
    }
}

/// Downmix interleaved multi-channel f32 samples to mono by averaging each
/// frame. `channels <= 1` passes the samples through unchanged.
pub fn downmix_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

/// Linear-interpolation resample of mono samples from `from_hz` to
/// `to_hz`.
pub fn resample_linear(input: &[f32], from_hz: u32, to_hz: u32) -> Vec<f32> {
    if input.is_empty() || from_hz == 0 || to_hz == 0 {
        return Vec::new();
    }
    if from_hz == to_hz {
        return input.to_vec();
    }
    let step = from_hz as f64 / to_hz as f64;
    let out_len = (input.len() as f64 * to_hz as f64 / from_hz as f64).round() as usize;
    let mut out = Vec::with_capacity(out_len);
    for index in 0..out_len {
        let src = index as f64 * step;
        let lower = src.floor() as usize;
        if lower + 1 < input.len() {
            let frac = (src - lower as f64) as f32;
            out.push(input[lower] * (1.0 - frac) + input[lower + 1] * frac);
        } else {
            out.push(input[input.len() - 1]);
        }
    }
    out
}

/// Root-mean-square loudness of a chunk of mono samples (`0.0` when empty).
fn frame_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|sample| sample * sample).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

/// Map an `f32` sample in `-1.0..=1.0` to a clamped 16-bit PCM sample.
fn clamp_to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32_767.0) as i16
}

/// Write a standard RIFF/WAVE file: 44-byte header + little-endian 16-bit
/// PCM samples at [`TARGET_SAMPLE_RATE`], mono.
pub fn write_wav(path: &Path, samples: &[i16]) -> Result<(), AudioError> {
    let data_len = samples.len() * 2;
    let mut out: Vec<u8> = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&TARGET_SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(TARGET_SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, out)?;
    Ok(())
}

/// A decoded WAV file: interleaved 16-bit PCM samples plus format info.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavPcm16 {
    /// Interleaved sample data (one `i16` per channel frame).
    pub samples: Vec<i16>,
    /// Channel count (1 or 2 — the player downmixes stereo to mono).
    pub channels: u16,
    /// Sample rate in Hz.
    pub sample_rate: u32,
}

impl WavPcm16 {
    /// Mono frame count (`samples.len() / channels`).
    pub fn frame_count(&self) -> u64 {
        (self.samples.len() / self.channels.max(1) as usize) as u64
    }

    /// Playback length in milliseconds (0 for a zero sample rate).
    pub fn duration_ms(&self) -> u64 {
        duration_ms(self.frame_count(), self.sample_rate)
    }

    /// Downmixed mono frames in `-1.0..=1.0`, ready for resampling.
    pub fn to_mono_f32(&self) -> Vec<f32> {
        let floats: Vec<f32> = self
            .samples
            .iter()
            .map(|sample| *sample as f32 / 32_768.0)
            .collect();
        downmix_to_mono(&floats, self.channels as usize)
    }
}

/// Milliseconds elapsed after `frame_count` frames at `sample_rate` Hz.
pub fn duration_ms(frame_count: u64, sample_rate: u32) -> u64 {
    if sample_rate == 0 {
        0
    } else {
        frame_count * 1_000 / sample_rate as u64
    }
}

/// Frame index for a scrub `fraction`, clamped into `0.0..=1.0` and
/// `0..=total_frames`; a non-finite fraction restarts at the top.
pub fn frame_for_fraction(fraction: f32, total_frames: u64) -> u64 {
    if !fraction.is_finite() {
        return 0;
    }
    (fraction.clamp(0.0, 1.0) as f64 * total_frames as f64) as u64
}

/// Scrub fraction (`0.0..=1.0`) for a frame cursor; `0.0` when empty.
pub fn fraction_for_frame(frame: u64, total_frames: u64) -> f32 {
    if total_frames == 0 {
        0.0
    } else {
        frame.min(total_frames) as f32 / total_frames as f32
    }
}

/// Advance a playback cursor by `consumed_frames`, clamping at `total_frames`;
/// the `bool` reports EOF so the callback can auto-pause.
pub fn advance_cursor(cursor: u64, consumed_frames: usize, total_frames: u64) -> (u64, bool) {
    let next = cursor.saturating_add(consumed_frames as u64);
    if next >= total_frames {
        (total_frames, true)
    } else {
        (next, false)
    }
}

/// Parse a 16-bit PCM WAV file (mono or stereo) without touching a device.
pub fn read_wav_pcm16(path: &Path) -> Result<WavPcm16, String> {
    let bytes = std::fs::read(path).map_err(|err| format!("audio file read failed: {err}"))?;
    parse_wav_pcm16(&bytes)
}

/// Pure RIFF/WAVE parser: walks `fmt ` and `data` chunks, skips unknown
/// chunks, and rejects anything that is not 16-bit PCM.
pub fn parse_wav_pcm16(bytes: &[u8]) -> Result<WavPcm16, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".to_owned());
    }
    let mut format = None;
    let mut channels = None;
    let mut sample_rate = None;
    let mut bits = None;
    let mut data: Option<&[u8]> = None;
    let mut cursor = 12usize;
    while cursor + 8 <= bytes.len() {
        let id = &bytes[cursor..cursor + 4];
        let size = u32::from_le_bytes([
            bytes[cursor + 4],
            bytes[cursor + 5],
            bytes[cursor + 6],
            bytes[cursor + 7],
        ]) as usize;
        let body_start = cursor + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        let body = &bytes[body_start..body_end];
        match id {
            b"fmt " => {
                if body.len() < 16 {
                    return Err("fmt chunk too short".to_owned());
                }
                format = Some(u16::from_le_bytes([body[0], body[1]]));
                channels = Some(u16::from_le_bytes([body[2], body[3]]));
                sample_rate = Some(u32::from_le_bytes([body[4], body[5], body[6], body[7]]));
                bits = Some(u16::from_le_bytes([body[14], body[15]]));
            }
            b"data" => {
                data = Some(body);
                break;
            }
            _ => {}
        }
        // Chunks are padded to even sizes; skip the pad byte too.
        cursor = body_start + size + (size % 2);
    }
    let (Some(format), Some(channels), Some(sample_rate), Some(bits)) =
        (format, channels, sample_rate, bits)
    else {
        return Err("missing fmt chunk".to_owned());
    };
    if format != 1 {
        return Err(format!(
            "only 16-bit PCM WAV playback is supported (found format {format})"
        ));
    }
    if bits != 16 {
        return Err(format!(
            "only 16-bit PCM WAV playback is supported (found {bits}-bit audio)"
        ));
    }
    if channels == 0 || channels > 2 {
        return Err(format!("unsupported channel count {channels}"));
    }
    let data = data.ok_or("missing data chunk".to_owned())?;
    let usable = data.len() - (data.len() % 2);
    let samples = data[..usable]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    Ok(WavPcm16 {
        samples,
        channels,
        sample_rate,
    })
}

/// Live snapshot of the inline voice-memo player, polled every UI frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioPlaybackTelemetry {
    /// WAV file currently loaded.
    pub path: String,
    /// `true` while samples are flowing to the output device.
    pub playing: bool,
    /// Elapsed playback position in milliseconds.
    pub position_ms: u64,
    /// Total memo length in milliseconds.
    pub duration_ms: u64,
}

impl AudioPlaybackTelemetry {
    /// Scrub fraction (`0.0..=1.0`) of the current position.
    pub fn position_fraction(&self) -> f32 {
        fraction_for_frame(self.position_ms, self.duration_ms)
    }
}

/// Atomic playback bookkeeping shared between the handle and the stream
/// callback (`cpal::Stream` is `!Send` on some platforms, so it lives only
/// on the worker thread while the handle stays `Send + Sync`).
#[derive(Debug)]
struct PlaybackShared {
    playing: AtomicBool,
    stopped: AtomicBool,
    failed: AtomicBool,
    cursor_frames: AtomicU64,
    total_frames: AtomicU64,
    sample_rate: AtomicU32,
}

/// Inline WAV player bound to the cpal default output device.
///
/// The decoded mono samples live on a dedicated worker thread that owns the
/// output stream; all state crosses to the handle through atomics only, so
/// the public type is `Send + Sync` and unit tests never open a device.
#[derive(Debug)]
pub struct AudioPlayerHandle {
    path: String,
    duration_ms: u64,
    shared: Arc<PlaybackShared>,
    /// `JoinHandle` is `Send` but not `Sync`; parking it behind a mutex
    /// keeps the public handle `Send + Sync` while still letting
    /// [`Self::stop`] join deterministically before the device releases.
    worker: Arc<std::sync::Mutex<Option<thread::JoinHandle<()>>>>,
}

impl AudioPlayerHandle {
    /// Decode `path` (16-bit PCM WAV, mono or stereo) and spin up the
    /// playback worker. Errors are honest strings (`no output device`,
    /// parse failures); nothing plays until [`Self::play_or_resume`].
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let wav = read_wav_pcm16(&path)?;
        if wav.samples.is_empty() {
            return Err("audio file contains no samples".to_owned());
        }
        let total_frames = wav.frame_count();
        let duration_ms = duration_ms(total_frames, wav.sample_rate);
        let shared = Arc::new(PlaybackShared {
            playing: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            cursor_frames: AtomicU64::new(0),
            total_frames: AtomicU64::new(total_frames),
            sample_rate: AtomicU32::new(wav.sample_rate),
        });
        let mono = wav.to_mono_f32();
        let worker_shared = Arc::clone(&shared);
        let worker = thread::spawn(move || run_playback(worker_shared, mono));
        Ok(Self {
            path: path.to_string_lossy().into_owned(),
            duration_ms,
            shared,
            worker: Arc::new(std::sync::Mutex::new(Some(worker))),
        })
    }

    /// Start (or resume) output; resuming past the end restarts from zero.
    pub fn play_or_resume(&self) {
        if self.shared.failed.load(Ordering::Relaxed) {
            return;
        }
        let total = self.shared.total_frames.load(Ordering::Relaxed);
        if self.shared.cursor_frames.load(Ordering::Relaxed) >= total {
            self.shared.cursor_frames.store(0, Ordering::Relaxed);
        }
        self.shared.playing.store(true, Ordering::Relaxed);
    }

    /// Halt output at the current cursor (silence fills the stream).
    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::Relaxed);
    }

    /// Total memo length in milliseconds (decoded at open time).
    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    /// Move the cursor to a scrub `fraction` of the memo.
    pub fn seek_fraction(&self, fraction: f32) {
        let total = self.shared.total_frames.load(Ordering::Relaxed);
        let frame = frame_for_fraction(fraction, total);
        self.shared.cursor_frames.store(frame, Ordering::Relaxed);
    }

    /// Stop output and shut the worker down, releasing the device.
    pub fn stop(&self) {
        self.shared.stopped.store(true, Ordering::Relaxed);
        self.shared.playing.store(false, Ordering::Relaxed);
        if let Ok(mut slot) = self.worker.lock()
            && let Some(worker) = slot.take()
        {
            let _ = worker.join();
        }
    }

    /// `None` once the output device is gone (or could not be opened), so
    /// the UI drops its frame subscription instead of spinning on stale
    /// values.
    pub fn telemetry(&self) -> Option<AudioPlaybackTelemetry> {
        if self.shared.failed.load(Ordering::Relaxed) {
            return None;
        }
        let rate = self.shared.sample_rate.load(Ordering::Relaxed);
        let cursor = self.shared.cursor_frames.load(Ordering::Relaxed);
        Some(AudioPlaybackTelemetry {
            path: self.path.clone(),
            playing: self.shared.playing.load(Ordering::Relaxed),
            position_ms: duration_ms(cursor, rate),
            duration_ms: self.duration_ms,
        })
    }
}

impl Drop for AudioPlayerHandle {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Relaxed);
        self.shared.playing.store(false, Ordering::Relaxed);
    }
}

/// Worker thread body: open the default output device at its native config,
/// feed the decoded mono frames (resampled to the device rate) until the
/// stop flag fires, then drop the stream to release the device.
fn run_playback(shared: Arc<PlaybackShared>, mono: Vec<f32>) {
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        shared.failed.store(true, Ordering::Relaxed);
        return;
    };
    let Ok(config) = device.default_output_config() else {
        shared.failed.store(true, Ordering::Relaxed);
        return;
    };
    let channels = config.channels().max(1) as usize;
    let device_rate = config.sample_rate().0;
    let source_rate = shared.sample_rate.load(Ordering::Relaxed).max(1);
    let frames = if device_rate == source_rate {
        mono
    } else {
        resample_linear(&mono, source_rate, device_rate)
    };
    shared.sample_rate.store(device_rate, Ordering::Relaxed);
    shared
        .total_frames
        .store(frames.len() as u64, Ordering::Relaxed);
    shared.cursor_frames.store(0, Ordering::Relaxed);
    let frames = Arc::new(frames);
    let stream_config = config.config();
    // Output errors only mean the device vanished mid-take; the telemetry
    // `failed` flag lets the UI drop the player instead of retrying.
    let err_fn = |_err: cpal::StreamError| {};
    let build = |sample_format| -> Result<cpal::Stream, String> {
        match sample_format {
            cpal::SampleFormat::F32 => device
                .build_output_stream(
                    &stream_config,
                    output_callback(
                        Arc::clone(&shared),
                        Arc::clone(&frames),
                        channels,
                        |sample: f32| sample.clamp(-1.0, 1.0),
                    ),
                    err_fn,
                    None,
                )
                .map_err(|err| err.to_string()),
            cpal::SampleFormat::I16 => device
                .build_output_stream(
                    &stream_config,
                    output_callback(
                        Arc::clone(&shared),
                        Arc::clone(&frames),
                        channels,
                        clamp_to_i16,
                    ),
                    err_fn,
                    None,
                )
                .map_err(|err| err.to_string()),
            cpal::SampleFormat::U16 => device
                .build_output_stream(
                    &stream_config,
                    output_callback(
                        Arc::clone(&shared),
                        Arc::clone(&frames),
                        channels,
                        |sample: f32| (clamp_to_i16(sample) as i32 + 32_768) as u16,
                    ),
                    err_fn,
                    None,
                )
                .map_err(|err| err.to_string()),
            other => Err(format!("unsupported output sample format {other:?}")),
        }
    };

    let Ok(stream) = build(config.sample_format()) else {
        shared.failed.store(true, Ordering::Relaxed);
        return;
    };
    if stream.play().is_err() {
        shared.failed.store(true, Ordering::Relaxed);
        return;
    }
    while !shared.stopped.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(20));
    }
    let _ = stream.pause();
    drop(stream);
    shared.playing.store(false, Ordering::Relaxed);
}

/// Output callback: writes `frames` from the shared cursor into the
/// interleaved device buffer (replicating the mono frame across channels),
/// fills silence while paused, and auto-pauses the moment the cursor hits
/// the end of the memo.
fn output_callback<T>(
    shared: Arc<PlaybackShared>,
    frames: Arc<Vec<f32>>,
    channels: usize,
    convert: fn(f32) -> T,
) -> impl FnMut(&mut [T], &cpal::OutputCallbackInfo) + Send
where
    T: cpal::SizedSample + Copy + Send,
{
    let channels = channels.max(1);
    let silence = convert(0.0);
    move |data: &mut [T], _info| {
        let step = data.len() / channels;
        let total = shared.total_frames.load(Ordering::Relaxed);
        if !shared.playing.load(Ordering::Relaxed) || total == 0 {
            for sample in data.iter_mut() {
                *sample = silence;
            }
            return;
        }
        let cursor = shared.cursor_frames.load(Ordering::Relaxed);
        let (end, at_end) = advance_cursor(cursor, step, total);
        let playable = (end - cursor) as usize;
        for (frame_index, chunk) in data.chunks_mut(channels).enumerate() {
            let value = if frame_index < playable {
                convert(frames[(cursor + frame_index as u64) as usize])
            } else {
                silence
            };
            for sample in chunk.iter_mut() {
                *sample = value;
            }
        }
        shared.cursor_frames.store(end, Ordering::Relaxed);
        if at_end {
            shared.playing.store(false, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AudioPlaybackTelemetry, AudioPlayerHandle, AudioRecorder, TARGET_SAMPLE_RATE,
        advance_cursor, downmix_to_mono, duration_ms, fraction_for_frame, frame_for_fraction,
        frame_rms, parse_wav_pcm16, read_wav_pcm16, resample_linear, write_wav,
    };

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn recorder_handle_is_send_and_sync() {
        assert_send_sync::<AudioRecorder>();
    }

    #[test]
    fn downmix_averages_stereo_frames() {
        let stereo = [1.0, -1.0, 0.5, 0.25, 0.0, 0.0];
        assert_eq!(downmix_to_mono(&stereo, 2), vec![0.0, 0.375, 0.0]);
        assert_eq!(downmix_to_mono(&[0.5, 0.5], 1), vec![0.5, 0.5]);
    }

    #[test]
    fn resample_halves_a_32k_ramp_to_16k_on_sample_points() {
        let ramp = [0.0, 1.0, 2.0, 3.0];
        assert_eq!(resample_linear(&ramp, 32_000, 16_000), vec![0.0, 2.0]);
        assert_eq!(
            resample_linear(&ramp, 16_000, 16_000),
            vec![0.0, 1.0, 2.0, 3.0]
        );
        assert!(resample_linear(&[], 48_000, 16_000).is_empty());
    }

    #[test]
    fn resample_upsample_interpolates_midpoints() {
        let out = resample_linear(&[0.0, 1.0], 16_000, 32_000);
        assert_eq!(out.len(), 4);
        assert!((out[0] - 0.0).abs() < 1e-6);
        assert!((out[1] - 0.5).abs() < 1e-6);
        assert!((out[2] - 1.0).abs() < 1e-6);
        assert!((out[3] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn frame_rms_is_normalised_loudness() {
        assert_eq!(frame_rms(&[1.0, 1.0, -1.0]), 1.0);
        assert_eq!(frame_rms(&[0.0]), 0.0);
        assert_eq!(frame_rms(&[]), 0.0);
        assert!((frame_rms(&[1.0, -1.0]) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn wav_framing_is_standard_16k_mono_pcm16() {
        let path =
            std::env::temp_dir().join(format!("essencia-wav-test-{}.wav", std::process::id()));
        let samples: Vec<i16> = vec![0, i16::MIN, i16::MAX, 1_234];
        write_wav(&path, &samples).expect("write wav");
        let bytes = std::fs::read(&path).expect("read wav");
        assert_eq!(bytes.len(), 44 + samples.len() * 2);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 36 + 8);
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 16);
        assert_eq!(u16::from_le_bytes(bytes[20..22].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 1);
        assert_eq!(
            u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            TARGET_SAMPLE_RATE
        );
        assert_eq!(
            u32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            TARGET_SAMPLE_RATE * 2
        );
        assert_eq!(u16::from_le_bytes(bytes[32..34].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 16);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 8);
        for (index, sample) in samples.iter().enumerate() {
            let got = i16::from_le_bytes(bytes[44 + index * 2..46 + index * 2].try_into().unwrap());
            assert_eq!(got, *sample, "PCM sample {index} round-trip");
        }
        let _ = std::fs::remove_file(&path);
    }

    fn synthetic_wav(
        channels: u16,
        sample_rate: u32,
        samples: &[i16],
        extra_chunk: bool,
    ) -> Vec<u8> {
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        let byte_rate = sample_rate * channels as u32 * 2;
        bytes.extend_from_slice(&byte_rate.to_le_bytes());
        bytes.extend_from_slice(&(channels * 2).to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        if extra_chunk {
            // Odd-sized chunk (3 bytes + 1 pad byte): the parser must skip the pad byte too.
            bytes.extend_from_slice(b"LIST");
            bytes.extend_from_slice(&3u32.to_le_bytes());
            bytes.extend_from_slice(b"abc\0");
        }
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&((samples.len() * 2) as u32).to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn read_wav_pcm16_round_trips_recorder_output() {
        let path =
            std::env::temp_dir().join(format!("essencia-read-test-{}.wav", std::process::id()));
        let samples: Vec<i16> = vec![0, i16::MIN, i16::MAX, -1_234];
        write_wav(&path, &samples).expect("write wav");
        let wav = read_wav_pcm16(&path).expect("parse recorder wav");
        assert_eq!(wav.samples, samples);
        assert_eq!(wav.channels, 1);
        assert_eq!(wav.sample_rate, TARGET_SAMPLE_RATE);
        assert_eq!(wav.frame_count(), 4);
        assert_eq!(wav.duration_ms(), duration_ms(4, TARGET_SAMPLE_RATE));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn parse_accepts_stereo_and_downmixes_to_mono() {
        // Interleaved stereo: left ramps, right is silent.
        let bytes = synthetic_wav(2, 8, &[16_384, 0, -16_384, 0], false);
        let wav = parse_wav_pcm16(&bytes).expect("stereo wav");
        assert_eq!(wav.channels, 2);
        assert_eq!(wav.frame_count(), 2);
        assert_eq!(wav.duration_ms(), 250);
        let mono = wav.to_mono_f32();
        assert_eq!(mono.len(), 2);
        assert!((mono[0] - 0.25).abs() < 1e-3);
        assert!((mono[1] + 0.25).abs() < 1e-3);
    }

    #[test]
    fn parse_skips_unknown_chunks_including_odd_padding() {
        let bytes = synthetic_wav(1, 16_000, &[7, 8, 9], true);
        let wav = parse_wav_pcm16(&bytes).expect("wav with LIST chunk");
        assert_eq!(wav.samples, vec![7, 8, 9]);
        assert_eq!(wav.sample_rate, 16_000);
    }

    #[test]
    fn parse_rejects_bad_magic_non_pcm_and_truncated_files() {
        assert!(parse_wav_pcm16(b"not a wav file at all").is_err());
        let mut float_wav = synthetic_wav(1, 16_000, &[1], false);
        float_wav[20] = 3; // IEEE float format instead of PCM
        assert!(parse_wav_pcm16(&float_wav).is_err());
        assert!(parse_wav_pcm16(&float_wav[..30]).is_err());
        // A truncated data chunk drops the dangling odd byte, keeping the
        // complete samples only.
        let odd = synthetic_wav(1, 16_000, &[7, 8, 9], false);
        let truncated = &odd[..odd.len() - 1];
        let wav = parse_wav_pcm16(truncated).expect("data chunk with odd tail");
        assert_eq!(wav.samples, vec![7, 8]);
    }

    #[test]
    fn cursor_and_scrub_math_is_pure_and_clamped() {
        assert_eq!(advance_cursor(10, 4, 100), (14, false));
        assert_eq!(advance_cursor(98, 4, 100), (100, true));
        assert_eq!(advance_cursor(100, 4, 100), (100, true));
        assert_eq!(frame_for_fraction(0.5, 1_000), 500);
        assert_eq!(frame_for_fraction(1.5, 1_000), 1_000);
        assert_eq!(frame_for_fraction(-0.5, 1_000), 0);
        assert_eq!(frame_for_fraction(f32::NAN, 1_000), 0);
        assert_eq!(fraction_for_frame(500, 1_000), 0.5);
        assert_eq!(fraction_for_frame(9_999, 1_000), 1.0);
        assert_eq!(fraction_for_frame(5, 0), 0.0);
        assert_eq!(duration_ms(16_000, 16_000), 1_000);
        assert_eq!(duration_ms(8_000, 16_000), 500);
        assert_eq!(duration_ms(100, 0), 0);
    }

    #[test]
    fn telemetry_reports_scrub_fraction_from_millisecond_fields() {
        let telemetry = AudioPlaybackTelemetry {
            path: "/tmp/memo.wav".to_owned(),
            playing: true,
            position_ms: 3_000,
            duration_ms: 12_000,
        };
        assert!((telemetry.position_fraction() - 0.25).abs() < 1e-6);
    }

    #[test]
    fn player_handle_is_send_and_sync_without_touching_devices() {
        assert_send_sync::<AudioPlayerHandle>();
    }
}
