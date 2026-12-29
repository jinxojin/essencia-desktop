//! Layer 3 — thin media facade over `crate::platform` capture adapters.
//!
//! Screenshots, microphone recordings, and clipboard media land in the
//! OS-native media directory (`crate::platform::default_media_dir`) as plain
//! path strings, so the application layer never touches `cpal`, `arboard`,
//! subprocess backends, or raw OS APIs (strict 5-layer isolation: `crate::app`
//! imports only `crate::services`).

use std::path::PathBuf;
use std::time::Instant;

use crate::platform::{self, audio, clipboard, file_picker, screenshot};

// The inline Detail Inspector voice memo player is surfaced through this
// facade (never through `crate::platform` directly) so the application
// layer keeps its strict one-way import rule.
pub use crate::platform::audio::{AudioPlaybackTelemetry, AudioPlayerHandle};
pub use crate::platform::clipboard::ClipboardProbePayload;

/// Clipboard content normalised for the app layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardMediaPayload {
    /// Path of the PNG written into the media directory.
    Image(String),
    /// Plain clipboard text.
    Text(String),
}

/// A finished microphone recording written to disk as a WAV file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedVoiceData {
    /// Path of the WAV file inside the media directory.
    pub path: String,
    /// Recording length in milliseconds.
    pub duration_ms: u64,
}

/// Active microphone recorder bound to a media-directory destination.
/// Start with [`VoiceRecorderHandle::start`], poll [`Self::rms_level`] /
/// [`Self::elapsed_ms`] for a live waveform, then finish with
/// [`Self::stop`] (keep) or [`Self::cancel`] (discard + delete).
pub struct VoiceRecorderHandle {
    recorder: audio::AudioRecorder,
    destination: PathBuf,
    started: Instant,
}

impl VoiceRecorderHandle {
    /// Open the default input device; the WAV file is written to
    /// `<media dir>/{stem}.wav` when the recording is stopped.
    pub fn start(stem: &str) -> Result<Self, String> {
        let dir = platform::default_media_dir();
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let recorder = audio::AudioRecorder::start().map_err(|err| err.to_string())?;
        Ok(Self {
            recorder,
            destination: dir.join(format!("{stem}.wav")),
            started: Instant::now(),
        })
    }

    /// Live input RMS level in `0.0..=1.0` (silence is `0.0`).
    pub fn rms_level(&self) -> f32 {
        self.recorder.rms_level()
    }

    /// Milliseconds elapsed since the recording started.
    pub fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Stop capturing and write the WAV file; returns its path and length.
    pub fn stop(self) -> Result<RecordedVoiceData, String> {
        let destination = self.destination.clone();
        let audio = self
            .recorder
            .stop(destination)
            .map_err(|err| err.to_string())?;
        Ok(RecordedVoiceData {
            path: audio.path.to_string_lossy().into_owned(),
            duration_ms: audio.duration_ms,
        })
    }

    /// Stop the recorder and delete the WAV file if one was produced
    /// (non-destructive cancel: nothing is kept).
    pub fn cancel(self) {
        let scratch =
            std::env::temp_dir().join(format!("essencia-cancel-{}.wav", std::process::id()));
        match self.recorder.stop(scratch.clone()) {
            Ok(record) => {
                let _ = std::fs::remove_file(&record.path);
            }
            Err(_) => {
                let _ = std::fs::remove_file(&scratch);
            }
        }
    }
}

/// Capture the current screen into `<media dir>/{stem}.png` and return the
/// absolute path string of the produced PNG.
pub async fn capture_screen_file(stem: &str) -> Result<String, String> {
    let dest = platform::default_media_dir().join(format!("{stem}.png"));
    screenshot::capture_screen(&dest)
        .await
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|err| err.to_string())
}

/// Streaming Meeting Mode recorder (mobile ADR-0111 parity): opens the
/// default input device and streams a pause/resume-able WAV draft straight
/// into the media directory, so a long meeting never buffers in RAM and a
/// crash leaves a playable draft. Start with [`Self::start`], poll
/// [`Self::rms_level`] / [`Self::elapsed_ms`] for the live meter, then
/// finish with [`Self::stop`] (keep + final header flush) or
/// [`Self::discard`] (delete the draft).
pub struct MeetingRecorderHandle {
    recorder: audio::StreamingAudioRecorder,
}

impl MeetingRecorderHandle {
    /// Open the default input device; the WAV draft is written to
    /// `<media dir>/{stem}.wav` immediately (header sizes flush every 5 s).
    pub fn start(stem: &str) -> Result<Self, String> {
        let dir = platform::default_media_dir();
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let recorder = audio::StreamingAudioRecorder::start(dir.join(format!("{stem}.wav")))
            .map_err(|err| err.to_string())?;
        Ok(Self { recorder })
    }

    /// Live input RMS level in `0.0..=1.0` (`0.0` while paused).
    pub fn rms_level(&self) -> f32 {
        self.recorder.rms_level()
    }

    /// Sample-counted recording duration: written samples only, so paused
    /// time never counts.
    pub fn elapsed_ms(&self) -> u64 {
        self.recorder.elapsed_ms()
    }

    /// `true` while the recording is paused.
    pub fn is_paused(&self) -> bool {
        self.recorder.is_paused()
    }

    /// Pause capture (the draft header flushes on the pause edge).
    pub fn pause(&self) {
        self.recorder.pause();
    }

    /// Resume capture after [`Self::pause`].
    pub fn resume(&self) {
        self.recorder.resume();
    }

    /// Stop capturing, patch the final header, and keep the draft; returns
    /// its path and recorded length.
    pub fn stop(self) -> Result<RecordedVoiceData, String> {
        let audio = self.recorder.stop(false).map_err(|err| err.to_string())?;
        Ok(RecordedVoiceData {
            path: audio.path.to_string_lossy().into_owned(),
            duration_ms: audio.duration_ms,
        })
    }

    /// Stop capturing and delete the draft (nothing is kept).
    pub fn discard(self) {
        let _ = self.recorder.stop(true);
    }
}

/// Open a saved WAV memo for inline playback through the cpal default
/// output device. Errors are honest strings ("no output device", parse
/// failures) that travel back to the UI through `AppMessage`.
pub fn open_voice_player(path: &str) -> Result<AudioPlayerHandle, String> {
    AudioPlayerHandle::open(PathBuf::from(path))
}

/// Like [`open_voice_player`], but playback starts at `start_position_ms` —
/// the marker-seek path ([`AudioPlayerHandle::open_at`]) that survives the
/// seek-on-open worker race.
pub fn open_voice_player_at(
    path: &str,
    start_position_ms: u64,
) -> Result<AudioPlayerHandle, String> {
    AudioPlayerHandle::open_at(PathBuf::from(path), start_position_ms)
}

/// Read the system clipboard as media: an image normalised into
/// `<media dir>/{stem}.png`, or plain text.
pub async fn read_clipboard_media(stem: &str) -> Result<ClipboardMediaPayload, String> {
    let dir = platform::default_media_dir();
    match clipboard::read_clipboard(&dir, stem).await {
        Ok(clipboard::ClipboardPayload::Image(path)) => Ok(ClipboardMediaPayload::Image(
            path.to_string_lossy().into_owned(),
        )),
        Ok(clipboard::ClipboardPayload::Text(text)) => Ok(ClipboardMediaPayload::Text(text)),
        Err(err) => Err(err.to_string()),
    }
}

/// Probe the live clipboard for text or an image fingerprint without writing
/// any image bytes to disk.
pub async fn probe_clipboard() -> Result<ClipboardProbePayload, String> {
    clipboard::probe_clipboard()
        .await
        .map_err(|err| err.to_string())
}

/// Probe the live clipboard for text only: no image handling and no disk
/// writes. The adapter trims and caps the text; an empty clipboard (or no
/// backend) comes back as an `Err` string so callers can stay quiet.
pub async fn probe_clipboard_text() -> Result<String, String> {
    clipboard::probe_clipboard_text()
        .await
        .map_err(|err| err.to_string())
}

/// Open the native OS file picker to select an Essencia `backup.json` file.
/// Returns `Ok(None)` when the user cancels the dialog.
pub async fn pick_backup_file() -> Result<Option<String>, String> {
    file_picker::pick_backup_file()
        .await
        .map(|opt| opt.map(|path| path.to_string_lossy().into_owned()))
}

/// Open the native OS file picker to select an ESSAKEY1 recovery key file
/// (`.essencia-key`, mobile ADR-0110). Returns `Ok(None)` on cancel.
pub async fn pick_recovery_key_file() -> Result<Option<String>, String> {
    file_picker::pick_recovery_key_file()
        .await
        .map(|opt| opt.map(|path| path.to_string_lossy().into_owned()))
}

/// Open the native OS save dialog for a new `.essencia-key` recovery file
/// (mobile ADR-0110 export). Returns `Ok(None)` on cancel.
pub async fn pick_recovery_save_file() -> Result<Option<String>, String> {
    file_picker::pick_recovery_save_file()
        .await
        .map(|opt| opt.map(|path| path.to_string_lossy().into_owned()))
}

pub use crate::platform::file_picker::CustomPathFilter;

/// Open the native OS file picker to select a custom AI model or engine binary
/// file matching `filter`. Returns `Ok(None)` when the user cancels.
pub async fn pick_custom_path_file(filter: CustomPathFilter) -> Result<Option<String>, String> {
    file_picker::pick_custom_path_file(filter)
        .await
        .map(|opt| opt.map(|path| path.to_string_lossy().into_owned()))
}

/// Open an `http://` or `https://` URL in the user's default browser.
pub fn open_external_url(url: &str) -> Result<(), String> {
    platform::open_external_url(url)
}
