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
use std::sync::mpsc::{Receiver, Sender, SyncSender};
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

impl Clone for AudioError {
    fn clone(&self) -> Self {
        match self {
            Self::NoInputDevice => Self::NoInputDevice,
            Self::StreamBuild(message) => Self::StreamBuild(message.clone()),
            Self::Cancelled => Self::Cancelled,
            Self::WorkerPanic => Self::WorkerPanic,
            // `std::io::Error` is not `Clone`; the startup handshake only
            // ever carries `StreamBuild`, so an IO variant clones as a
            // faithful-message stand-in.
            Self::Io(err) => Self::Io(std::io::Error::other(err.to_string())),
        }
    }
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
        let rms = Arc::new(AtomicU32::new(0));
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<Option<PathBuf>>();
        // Bounded startup handshake (mirrors `StreamingAudioRecorder::start`):
        // the worker probes the device exactly once and every pre-play failure
        // — probe, stream build, play — returns the real error here instead of
        // collapsing into `NoInputDevice` or recording silence forever.
        // Capacity 1 means the send never blocks; a dropped sender (worker
        // panic before the send) reads as `WorkerPanic`.
        let (startup_tx, startup_rx) = std::sync::mpsc::sync_channel::<Result<(), AudioError>>(1);
        let worker_rms = Arc::clone(&rms);
        let worker = thread::spawn(move || run_recording(stop_rx, worker_rms, startup_tx));
        match startup_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(err)) => return Err(err),
            Err(_sender_dropped) => return Err(AudioError::WorkerPanic),
        }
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

/// Input-device preference order: the host default first, then devices whose
/// name mentions PipeWire or Pulse, then everything else — deduped by name.
/// Shared by both recording workers so PipeWire/ALSA hosts without a usable
/// "default" still record instead of failing with `NoInputDevice`.
fn input_device_preferences() -> Vec<cpal::Device> {
    let host = cpal::default_host();
    let mut devices: Vec<cpal::Device> = Vec::new();
    let mut seen_names: Vec<String> = Vec::new();
    if let Some(default) = host.default_input_device() {
        if let Ok(name) = default.name() {
            seen_names.push(name.to_lowercase());
        }
        devices.push(default);
    }
    match host.input_devices() {
        Ok(all) => {
            let mut preferred = Vec::new();
            let mut remaining = Vec::new();
            for device in all {
                let name = device.name().unwrap_or_default().to_lowercase();
                if !name.is_empty() && seen_names.contains(&name) {
                    continue;
                }
                if !name.is_empty() {
                    seen_names.push(name.clone());
                }
                if name.contains("pipewire") || name.contains("pulse") {
                    preferred.push(device);
                } else {
                    remaining.push(device);
                }
            }
            devices.extend(preferred);
            devices.extend(remaining);
        }
        Err(err) => {
            tracing::warn!(%err, "input device enumeration failed; default device only");
        }
    }
    devices
}

/// Pick the best supported input config from a device's range list: F32 →
/// I16 → I32 first, mono/stereo only, and within a format the sample rate
/// closest to 48 kHz or 16 kHz (clamped into the range). Pure over the
/// iterator — no device I/O beyond the caller's enumeration.
fn pick_supported_input_config(
    ranges: impl Iterator<Item = cpal::SupportedStreamConfigRange>,
) -> Option<cpal::SupportedStreamConfig> {
    let mut best: Option<(u8, i64, cpal::SupportedStreamConfig)> = None;
    for range in ranges {
        let rank = match range.sample_format() {
            cpal::SampleFormat::F32 => 0u8,
            cpal::SampleFormat::I16 => 1,
            cpal::SampleFormat::I32 => 2,
            _ => continue,
        };
        let channels = range.channels();
        if channels != 1 && channels != 2 {
            continue;
        }
        let min = range.min_sample_rate().0;
        let max = range.max_sample_rate().0;
        if max < min {
            continue;
        }
        let rate_48 = 48_000u32.clamp(min, max);
        let rate_16 = 16_000u32.clamp(min, max);
        let dist_48 = (rate_48 as i64 - 48_000).abs();
        let dist_16 = (rate_16 as i64 - 16_000).abs();
        let (rate, distance) = if dist_48 <= dist_16 {
            (rate_48, dist_48)
        } else {
            (rate_16, dist_16)
        };
        let candidate = (
            rank,
            distance,
            range.with_sample_rate(cpal::SampleRate(rate)),
        );
        let better = best.as_ref().is_none_or(|(best_rank, best_distance, _)| {
            (candidate.0, candidate.1) < (*best_rank, *best_distance)
        });
        if better {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, config)| config)
}

/// Choose a working input device + stream config for capture: host default
/// first, then PipeWire/Pulse devices, then everything else deduped by name.
/// Each device tries `default_input_config()`; on failure its supported
/// configs go through [`pick_supported_input_config`]. The real cpal error
/// rides along in `AudioError::StreamBuild` so the startup toast shows what
/// actually failed; the chosen device/config is logged at info.
fn select_input_device_and_config()
-> Result<(cpal::Device, cpal::SupportedStreamConfig), AudioError> {
    let mut last_error: Option<AudioError> = None;
    for device in input_device_preferences() {
        let name = device.name().unwrap_or_else(|_| "unknown".to_owned());
        match device.default_input_config() {
            Ok(config) => {
                tracing::info!(
                    device = %name,
                    channels = config.channels(),
                    rate = config.sample_rate().0,
                    format = ?config.sample_format(),
                    "input device selected"
                );
                return Ok((device, config));
            }
            Err(err) => {
                tracing::warn!(
                    device = %name,
                    %err,
                    "default input config failed; probing supported configs"
                );
                match device.supported_input_configs() {
                    Ok(ranges) => {
                        if let Some(config) = pick_supported_input_config(ranges) {
                            tracing::info!(
                                device = %name,
                                channels = config.channels(),
                                rate = config.sample_rate().0,
                                format = ?config.sample_format(),
                                "input device selected via supported configs"
                            );
                            return Ok((device, config));
                        }
                    }
                    Err(configs_err) => {
                        tracing::warn!(
                            device = %name,
                            %configs_err,
                            "supported input configs enumeration failed"
                        );
                    }
                }
                last_error = Some(AudioError::StreamBuild(format!("{name}: {err}")));
            }
        }
    }
    tracing::warn!("no usable input device config");
    Err(last_error.unwrap_or(AudioError::NoInputDevice))
}

/// Normalize one device sample of each supported input format to f32
/// `-1.0..=1.0` (shared by both recording workers' `build` arms).
fn normalize_f32(sample: f32) -> f32 {
    sample
}
fn normalize_f64(sample: f64) -> f32 {
    sample as f32
}
fn normalize_i16(sample: i16) -> f32 {
    sample as f32 / 32_768.0
}
fn normalize_i32(sample: i32) -> f32 {
    sample as f32 / 2_147_483_648.0
}
fn normalize_u16(sample: u16) -> f32 {
    (sample as f32 - 32_768.0) / 32_768.0
}
fn normalize_u32(sample: u32) -> f32 {
    (sample as f32 - 2_147_483_648.0) / 2_147_483_648.0
}
fn normalize_i8(sample: i8) -> f32 {
    sample as f32 / 128.0
}
fn normalize_u8(sample: u8) -> f32 {
    (sample as f32 - 128.0) / 128.0
}

/// Worker thread body: build the input stream, capture until the stop
/// signal carries a destination, then resample and write the WAV file.
fn run_recording(
    stop_rx: Receiver<Option<PathBuf>>,
    rms: Arc<AtomicU32>,
    startup_tx: SyncSender<Result<(), AudioError>>,
) -> Result<RecordedAudio, AudioError> {
    let buffer: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    // Startup handshake (mirrors `run_streaming_recording`): the device is
    // probed exactly once inside the closure below, and every pre-play
    // failure — probe, stream build, play — sends the real error over the
    // bounded channel so `start` surfaces it instead of a thread recording
    // silence forever. A dropped sender (worker panic before the send) reads
    // as `WorkerPanic`; `Ok` lands once the stream is actually playing.
    let started = (|| -> Result<(cpal::Stream, u32), AudioError> {
        let (device, config) = select_input_device_and_config()?;
        let channels = config.channels() as usize;
        let source_rate = config.sample_rate().0;
        let stream_config = config.config();
        let err_fn = |_err: cpal::StreamError| {};

        let build = |sample_format: cpal::SampleFormat| -> Result<cpal::Stream, AudioError> {
            let stream = match sample_format {
                cpal::SampleFormat::F32 => device.build_input_stream(
                    &stream_config,
                    input_callback(
                        Arc::clone(&buffer),
                        Arc::clone(&rms),
                        channels,
                        normalize_f32,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::F64 => device.build_input_stream(
                    &stream_config,
                    input_callback(
                        Arc::clone(&buffer),
                        Arc::clone(&rms),
                        channels,
                        normalize_f64,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::I16 => device.build_input_stream(
                    &stream_config,
                    input_callback(
                        Arc::clone(&buffer),
                        Arc::clone(&rms),
                        channels,
                        normalize_i16,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::I32 => device.build_input_stream(
                    &stream_config,
                    input_callback(
                        Arc::clone(&buffer),
                        Arc::clone(&rms),
                        channels,
                        normalize_i32,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::U16 => device.build_input_stream(
                    &stream_config,
                    input_callback(
                        Arc::clone(&buffer),
                        Arc::clone(&rms),
                        channels,
                        normalize_u16,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::U32 => device.build_input_stream(
                    &stream_config,
                    input_callback(
                        Arc::clone(&buffer),
                        Arc::clone(&rms),
                        channels,
                        normalize_u32,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::I8 => device.build_input_stream(
                    &stream_config,
                    input_callback(
                        Arc::clone(&buffer),
                        Arc::clone(&rms),
                        channels,
                        normalize_i8,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::U8 => device.build_input_stream(
                    &stream_config,
                    input_callback(
                        Arc::clone(&buffer),
                        Arc::clone(&rms),
                        channels,
                        normalize_u8,
                    ),
                    err_fn,
                    None,
                ),
                other => {
                    return Err(AudioError::StreamBuild(format!(
                        "unsupported input sample format {other:?}"
                    )));
                }
            };
            stream.map_err(|err| AudioError::StreamBuild(err.to_string()))
        };

        let stream = build(config.sample_format())?;
        // cpal builds input streams paused — `play()` is what actually starts
        // capture (a stream that is never played records silence forever).
        stream
            .play()
            .map_err(|err| AudioError::StreamBuild(err.to_string()))?;
        Ok((stream, source_rate))
    })();
    let (stream, source_rate) = match started {
        Ok(value) => {
            let _ = startup_tx.send(Ok(()));
            value
        }
        Err(err) => {
            let _ = startup_tx.send(Err(err.clone()));
            return Err(err);
        }
    };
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

/// Bytes of PCM the streaming writer buffers before patching the RIFF/data
/// header sizes on disk: every 5 s of 16 kHz mono 16-bit PCM (mobile
/// ADR-0111 Slice B parity — a killed process leaves at most 5 s of
/// un-patched header, and the draft stays playable).
pub const HEADER_FLUSH_BYTES: u64 = 5 * (TARGET_SAMPLE_RATE as u64) * 2;

/// Bytes of the canonical 44-byte RIFF/WAVE header a streaming file opens
/// with (PCM, mono, [`TARGET_SAMPLE_RATE`], 16-bit).
pub const WAV_HEADER_BYTES: usize = 44;

/// Build the standard 44-byte RIFF/WAVE header for `data_bytes` of PCM —
/// the single source of truth shared by [`write_wav`] and
/// [`StreamingWavFile`]'s periodic size patches.
fn wav_header(data_bytes: u64) -> [u8; WAV_HEADER_BYTES] {
    let data_len = data_bytes as u32;
    let mut out = [0u8; WAV_HEADER_BYTES];
    out[0..4].copy_from_slice(b"RIFF");
    out[4..8].copy_from_slice(&(36 + data_len).to_le_bytes());
    out[8..12].copy_from_slice(b"WAVE");
    out[12..16].copy_from_slice(b"fmt ");
    out[16..20].copy_from_slice(&16u32.to_le_bytes());
    out[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    out[22..24].copy_from_slice(&1u16.to_le_bytes()); // mono
    out[24..28].copy_from_slice(&TARGET_SAMPLE_RATE.to_le_bytes());
    out[28..32].copy_from_slice(&(TARGET_SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    out[32..34].copy_from_slice(&2u16.to_le_bytes()); // block align
    out[34..36].copy_from_slice(&16u16.to_le_bytes()); // bits per sample
    out[36..40].copy_from_slice(b"data");
    out[40..44].copy_from_slice(&data_len.to_le_bytes());
    out
}

/// Write a standard RIFF/WAVE file: 44-byte header + little-endian 16-bit
/// PCM samples at [`TARGET_SAMPLE_RATE`], mono.
pub fn write_wav(path: &Path, samples: &[i16]) -> Result<(), AudioError> {
    let data_len = samples.len() * 2;
    let mut out: Vec<u8> = Vec::with_capacity(WAV_HEADER_BYTES + data_len);
    out.extend_from_slice(&wav_header(data_len as u64));
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, out)?;
    Ok(())
}

/// Crash-safe streaming WAV writer for meeting drafts (mobile ADR-0111
/// Slice B parity): opens a 44-byte placeholder header, appends PCM bytes,
/// and patches the RIFF (offset 4) / data (offset 40) sizes every
/// [`HEADER_FLUSH_BYTES`] and on every explicit [`Self::flush_header`]
/// (pause edge, stop), so a killed process leaves a draft whose header
/// under-reports by at most 5 s. Byte-accurate: `elapsed_ms` counts written
/// bytes only, so paused time never counts.
pub struct StreamingWavFile {
    file: std::fs::File,
    data_bytes: u64,
    next_flush_bytes: u64,
}

impl StreamingWavFile {
    /// Create (truncate) `path` with a zero-length placeholder header.
    pub fn create(path: &Path) -> Result<Self, AudioError> {
        use std::io::Write;
        let mut file = std::fs::File::create(path)?;
        file.write_all(&wav_header(0))?;
        Ok(Self {
            file,
            data_bytes: 0,
            next_flush_bytes: HEADER_FLUSH_BYTES,
        })
    }

    /// Append little-endian PCM16 samples, patching the header once the
    /// 5 s flush threshold is crossed. A write failure surfaces honestly
    /// (the caller stops the recorder).
    pub fn append_pcm16(&mut self, samples: &[i16]) -> Result<(), AudioError> {
        use std::io::Write;
        if samples.is_empty() {
            return Ok(());
        }
        let mut buf: Vec<u8> = Vec::with_capacity(samples.len() * 2);
        for sample in samples {
            buf.extend_from_slice(&sample.to_le_bytes());
        }
        self.file.write_all(&buf)?;
        self.data_bytes += buf.len() as u64;
        if self.data_bytes >= self.next_flush_bytes {
            self.flush_header()?;
            self.next_flush_bytes = self.data_bytes + HEADER_FLUSH_BYTES;
        }
        Ok(())
    }

    /// Patch the RIFF/data sizes for the bytes on disk so far. Idempotent;
    /// called on the pause edge, at every 5 s threshold, and on stop.
    pub fn flush_header(&mut self) -> Result<(), AudioError> {
        use std::io::{Seek, SeekFrom, Write};
        let header = wav_header(self.data_bytes);
        self.file.seek(SeekFrom::Start(4))?;
        self.file.write_all(&header[4..8])?;
        self.file.seek(SeekFrom::Start(40))?;
        self.file.write_all(&header[40..44])?;
        // Restore the append cursor: `append_pcm16` writes wherever the file
        // cursor sits, so leaving it at offset 44 would overwrite the start
        // of the PCM data on the next append.
        self.file.seek(SeekFrom::End(0))?;
        Ok(())
    }

    /// PCM bytes written so far.
    pub fn data_bytes(&self) -> u64 {
        self.data_bytes
    }

    /// Byte-accurate recorded duration: written bytes only.
    pub fn elapsed_ms(&self) -> u64 {
        (self.data_bytes * 1_000) / (u64::from(TARGET_SAMPLE_RATE) * 2)
    }
}

/// Phase-accurate chunked linear resampler: each push interpolates between
/// the carried `prev_sample` (the last source sample consumed by the previous
/// push) and the current chunk at the fractional `phase` of the next output
/// position, so chunk seams land on exact source positions — no dropped or
/// duplicated samples at boundaries. Same-rate audio passes through
/// untouched. Meeting recordings resample the device rate down to
/// [`TARGET_SAMPLE_RATE`] per callback instead of holding the whole
/// recording in RAM.
pub struct StreamingResampler {
    from_hz: u32,
    to_hz: u32,
    /// Value of the last source sample consumed — the interpolation anchor
    /// for the first pending output of the next push.
    prev_sample: f32,
    /// Source-position offset of the next output sample measured from the
    /// next chunk's first sample (kept in `-1..step` between pushes).
    phase: f64,
}

impl StreamingResampler {
    pub fn new(from_hz: u32, to_hz: u32) -> Self {
        Self {
            from_hz,
            to_hz,
            prev_sample: 0.0,
            phase: 0.0,
        }
    }

    /// Resample one mono chunk, carrying the seam phase across pushes.
    pub fn push(&mut self, mono: &[f32]) -> Vec<f32> {
        if self.from_hz == self.to_hz || mono.is_empty() {
            return mono.to_vec();
        }
        let step = self.from_hz as f64 / self.to_hz as f64;
        let last = mono.len() as f64 - 1.0;
        let mut out = Vec::with_capacity((mono.len() as f64 / step).ceil() as usize + 2);
        let mut phase = self.phase;
        // Emit every output whose interpolation window closes inside this
        // chunk: position `phase` needs chunk[floor(phase)] and
        // chunk[floor(phase) + 1], so any phase < len - 1 is emit-able now;
        // a negative phase anchors on the carried `prev_sample`.
        while phase < last {
            let lower = phase.floor();
            let frac = (phase - lower) as f32;
            let (start, end) = if lower < 0.0 {
                (self.prev_sample, mono[0])
            } else {
                let index = lower as usize;
                (mono[index], mono[index + 1])
            };
            out.push(start + frac * (end - start));
            phase += step;
        }
        // Carry the seam: the anchor becomes this chunk's last sample and the
        // pending position restarts relative to the next chunk.
        self.prev_sample = mono[mono.len() - 1];
        self.phase = phase - mono.len() as f64;
        out
    }
}

/// Recorder command: keep the draft (Stop → Save) or delete it (Discard).
#[derive(PartialEq, Eq)]
enum RecorderCommand {
    Stop,
    Discard,
}

/// Streaming microphone recorder for Meeting Mode (mobile ADR-0111 parity):
/// the cpal callback downmixes, resamples to [`TARGET_SAMPLE_RATE`], and
/// appends PCM straight to a [`StreamingWavFile`] per callback, so peak
/// memory stays at one callback buffer. The handle is `Send + Sync`
/// (atomics + `mpsc` command channel only; the `!Send` `cpal::Stream` lives
/// on the worker thread).
pub struct StreamingAudioRecorder {
    paused: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    rms: Arc<AtomicU32>,
    samples_written: Arc<AtomicU64>,
    command_tx: Sender<RecorderCommand>,
    worker: Option<thread::JoinHandle<Result<RecordedAudio, AudioError>>>,
}

impl StreamingAudioRecorder {
    /// Open the cpal default input device and stream immediately into the
    /// WAV draft at `dest`.
    pub fn start(dest: PathBuf) -> Result<Self, AudioError> {
        let paused = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let rms = Arc::new(AtomicU32::new(0));
        let samples_written = Arc::new(AtomicU64::new(0));
        let (command_tx, command_rx) = std::sync::mpsc::channel::<RecorderCommand>();
        // Bounded startup handshake: the worker reports whether the stream
        // actually started playing (cpal builds streams paused), so a failed
        // open surfaces here instead of recording silence forever. Capacity
        // 1 means the send never blocks; a dropped sender (worker panic
        // before the send) reads as `WorkerPanic`.
        let (startup_tx, startup_rx) = std::sync::mpsc::sync_channel::<Result<(), AudioError>>(1);
        // Clone the shared handles for the worker *before* the move closure
        // captures the originals for the `Self` handle.
        let worker_paused = Arc::clone(&paused);
        let worker_stopped = Arc::clone(&stopped);
        let worker_rms = Arc::clone(&rms);
        let worker_written = Arc::clone(&samples_written);
        let worker = thread::spawn(move || {
            run_streaming_recording(
                dest,
                command_rx,
                worker_paused,
                worker_stopped,
                worker_rms,
                worker_written,
                startup_tx,
            )
        });
        match startup_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(err)) => return Err(err),
            Err(_sender_dropped) => return Err(AudioError::WorkerPanic),
        }
        Ok(Self {
            paused,
            stopped,
            rms,
            samples_written,
            command_tx,
            worker: Some(worker),
        })
    }

    /// `true` while recording is paused (samples are read and discarded).
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Pause capture: the next callback flushes the header on disk and the
    /// meter goes dark; appended samples stop until [`Self::resume`].
    /// Idempotent.
    pub fn pause(&self) {
        self.paused.store(true, Ordering::Relaxed);
    }

    /// Resume capture after [`Self::pause`]. Idempotent.
    pub fn resume(&self) {
        self.paused.store(false, Ordering::Relaxed);
    }

    /// Live input RMS level in `0.0..=1.0` (`0.0` while paused).
    pub fn rms_level(&self) -> f32 {
        f32::from_bits(self.rms.load(Ordering::Relaxed))
    }

    /// Sample-counted recording duration: written samples only, so paused
    /// time never counts.
    pub fn elapsed_ms(&self) -> u64 {
        (self.samples_written.load(Ordering::Relaxed) * 1_000) / u64::from(TARGET_SAMPLE_RATE)
    }

    /// Stop capturing, patch the final header, and return the draft. With
    /// `discard = true` the draft file is deleted and the call reports
    /// [`AudioError::Cancelled`] (nothing is kept).
    pub fn stop(mut self, discard: bool) -> Result<RecordedAudio, AudioError> {
        self.stopped.store(true, Ordering::Relaxed);
        let _ = self.command_tx.send(if discard {
            RecorderCommand::Discard
        } else {
            RecorderCommand::Stop
        });
        let Some(worker) = self.worker.take() else {
            return Err(AudioError::Cancelled);
        };
        match worker.join() {
            Ok(result) => result,
            Err(_panic) => Err(AudioError::WorkerPanic),
        }
    }
}

/// Dropping the handle without an explicit `stop` must not leak the worker:
/// set the stop flag and command a discard so the worker deletes the draft
/// and exits even when the UI drops the recorder on its way out. The command
/// channel is unbounded, so the send never blocks; a worker that already
/// exited (explicit `stop`) simply has its receiver dropped.
impl Drop for StreamingAudioRecorder {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        let _ = self.command_tx.send(RecorderCommand::Discard);
    }
}

/// Per-callback streaming sink: the draft writer plus the chunked
/// resampler, shared with the cpal callback behind a `Mutex` (uncontended —
/// only the audio callback and the post-loop flush ever touch it) so the
/// `'static + Send` callback owns an `Arc` instead of raw pointers.
struct StreamSink {
    wav: StreamingWavFile,
    resampler: StreamingResampler,
}

/// Worker thread body: build the input stream, play it (cpal builds paused),
/// report the startup result through the bounded handshake, capture until the
/// stop flag fires, flush the final header, then keep or delete the draft per
/// the command. Paused samples are read and discarded (the pause edge flushes
/// the header once); the elapsed clock counts written samples only.
fn run_streaming_recording(
    dest: PathBuf,
    command_rx: Receiver<RecorderCommand>,
    paused: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    rms: Arc<AtomicU32>,
    samples_written: Arc<AtomicU64>,
    startup_tx: SyncSender<Result<(), AudioError>>,
) -> Result<RecordedAudio, AudioError> {
    // Startup handshake: every pre-play failure — device, config, WAV draft,
    // stream build, play — sends the real error over the bounded channel
    // before returning, so `start` surfaces it instead of dropping the sender
    // (which reads as `WorkerPanic`). The device probe runs exactly once,
    // here: `start` no longer pre-checks it.
    let startup = (|| -> Result<(cpal::Stream, Arc<Mutex<StreamSink>>), AudioError> {
        let (device, config) = select_input_device_and_config()?;
        let channels = config.channels() as usize;
        let source_rate = config.sample_rate().0;
        let stream_config = config.config();
        // A fatal stream error (device gone) ends the take honestly: log the
        // real cpal error and flip `stopped` so the worker drops the stream,
        // flushes the header, and commits what was written so far.
        let err_fn = {
            let stopped = Arc::clone(&stopped);
            move |err: cpal::StreamError| {
                tracing::warn!(%err, "streaming audio input stream error");
                stopped.store(true, Ordering::Relaxed);
            }
        };
        let wav = StreamingWavFile::create(&dest)?;
        let sink: Arc<Mutex<StreamSink>> = Arc::new(Mutex::new(StreamSink {
            wav,
            resampler: StreamingResampler::new(source_rate, TARGET_SAMPLE_RATE),
        }));

        let build = |sample_format: cpal::SampleFormat| -> Result<cpal::Stream, AudioError> {
            let stream = match sample_format {
                cpal::SampleFormat::F32 => device.build_input_stream(
                    &stream_config,
                    streaming_input_callback(
                        Arc::clone(&sink),
                        Arc::clone(&paused),
                        Arc::clone(&stopped),
                        Arc::clone(&rms),
                        Arc::clone(&samples_written),
                        channels,
                        normalize_f32,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::F64 => device.build_input_stream(
                    &stream_config,
                    streaming_input_callback(
                        Arc::clone(&sink),
                        Arc::clone(&paused),
                        Arc::clone(&stopped),
                        Arc::clone(&rms),
                        Arc::clone(&samples_written),
                        channels,
                        normalize_f64,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::I16 => device.build_input_stream(
                    &stream_config,
                    streaming_input_callback(
                        Arc::clone(&sink),
                        Arc::clone(&paused),
                        Arc::clone(&stopped),
                        Arc::clone(&rms),
                        Arc::clone(&samples_written),
                        channels,
                        normalize_i16,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::I32 => device.build_input_stream(
                    &stream_config,
                    streaming_input_callback(
                        Arc::clone(&sink),
                        Arc::clone(&paused),
                        Arc::clone(&stopped),
                        Arc::clone(&rms),
                        Arc::clone(&samples_written),
                        channels,
                        normalize_i32,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::U16 => device.build_input_stream(
                    &stream_config,
                    streaming_input_callback(
                        Arc::clone(&sink),
                        Arc::clone(&paused),
                        Arc::clone(&stopped),
                        Arc::clone(&rms),
                        Arc::clone(&samples_written),
                        channels,
                        normalize_u16,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::U32 => device.build_input_stream(
                    &stream_config,
                    streaming_input_callback(
                        Arc::clone(&sink),
                        Arc::clone(&paused),
                        Arc::clone(&stopped),
                        Arc::clone(&rms),
                        Arc::clone(&samples_written),
                        channels,
                        normalize_u32,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::I8 => device.build_input_stream(
                    &stream_config,
                    streaming_input_callback(
                        Arc::clone(&sink),
                        Arc::clone(&paused),
                        Arc::clone(&stopped),
                        Arc::clone(&rms),
                        Arc::clone(&samples_written),
                        channels,
                        normalize_i8,
                    ),
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::U8 => device.build_input_stream(
                    &stream_config,
                    streaming_input_callback(
                        Arc::clone(&sink),
                        Arc::clone(&paused),
                        Arc::clone(&stopped),
                        Arc::clone(&rms),
                        Arc::clone(&samples_written),
                        channels,
                        normalize_u8,
                    ),
                    err_fn,
                    None,
                ),
                other => {
                    return Err(AudioError::StreamBuild(format!(
                        "unsupported input sample format {other:?}"
                    )));
                }
            };
            stream.map_err(|err| AudioError::StreamBuild(err.to_string()))
        };

        let stream = build(config.sample_format())?;
        // cpal builds input streams paused — `play()` is what actually
        // starts capture.
        stream
            .play()
            .map_err(|err| AudioError::StreamBuild(err.to_string()))?;
        Ok((stream, sink))
    })();
    let (stream, sink) = match startup {
        Ok(started) => started,
        Err(err) => {
            let _ = startup_tx.send(Err(err.clone()));
            return Err(err);
        }
    };
    let _ = startup_tx.send(Ok(()));
    while !stopped.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(20));
    }
    // Dropping the stream on the owning thread stops capture; the callback
    // thread may still push a final chunk, which lands before the flush.
    drop(stream);
    let command = command_rx.recv().unwrap_or(RecorderCommand::Stop);
    let mut sink = sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    sink.wav.flush_header()?;
    drop(sink);
    if command == RecorderCommand::Discard {
        let _ = std::fs::remove_file(&dest);
        return Err(AudioError::Cancelled);
    }
    let written = samples_written.load(Ordering::Relaxed);
    Ok(RecordedAudio {
        path: dest,
        duration_ms: (written * 1_000) / u64::from(TARGET_SAMPLE_RATE),
        sample_count: written as usize,
    })
}

/// Build the streaming cpal data callback: convert to f32, downmix to mono,
/// resample, append PCM to the draft, and update the RMS/sample atomics.
/// The pause edge flushes the header once and darkens the meter; paused
/// samples are discarded so the elapsed clock counts written samples only.
fn streaming_input_callback<T: Copy + 'static>(
    sink: Arc<Mutex<StreamSink>>,
    paused: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    rms: Arc<AtomicU32>,
    samples_written: Arc<AtomicU64>,
    channels: usize,
    to_f32: fn(T) -> f32,
) -> impl FnMut(&[T], &cpal::InputCallbackInfo) + Send + 'static {
    let mut was_paused = false;
    move |data: &[T], _info| {
        if data.is_empty() {
            return;
        }
        if paused.load(Ordering::Relaxed) {
            if !was_paused {
                // Pause edge: persist what is on disk, then light nothing.
                let mut guard = sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let _ = guard.wav.flush_header();
            }
            was_paused = true;
            rms.store(0, Ordering::Relaxed);
            return;
        }
        was_paused = false;
        let converted: Vec<f32> = data.iter().map(|sample| to_f32(*sample)).collect();
        let mono = downmix_to_mono(&converted, channels);
        rms.store(
            frame_rms(&mono).clamp(0.0, 1.0).to_bits(),
            Ordering::Relaxed,
        );
        let mut guard = sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let resampled = guard.resampler.push(&mono);
        let pcm: Vec<i16> = resampled
            .iter()
            .map(|&sample| clamp_to_i16(sample))
            .collect();
        let count = pcm.len() as u64;
        if guard.wav.append_pcm16(&pcm).is_err() {
            // A disk fault ends the recording honestly instead of spinning.
            stopped.store(true, Ordering::Relaxed);
            return;
        }
        samples_written.fetch_add(count, Ordering::Relaxed);
    }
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
    /// Latest requested start/seek position in milliseconds. The playback
    /// worker seeds the cursor from this AFTER resampling (the old
    /// unconditional reset-to-zero clobbered a seek issued between
    /// [`AudioPlayerHandle::open_at`] and the worker's device setup), and
    /// every [`AudioPlayerHandle::seek_ms`] overwrites it so the newest
    /// request always wins.
    seek_request_ms: AtomicU64,
}

/// Pure seek math shared by [`AudioPlayerHandle::seek_ms`] and the playback
/// worker's post-resample cursor seed: the frame index of `position_ms` at
/// `sample_rate`, clamped to the available frame count. Rate-safe because
/// callers always convert against the rate the cursor domain lives in.
fn cursor_frame_for_ms(position_ms: u64, sample_rate: u32, frame_count: u64) -> u64 {
    if sample_rate == 0 {
        return 0;
    }
    let frame = position_ms.saturating_mul(u64::from(sample_rate)) / 1_000;
    frame.min(frame_count)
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
    /// playback worker from the very start. Errors are honest strings
    /// (`no output device`, parse failures); nothing plays until
    /// [`Self::play_or_resume`].
    pub fn open(path: PathBuf) -> Result<Self, String> {
        Self::open_at(path, 0)
    }

    /// Like [`Self::open`], but the worker seeds the cursor at
    /// `start_position_ms` instead of zero. This closes the seek-on-open
    /// race: the old worker reset `cursor_frames` to 0 *after* resampling,
    /// clobbering any seek issued between `open` and the device setup. The
    /// requested position travels through [`PlaybackShared::seek_request_ms`]
    /// so the worker always lands on the newest request, and
    /// [`Self::seek_ms`] keeps overwriting it for later seeks.
    pub fn open_at(path: PathBuf, start_position_ms: u64) -> Result<Self, String> {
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
            seek_request_ms: AtomicU64::new(start_position_ms),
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
        // Keep the worker's post-resample seed in sync so a scrub issued
        // before the device setup survives the cursor seeding. The ms value
        // is derived from the rate-independent total length, so it converts
        // correctly at whatever rate the worker settles on.
        let position_ms = (fraction.clamp(0.0, 1.0) * self.duration_ms as f32) as u64;
        self.shared
            .seek_request_ms
            .store(position_ms, Ordering::Relaxed);
        self.shared.cursor_frames.store(frame, Ordering::Relaxed);
    }

    /// Move the cursor to an absolute `position_ms` in the memo. The request
    /// is recorded so the playback worker (which seeds the cursor AFTER
    /// resampling to the device rate) lands on it even when the seek races
    /// the device setup, and the cursor is moved immediately for the
    /// already-running case.
    pub fn seek_ms(&self, position_ms: u64) {
        self.shared
            .seek_request_ms
            .store(position_ms, Ordering::Relaxed);
        let rate = self.shared.sample_rate.load(Ordering::Relaxed);
        let total = self.shared.total_frames.load(Ordering::Relaxed);
        let frame = cursor_frame_for_ms(position_ms, rate, total);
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
    // Seed the cursor from the newest requested position (open_at start or
    // any seek_ms issued while the device was being set up) — never an
    // unconditional reset, which is exactly the seek-on-open race this
    // seeding replaces.
    let requested_ms = shared.seek_request_ms.load(Ordering::Relaxed);
    let start_frame = cursor_frame_for_ms(requested_ms, device_rate, frames.len() as u64);
    shared.cursor_frames.store(start_frame, Ordering::Relaxed);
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
            cpal::SampleFormat::I32 => device
                .build_output_stream(
                    &stream_config,
                    output_callback(
                        Arc::clone(&shared),
                        Arc::clone(&frames),
                        channels,
                        |sample: f32| (sample.clamp(-1.0, 1.0) * 2_147_483_647.0) as i32,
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
        AudioPlaybackTelemetry, AudioPlayerHandle, AudioRecorder, StreamingAudioRecorder,
        StreamingResampler, StreamingWavFile, TARGET_SAMPLE_RATE, WAV_HEADER_BYTES, advance_cursor,
        cursor_frame_for_ms, downmix_to_mono, duration_ms, fraction_for_frame, frame_for_fraction,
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

    #[test]
    fn streaming_recorder_handle_is_send_and_sync() {
        assert_send_sync::<StreamingAudioRecorder>();
    }

    #[test]
    fn streaming_wav_file_flushes_header_on_pause_and_stop_round_trip() {
        let path = std::env::temp_dir().join(format!(
            "essencia-stream-wav-test-{}.wav",
            std::process::id()
        ));
        let mut wav = StreamingWavFile::create(&path).expect("create draft");
        // Zero-length placeholder header on disk.
        let bytes = std::fs::read(&path).expect("read header");
        assert_eq!(bytes.len(), WAV_HEADER_BYTES);
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 0);
        wav.append_pcm16(&[1, 2, 3]).expect("append");
        // Below the 5 s threshold: the header still under-reports.
        assert_eq!(
            u32::from_le_bytes(
                std::fs::read(&path).expect("read")[40..44]
                    .try_into()
                    .unwrap()
            ),
            0
        );
        wav.flush_header().expect("pause-edge flush");
        let wav = read_wav_pcm16(&path).expect("parse after pause flush");
        assert_eq!(wav.samples, vec![1, 2, 3]);
        // Resume appending past the flush and stop-flush again.
        let mut wav = StreamingWavFile::create(&path).expect("recreate");
        wav.append_pcm16(&[4; 1_600]).expect("append");
        wav.flush_header().expect("stop flush");
        let wav = read_wav_pcm16(&path).expect("parse after stop flush");
        assert_eq!(wav.samples.len(), 1_600);
        assert_eq!(wav.duration_ms(), 100);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn streaming_wav_file_elapsed_counts_written_bytes_only() {
        let path = std::env::temp_dir().join(format!(
            "essencia-stream-elapsed-{}.wav",
            std::process::id()
        ));
        let mut wav = StreamingWavFile::create(&path).expect("create draft");
        assert_eq!(wav.elapsed_ms(), 0);
        // 16 000 samples = exactly one second at the target rate.
        wav.append_pcm16(&[7; 16_000]).expect("append second");
        assert_eq!(wav.elapsed_ms(), 1_000);
        assert_eq!(wav.data_bytes(), 32_000);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn streaming_wav_file_continues_appending_after_header_flush() {
        let path =
            std::env::temp_dir().join(format!("essencia-stream-append-{}.wav", std::process::id()));
        let mut wav = StreamingWavFile::create(&path).expect("create draft");
        // 2 s of sentinel 1, then an explicit pause-edge flush.
        wav.append_pcm16(&[1; 32_000]).expect("append first block");
        wav.flush_header().expect("explicit flush");
        // 3 s of sentinel 2 crosses the 5 s auto-flush threshold inside the
        // append itself.
        wav.append_pcm16(&[2; 48_000])
            .expect("append across the auto flush");
        // Another explicit flush, then 2 s of sentinel 3 (7 s total).
        wav.flush_header().expect("second explicit flush");
        wav.append_pcm16(&[3; 32_000]).expect("append final block");
        wav.flush_header().expect("stop flush");
        // File length and header sizes stay exact across every flush seam.
        let bytes = std::fs::read(&path).expect("read draft");
        // 7 s at 16 kHz mono = 112 000 samples = 224 000 data bytes.
        assert_eq!(bytes.len(), WAV_HEADER_BYTES + 112_000 * 2);
        assert_eq!(
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            36 + 112_000 * 2
        );
        assert_eq!(
            u32::from_le_bytes(bytes[40..44].try_into().unwrap()),
            112_000 * 2
        );
        // Every sentinel survives in order — a flush that leaves the cursor
        // mid-file would overwrite the preceding block.
        let parsed = read_wav_pcm16(&path).expect("parse draft");
        assert_eq!(parsed.samples.len(), 112_000);
        assert!(parsed.samples[..32_000].iter().all(|&s| s == 1));
        assert!(parsed.samples[32_000..80_000].iter().all(|&s| s == 2));
        assert!(parsed.samples[80_000..112_000].iter().all(|&s| s == 3));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn streaming_resampler_matches_one_shot_and_passes_through_same_rate() {
        let mut same = StreamingResampler::new(16_000, 16_000);
        assert_eq!(same.push(&[1.0, 2.0]), vec![1.0, 2.0]);
        let mut half = StreamingResampler::new(32_000, 16_000);
        // First push: the phase-accurate outputs land on exact source
        // positions 0 and 2 of `[0, 1, 2, 3]` → `[0, 2]`.
        assert_eq!(half.push(&[0.0, 1.0, 2.0, 3.0]), vec![0.0, 2.0]);
        // Second push continues at source position 4 (the carried phase):
        // `[4, 5]` emits position 4 → `[4]`; position 6 stays pending.
        assert_eq!(half.push(&[4.0, 5.0]), vec![4.0]);
        // Chunked 48k → 16k pushes reproduce the one-shot output sample for
        // sample (exact positions, no seam drift).
        let mut chunked = StreamingResampler::new(48_000, 16_000);
        let ramp: Vec<f32> = (0..48_000).map(|i| (i % 1_000) as f32 / 1_000.0).collect();
        let mut out: Vec<f32> = Vec::new();
        for chunk in ramp.chunks(960) {
            out.extend_from_slice(&chunked.push(chunk));
        }
        let expected = resample_linear(&ramp, 48_000, 16_000);
        assert_eq!(out.len(), expected.len());
        for (index, (got, want)) in out.iter().zip(expected.iter()).enumerate() {
            assert!(
                (got - want).abs() < 1e-4,
                "sample {index} drifted from the one-shot output"
            );
        }
    }

    #[test]
    fn streaming_resampler_chunked_48k_to_16k_matches_one_shot() {
        let ramp: Vec<f32> = (0..48_000).map(|i| (i % 1_000) as f32 / 1_000.0).collect();
        let expected = resample_linear(&ramp, 48_000, 16_000);
        assert_eq!(expected.len(), 16_000);
        for chunk_size in [1usize, 3, 64, 256, 960] {
            let mut resampler = StreamingResampler::new(48_000, 16_000);
            let mut out: Vec<f32> = Vec::new();
            for chunk in ramp.chunks(chunk_size) {
                out.extend_from_slice(&resampler.push(chunk));
            }
            assert!(
                out.len().abs_diff(expected.len()) <= 1,
                "chunk size {chunk_size}: {} samples vs one-shot {}",
                out.len(),
                expected.len()
            );
            for (index, sample) in out.iter().enumerate() {
                assert!(
                    (0.0..=0.999).contains(sample),
                    "chunk size {chunk_size}: sample {index} left the ramp range"
                );
            }
            for (index, (got, want)) in out.iter().zip(expected.iter()).enumerate() {
                assert!(
                    (got - want).abs() < 1e-4,
                    "chunk size {chunk_size}: sample {index} drifted from one-shot"
                );
            }
        }
    }

    #[test]
    fn player_seek_math_is_rate_safe_and_clamped() {
        // 30 s at 48 kHz device rate = frame 1_440_000; clamped to length.
        assert_eq!(cursor_frame_for_ms(30_000, 48_000, 9_999_999), 1_440_000);
        assert_eq!(cursor_frame_for_ms(600_000, 16_000, 1_000), 1_000);
        assert_eq!(cursor_frame_for_ms(5_000, 0, 1_000), 0);
        assert_eq!(cursor_frame_for_ms(u64::MAX, 48_000, 100), 100);
    }
}
