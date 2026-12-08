//! Microphone capture adapter: cpal default input device -> 16 kHz mono
//! 16-bit PCM WAV with a live RMS level meter.
//!
//! `cpal::Stream` is `!Send` on some platforms, so the recorder runs on a
//! dedicated OS thread that owns the stream. The public `AudioRecorder`
//! handle itself is `Send + Sync` (atomic RMS + `mpsc` stop channel only),
//! so it can be held safely by async/Iced application state.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use cpal::traits::{DeviceTrait, HostTrait};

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
        let mut guard = buffer.lock().expect("audio sample buffer lock poisoned");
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
        let mut guard = buffer.lock().expect("audio sample buffer lock poisoned");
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

#[cfg(test)]
mod tests {
    use super::{
        AudioRecorder, TARGET_SAMPLE_RATE, downmix_to_mono, frame_rms, resample_linear, write_wav,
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
        let path = std::env::temp_dir().join(format!(
            "open-essential-wav-test-{}.wav",
            std::process::id()
        ));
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
}
