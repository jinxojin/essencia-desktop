//! Layer 1 — opaque Local AI + media runtime exposed by `src/app` so Layer 2
//! (`src/ui`) can drive screen capture, clipboard paste, voice recording, and
//! the capture-intelligence pipeline through [`AppEffect`]s without ever
//! importing `crate::services`, `crate::platform`, or `crate::integrations`.
//!
//! Mirrors [`super::store_runtime`]: the handle is `Clone`, shared across
//! clones via `Arc`, and every return value is an app-domain
//! [`AppMessage`]. Media effects live under [`CaptureEffect`] and AI
//! effects under [`AiEffect`]; store effects are ignored here.
//!
//! Strict isolation: only `std`, `tokio`, and `crate::services` — never
//! `crate::platform`, `crate::integrations`, `crate::database`, or `iced`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::Mutex;

use crate::services::{
    AiConfig, AudioPlaybackTelemetry, AudioPlayerHandle, CapturePipeline, CapturePipelineInput,
    CaptureProcessor, ClipboardProbePayload, CustomPathFilter, LocalAiProcessor, ManagedAiConfig,
    MeetingRecorderHandle, VoiceRecorderHandle, capture_screen_file, check_ai_health,
    extract_cluster_voiceprint, extract_voiceprint, open_external_url, open_voice_player,
    open_voice_player_at, pick_backup_file, pick_custom_path_file, pick_recovery_key_file,
    pick_recovery_save_file, probe_clipboard, read_clipboard_media, wav_duration_secs,
};
use tracing::debug;

use super::domain::{
    AiCustomPathField, AiHealthData, AiProcessedCapture, ClipboardAttach, ClipboardProbeData,
    ManagedAiStatusData, RecordedVoiceClip, SelfVoiceEnrollOutcome, TapeVoiceSample,
};
use super::{
    AiEffect, AiMessage, AppEffect, AppMessage, BackupEffect, BackupMessage, CaptureEffect,
    CaptureMessage, PeerSyncEffect, PeerSyncMessage,
};

/// Opaque async handle bridging Media/AI [`AppEffect`]s to the service-layer
/// capture facade and Local AI pipeline. The active [`VoiceRecorderHandle`]
/// lives behind `Arc<Mutex<Option<_>>>` so every clone shares one recorder
/// and [`AiRuntime::live_voice_telemetry`] can poll it synchronously.
#[derive(Clone)]
pub struct AiRuntime {
    recorder: Arc<Mutex<Option<VoiceRecorderHandle>>>,
    /// Streaming Meeting Mode recorder (mobile ADR-0111 parity): one draft
    /// at a time, polled synchronously by [`AiRuntime::live_meeting_telemetry`].
    meeting_recorder: Arc<Mutex<Option<MeetingRecorderHandle>>>,
    player: Arc<Mutex<Option<AudioPlayerHandle>>>,
    supervisor: crate::services::AiSupervisor,
    /// Cooperative-cancellation registry for in-flight Local AI jobs, keyed
    /// by capture id: every running pipeline owns one shared
    /// `Arc<AtomicBool>` checked at stage boundaries, and a Stop click flips
    /// it so late output is discarded before it can be committed.
    jobs: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    /// Live stage-progress registry for in-flight jobs, keyed by capture id:
    /// `(stage, completed, total)` written by the pipeline's progress hook
    /// and polled by the inspector telemetry strip; entries die with the
    /// job token.
    progress: Arc<Mutex<LiveAiProgressMap>>,
    /// Cancellation slot for the active inline "Ask this tape" request.
    tape_ask_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

/// Per-capture live AI progress tick: `(stage, completed, total)`.
pub type LiveAiProgress = (String, u64, u64);
/// Progress registry keyed by capture id (see [`AiRuntime::progress`]).
pub type LiveAiProgressMap = HashMap<String, LiveAiProgress>;

impl std::fmt::Debug for AiRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let recording = self
            .recorder
            .try_lock()
            .map(|slot| slot.is_some())
            .unwrap_or(false);
        let audio_playing = self
            .player
            .try_lock()
            .ok()
            .and_then(|slot| slot.as_ref()?.telemetry().map(|t| t.playing))
            .unwrap_or(false);
        f.debug_struct("AiRuntime")
            .field("recording", &recording)
            .field("audio_playing", &audio_playing)
            .finish()
    }
}

impl Default for AiRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl AiRuntime {
    /// Zero-IO constructor: no device, endpoint, or database is touched.
    pub fn new() -> Self {
        Self {
            recorder: Arc::new(Mutex::new(None)),
            meeting_recorder: Arc::new(Mutex::new(None)),
            player: Arc::new(Mutex::new(None)),
            supervisor: crate::services::AiSupervisor::new(),
            jobs: Arc::new(Mutex::new(HashMap::new())),
            progress: Arc::new(Mutex::new(HashMap::new())),
            tape_ask_cancel: Arc::new(Mutex::new(None)),
        }
    }

    /// Synchronous live Meeting Mode telemetry `(rms, elapsed_ms, paused)`
    /// for the recorder overlay's meter/clock polling; `None` while nothing
    /// is recording or the slot lock is momentarily held.
    pub fn live_meeting_telemetry(&self) -> Option<(f32, u64, bool)> {
        let guard = self.meeting_recorder.try_lock().ok()?;
        let handle = guard.as_ref()?;
        Some((handle.rms_level(), handle.elapsed_ms(), handle.is_paused()))
    }

    /// Synchronous live Local AI stage progress `(stage, completed, total)`
    /// of any in-flight job for the inspector telemetry strip; `None`
    /// while no job is reporting.
    pub fn live_ai_progress(&self) -> Option<(String, u64, u64)> {
        let guard = self.progress.try_lock().ok()?;
        guard.values().next().cloned()
    }

    /// Synchronous live telemetry `(rms, elapsed_ms)` of the active
    /// recording for UI waveform polling; `None` while nothing is recording
    /// or the recorder lock is momentarily held by an async effect.
    pub fn live_voice_telemetry(&self) -> Option<(f32, u64)> {
        let guard = self.recorder.try_lock().ok()?;
        let handle = guard.as_ref()?;
        Some((handle.rms_level(), handle.elapsed_ms()))
    }

    /// Synchronous live [`AudioPlaybackTelemetry`] of the inline Detail
    /// Inspector voice memo player for 60 fps scrub-bar polling; `None`
    /// while nothing is loaded, the output device failed, or the player
    /// lock is momentarily held by an async effect (a miss keeps the last
    /// known position).
    pub fn live_audio_telemetry(&self) -> Option<AudioPlaybackTelemetry> {
        let guard = self.player.try_lock().ok()?;
        guard.as_ref()?.telemetry()
    }

    /// Synchronous live preset-download poll `(artifact label, fraction
    /// 0..=1)` from the managed [`AiSupervisor`](crate::services::AiSupervisor);
    /// `None` while nothing is downloading or the supervisor lock is
    /// momentarily held by an async effect.
    pub fn live_download_progress(&self) -> Option<(String, f32)> {
        self.supervisor.live_download_progress()
    }

    /// Drop the `capture_id` registry entry only when it is still the exact
    /// `token` this job inserted: a rapid re-process inserts a fresh
    /// `Arc<AtomicBool>` under the same id, and an older job finishing must
    /// never evict the newer token — that would turn the new job's Stop click
    /// into a silent no-op while its pipeline keeps running.
    async fn remove_job_if_same(&self, capture_id: &str, token: &Arc<AtomicBool>) {
        let mut jobs = self.jobs.lock().await;
        if jobs
            .get(capture_id)
            .is_some_and(|entry| Arc::ptr_eq(entry, token))
        {
            jobs.remove(capture_id);
        }
    }

    /// Execute one media [`CaptureEffect`] effect (screen capture, clipboard
    /// paste/probe/image capture, voice start/stop, audio playback), the native
    /// backup file picker [`BackupEffect::PickBackupFile`], or the ADR-0110
    /// recovery file dialogs, and map to an [`AppMessage`]. Foreign-family
    /// effects return `None`.
    pub async fn execute_media(self, effect: AppEffect) -> Option<AppMessage> {
        let effect = match effect {
            AppEffect::Capture(effect) => effect,
            AppEffect::OpenExternalUrl(url) => {
                if let Err(err) = open_external_url(&url) {
                    tracing::warn!(%err, "failed to open external URL");
                }
                return None;
            }
            AppEffect::Backup(BackupEffect::PickBackupFile) => {
                let result = pick_backup_file().await;
                return Some(AppMessage::Backup(BackupMessage::BrowseBackupFileFinished(
                    result,
                )));
            }
            // ADR-0110 recovery file dialogs: native save/open for the
            // single `.essencia-key` file (the envelope never joins
            // `backup.json` — the user picks its location).
            AppEffect::PeerSync(PeerSyncEffect::PickRecoverySaveFile) => {
                let result = pick_recovery_save_file().await;
                return Some(AppMessage::PeerSync(
                    PeerSyncMessage::PeerSyncRecoverySaveFilePicked(result),
                ));
            }
            AppEffect::PeerSync(PeerSyncEffect::PickRecoveryKeyFile) => {
                let result = pick_recovery_key_file().await;
                return Some(AppMessage::PeerSync(
                    PeerSyncMessage::PeerSyncRecoveryFilePicked(result),
                ));
            }
            AppEffect::Ai(AiEffect::PickCustomModelFile { field }) => {
                let filter = match field {
                    AiCustomPathField::CustomLlmModel | AiCustomPathField::CustomMmprojModel => {
                        CustomPathFilter::GgufModel
                    }
                    AiCustomPathField::CustomWhisperModel => CustomPathFilter::WhisperModel,
                    AiCustomPathField::CustomDiarizationSegModel
                    | AiCustomPathField::CustomDiarizationEmbModel => CustomPathFilter::OnnxModel,
                    AiCustomPathField::CustomLlamaBin
                    | AiCustomPathField::CustomWhisperBin
                    | AiCustomPathField::ExternalWhisperCli => CustomPathFilter::EngineBinary,
                };
                let result = pick_custom_path_file(filter).await;
                return Some(AppMessage::Ai(AiMessage::BrowseCustomModelFileFinished {
                    field,
                    result,
                }));
            }
            _ => return None,
        };
        match effect {
            CaptureEffect::MediaCaptureScreen { seq, stem } => Some(AppMessage::Capture(
                CaptureMessage::QuickCaptureScreenReady {
                    seq,
                    result: capture_screen_file(&stem).await,
                },
            )),
            CaptureEffect::MediaPasteClipboard { seq, stem } => {
                let result = read_clipboard_media(&stem)
                    .await
                    .map(|payload| match payload {
                        crate::services::ClipboardMediaPayload::Image(path) => {
                            ClipboardAttach::Image(path)
                        }
                        crate::services::ClipboardMediaPayload::Text(text) => {
                            ClipboardAttach::Text(text)
                        }
                    });
                Some(AppMessage::Capture(
                    CaptureMessage::QuickCaptureClipboardReady { seq, result },
                ))
            }
            CaptureEffect::ProbeClipboard { seq } => {
                let result = probe_clipboard().await.map(|payload| match payload {
                    ClipboardProbePayload::Text(text) => ClipboardProbeData::Text(text),
                    ClipboardProbePayload::Image {
                        fingerprint,
                        dimensions,
                    } => ClipboardProbeData::Image {
                        fingerprint,
                        dimensions,
                    },
                });
                Some(AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
                    seq,
                    result,
                }))
            }
            CaptureEffect::CaptureClipboardImage => {
                let stem = format!("clipboard-{}", uuid::Uuid::now_v7());
                let result = read_clipboard_media(&stem)
                    .await
                    .map(|payload| match payload {
                        crate::services::ClipboardMediaPayload::Image(path) => {
                            ClipboardAttach::Image(path)
                        }
                        crate::services::ClipboardMediaPayload::Text(text) => {
                            ClipboardAttach::Text(text)
                        }
                    });
                Some(AppMessage::Capture(
                    CaptureMessage::ClipboardImageCaptured { result },
                ))
            }
            CaptureEffect::MediaStartVoice { stem } => {
                let mut slot = self.recorder.lock().await;
                if slot.is_some() {
                    return Some(AppMessage::Capture(CaptureMessage::VoiceRecordingStarted(
                        Err("voice recording already active".to_owned()),
                    )));
                }
                let started =
                    tokio::task::spawn_blocking(move || VoiceRecorderHandle::start(&stem)).await;
                match started {
                    Ok(Ok(handle)) => {
                        *slot = Some(handle);
                        Some(AppMessage::Capture(CaptureMessage::VoiceRecordingStarted(
                            Ok(()),
                        )))
                    }
                    Ok(Err(err)) => Some(AppMessage::Capture(
                        CaptureMessage::VoiceRecordingStarted(Err(err)),
                    )),
                    Err(_) => Some(AppMessage::Capture(CaptureMessage::VoiceRecordingStarted(
                        Err("voice recorder task failed".to_owned()),
                    ))),
                }
            }
            CaptureEffect::MediaStopVoice { discard } => {
                let handle = self.recorder.lock().await.take();
                let Some(handle) = handle else {
                    return Some(AppMessage::Capture(CaptureMessage::VoiceRecordingStopped {
                        result: Err("no active voice recording".to_owned()),
                        discard,
                    }));
                };
                if discard {
                    handle.cancel();
                    return Some(AppMessage::Capture(CaptureMessage::VoiceRecordingStopped {
                        result: Err("recording discarded".to_owned()),
                        discard: true,
                    }));
                }
                let stopped = tokio::task::spawn_blocking(move || handle.stop()).await;
                let result = match stopped {
                    Ok(Ok(data)) => Ok(Box::new(RecordedVoiceClip {
                        path: data.path,
                        duration_ms: data.duration_ms,
                    })),
                    Ok(Err(err)) => Err(err),
                    Err(_) => Err("voice recorder task failed".to_owned()),
                };
                Some(AppMessage::Capture(CaptureMessage::VoiceRecordingStopped {
                    result,
                    discard: false,
                }))
            }
            CaptureEffect::MediaAudioPlay { path } => {
                // Replace any previous take first so only one output stream
                // ever exists; opening runs on the blocking pool because it
                // decodes the WAV and spawns the stream worker.
                if let Some(previous) = self.player.lock().await.take() {
                    previous.stop();
                }
                let opened = tokio::task::spawn_blocking(move || open_voice_player(&path)).await;
                match opened {
                    Ok(Ok(handle)) => {
                        let duration_ms = handle.duration_ms();
                        handle.play_or_resume();
                        *self.player.lock().await = Some(handle);
                        debug!("voice memo playback started");
                        Some(AppMessage::Capture(CaptureMessage::AudioPlaybackReady(Ok(
                            duration_ms,
                        ))))
                    }
                    Ok(Err(err)) => {
                        debug!("voice memo playback failed");
                        Some(AppMessage::Capture(CaptureMessage::AudioPlaybackReady(
                            Err(err),
                        )))
                    }
                    Err(_) => Some(AppMessage::Capture(CaptureMessage::AudioPlaybackReady(
                        Err("audio player task failed".to_owned()),
                    ))),
                }
            }
            CaptureEffect::MediaAudioPause => {
                let slot = self.player.lock().await;
                if let Some(handle) = slot.as_ref() {
                    handle.pause();
                }
                None
            }
            CaptureEffect::MediaAudioResume => {
                let slot = self.player.lock().await;
                if let Some(handle) = slot.as_ref() {
                    handle.play_or_resume();
                }
                None
            }
            CaptureEffect::MediaAudioSeek { fraction } => {
                let slot = self.player.lock().await;
                if let Some(handle) = slot.as_ref() {
                    handle.seek_fraction(fraction);
                }
                None
            }
            CaptureEffect::MediaAudioStop => {
                if let Some(handle) = self.player.lock().await.take() {
                    handle.stop();
                    debug!("voice memo playback stopped");
                }
                None
            }
            CaptureEffect::MediaMeetingStart { stem } => {
                let mut slot = self.meeting_recorder.lock().await;
                if slot.is_some() {
                    return Some(AppMessage::Capture(
                        CaptureMessage::MeetingRecordingStarted(Err(
                            "meeting recording already active".to_owned(),
                        )),
                    ));
                }
                let started =
                    tokio::task::spawn_blocking(move || MeetingRecorderHandle::start(&stem)).await;
                match started {
                    Ok(Ok(handle)) => {
                        *slot = Some(handle);
                        debug!("meeting recorder started");
                        Some(AppMessage::Capture(
                            CaptureMessage::MeetingRecordingStarted(Ok(())),
                        ))
                    }
                    Ok(Err(err)) => Some(AppMessage::Capture(
                        CaptureMessage::MeetingRecordingStarted(Err(err)),
                    )),
                    Err(_) => Some(AppMessage::Capture(
                        CaptureMessage::MeetingRecordingStarted(Err(
                            "meeting recorder task failed".to_owned(),
                        )),
                    )),
                }
            }
            CaptureEffect::MediaMeetingPause => {
                if let Some(handle) = self.meeting_recorder.lock().await.as_ref() {
                    handle.pause();
                }
                None
            }
            CaptureEffect::MediaMeetingResume => {
                if let Some(handle) = self.meeting_recorder.lock().await.as_ref() {
                    handle.resume();
                }
                None
            }
            CaptureEffect::MediaMeetingStop { discard } => {
                let handle = self.meeting_recorder.lock().await.take();
                let Some(handle) = handle else {
                    return Some(AppMessage::Capture(
                        CaptureMessage::MeetingRecordingStopped {
                            result: Err("no active meeting recording".to_owned()),
                            discard,
                        },
                    ));
                };
                let stopped = tokio::task::spawn_blocking(move || {
                    if discard {
                        handle.discard();
                        Err("meeting recording discarded".to_owned())
                    } else {
                        handle.stop()
                    }
                })
                .await;
                let result = match stopped {
                    Ok(Ok(data)) => Ok(Box::new(RecordedVoiceClip {
                        path: data.path,
                        duration_ms: data.duration_ms,
                    })),
                    Ok(Err(err)) => Err(err),
                    Err(_) => Err("meeting recorder task failed".to_owned()),
                };
                debug!(discard, "meeting recording stopped");
                Some(AppMessage::Capture(
                    CaptureMessage::MeetingRecordingStopped { result, discard },
                ))
            }
            CaptureEffect::MediaAudioPlayAt {
                path,
                start_position_ms,
                auto_play,
            } => {
                // Marker-seek open: the worker seeds the cursor at
                // `start_position_ms` (the seek-on-open race fix). A
                // seek-only tap (`auto_play = false`) opens the memo paused
                // at the seed — no output until an explicit resume.
                if let Some(previous) = self.player.lock().await.take() {
                    previous.stop();
                }
                let opened = tokio::task::spawn_blocking(move || {
                    open_voice_player_at(&path, start_position_ms)
                })
                .await;
                match opened {
                    Ok(Ok(handle)) => {
                        let duration_ms = handle.duration_ms();
                        if auto_play {
                            handle.play_or_resume();
                        }
                        *self.player.lock().await = Some(handle);
                        debug!(
                            start_position_ms,
                            auto_play, "voice memo opened at position"
                        );
                        Some(AppMessage::Capture(CaptureMessage::AudioPlaybackReady(Ok(
                            duration_ms,
                        ))))
                    }
                    Ok(Err(err)) => {
                        debug!("voice memo playback failed");
                        Some(AppMessage::Capture(CaptureMessage::AudioPlaybackReady(
                            Err(err),
                        )))
                    }
                    Err(_) => Some(AppMessage::Capture(CaptureMessage::AudioPlaybackReady(
                        Err("audio player task failed".to_owned()),
                    ))),
                }
            }
            CaptureEffect::MediaAudioSeekMs { position_ms } => {
                let slot = self.player.lock().await;
                if let Some(handle) = slot.as_ref() {
                    handle.seek_ms(position_ms);
                }
                None
            }
            _ => None,
        }
    }

    /// Execute one [`AiEffect`] effect (capture pipeline processing,
    /// endpoint health probe) and map to an [`AppMessage`]. Foreign-family
    /// effects return `None`.
    pub async fn execute_ai(
        self,
        effect: AppEffect,
        store: Option<super::StoreRuntime>,
    ) -> Option<AppMessage> {
        let AppEffect::Ai(effect) = effect else {
            return None;
        };
        match effect {
            AiEffect::AiProcessCapture {
                capture_id,
                text,
                image_path,
                audio_path,
                config,
                managed,
                is_meeting,
                existing_transcript,
                tape_kind_default,
                tape_diarization_enabled,
            } => {
                let base = AiConfig::from(&*config);
                // Managed mode launches engines on demand before the
                // pipeline runs; any failure (missing binaries or models)
                // falls back gracefully to the base endpoints, which then
                // hit the pipeline's offline chrono fallback.
                let needs_audio = audio_path.is_some()
                    && existing_transcript
                        .as_deref()
                        .is_none_or(|t| t.trim().is_empty());
                let effective = match self
                    .supervisor
                    .ensure_engines_for_capture(
                        &ManagedAiConfig::from(&*managed),
                        &base,
                        needs_audio,
                    )
                    .await
                {
                    Ok(effective) => effective,
                    Err(err) => {
                        debug!(error = %err, "managed engines unavailable — using base endpoints");
                        base
                    }
                };
                let pipeline = CapturePipeline::Local(LocalAiProcessor { config: effective });
                let _in_flight = self.supervisor.begin_inference();
                // Cooperative cancellation: this job owns one shared flag.
                // A Stop click flips it, the pipeline bails at its next stage
                // boundary, and the post-run check below discards the late
                // output before it can ever become an `AiCaptureProcessed`.
                let cancel = Arc::new(AtomicBool::new(false));
                self.jobs
                    .lock()
                    .await
                    .insert(capture_id.clone(), Arc::clone(&cancel));
                // Live stage progress: the pipeline reports `(stage, done,
                // total)` per transcription window and Map/Reduce step, and
                // the inspector telemetry strip polls it per frame. The
                // entry dies with the job token below.
                let progress_sink = Arc::clone(&self.progress);
                let progress_id = capture_id.clone();
                let progress: Arc<dyn Fn(&'static str, u64, u64) + Send + Sync> =
                    Arc::new(move |stage, completed, total| {
                        if let Ok(mut guard) = progress_sink.try_lock() {
                            guard.insert(progress_id.clone(), (stage.to_owned(), completed, total));
                        }
                    });
                let tape_kind_override = match tape_kind_default {
                    super::domain::TapeKindPreference::Auto => None,
                    super::domain::TapeKindPreference::Meeting => {
                        Some(crate::services::TapeKind::Meeting)
                    }
                    super::domain::TapeKindPreference::Lecture => {
                        Some(crate::services::TapeKind::Lecture)
                    }
                    super::domain::TapeKindPreference::Interview => {
                        Some(crate::services::TapeKind::Interview)
                    }
                    super::domain::TapeKindPreference::General => {
                        Some(crate::services::TapeKind::General)
                    }
                };
                let speaker_profiles = if tape_diarization_enabled
                    && is_meeting
                    && audio_path.is_some()
                {
                    match store.as_ref() {
                        Some(rt) => match rt.store_arc().await {
                            Ok(st) => st
                                .list_speaker_profiles()
                                .await
                                .unwrap_or_default()
                                .into_iter()
                                .filter_map(|p| {
                                    let embedding =
                                        crate::services::core::diarization::decode_embedding(
                                            &p.embedding_blob,
                                        )
                                        .ok()?;
                                    Some(crate::services::core::diarization::SpeakerProfileRef {
                                        id: p.id,
                                        display_name: p.display_name,
                                        is_self: p.is_self,
                                        embedding,
                                        sample_count: p.sample_count,
                                    })
                                })
                                .collect(),
                            Err(_) => Vec::new(),
                        },
                        None => Vec::new(),
                    }
                } else {
                    Vec::new()
                };
                let diarization_model_paths = if tape_diarization_enabled && is_meeting {
                    crate::services::resolve_diarization_model_paths(
                        &ManagedAiConfig::from(&*managed),
                        &crate::services::default_models_dir(),
                    )
                    .ok()
                    .flatten()
                } else {
                    None
                };
                let output = pipeline
                    .process(CapturePipelineInput {
                        capture_id,
                        text,
                        image_path,
                        audio_path,
                        cancellation: Some(Arc::clone(&cancel)),
                        is_meeting,
                        existing_transcript,
                        progress: Some(progress),
                        tape_kind_override,
                        tape_diarization_enabled,
                        diarization_model_paths,
                        speaker_profiles,
                    })
                    .await;
                // Only remove the entry when it is still this job's token:
                // a re-process that started under the same capture id has
                // already replaced it with a newer flag, and evicting that
                // would make its Stop click a silent no-op.
                self.remove_job_if_same(output.capture_id.as_str(), &cancel)
                    .await;
                self.progress
                    .lock()
                    .await
                    .remove(output.capture_id.as_str());
                if cancel.load(Ordering::Acquire) {
                    debug!("cancelled AI job produced late output — discarded");
                    return None;
                }
                Some(AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(
                    AiProcessedCapture::from(output),
                ))))
            }
            AiEffect::AiCancelProcessing { capture_id } => {
                // Flip the job's shared flag (if it is still tracked): the
                // pipeline observes it at its next stage boundary and the
                // runtime discards whatever late output it produces. An
                // untracked id (job never started or already finished) is a
                // no-op — the handler already reset the persisted status.
                if let Some(cancel) = self.jobs.lock().await.remove(&capture_id) {
                    cancel.store(true, Ordering::Release);
                    self.progress.lock().await.remove(&capture_id);
                    debug!(capture_id = %capture_id, "AI processing cancellation requested");
                }
                None
            }
            AiEffect::AiCancelTapeAsk => {
                if let Some(flag) = self.tape_ask_cancel.lock().await.take() {
                    flag.store(true, Ordering::SeqCst);
                    debug!("tape ask cancellation requested");
                }
                None
            }
            AiEffect::AiAskTape {
                capture_id,
                seq,
                question,
                prior_turns,
                config,
                managed,
            } => {
                let cancel = Arc::new(AtomicBool::new(false));
                {
                    let mut slot = self.tape_ask_cancel.lock().await;
                    if let Some(prev) = slot.replace(Arc::clone(&cancel)) {
                        prev.store(true, Ordering::SeqCst);
                    }
                }
                let prompt = match store {
                    Some(store_rt) => match store_rt.store_arc().await {
                        Ok(st) => st
                            .build_tape_ask_prompt(&capture_id, &question, &prior_turns, 6_400)
                            .await
                            .map_err(|err| err.to_string()),
                        Err(err) => Err(err),
                    },
                    None => Err("workspace store is not available".to_owned()),
                };
                let prompt = match prompt {
                    Ok(prompt) => prompt,
                    Err(err) => {
                        let mut slot = self.tape_ask_cancel.lock().await;
                        if slot.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &cancel)) {
                            *slot = None;
                        }
                        if cancel.load(Ordering::SeqCst) {
                            return None;
                        }
                        return Some(AppMessage::Ai(AiMessage::TapeAskFinished {
                            capture_id,
                            seq,
                            result: Err(err),
                        }));
                    }
                };
                let base = AiConfig::from(&*config);
                let effective = match self
                    .supervisor
                    .ensure_engines_for_capture(&ManagedAiConfig::from(&*managed), &base, false)
                    .await
                {
                    Ok(effective) => effective,
                    Err(err) => {
                        debug!(error = %err, "managed engines unavailable for tape ask — using base endpoint");
                        base
                    }
                };
                let _in_flight = self.supervisor.begin_inference();
                let res = crate::services::complete_tape_ask(
                    &effective,
                    &prompt.system_prompt,
                    &prompt.user_prompt,
                    Some(&cancel),
                )
                .await;
                {
                    let mut slot = self.tape_ask_cancel.lock().await;
                    if slot.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &cancel)) {
                        *slot = None;
                    }
                }
                if cancel.load(Ordering::SeqCst) {
                    return None;
                }
                Some(AppMessage::Ai(AiMessage::TapeAskFinished {
                    capture_id,
                    seq,
                    result: res.map_err(|err| err.to_string()),
                }))
            }
            AiEffect::AiCheckHealth { config } => {
                let status = check_ai_health(&AiConfig::from(&*config)).await;
                Some(AppMessage::Ai(AiMessage::AiHealthChecked(Ok(Box::new(
                    AiHealthData::from(status),
                )))))
            }
            AiEffect::AiRefreshManagedStatus { config } => {
                let snapshot = self
                    .supervisor
                    .inspect_status(&ManagedAiConfig::from(&*config))
                    .await;
                Some(AppMessage::Ai(AiMessage::AiManagedStatusLoaded(Box::new(
                    ManagedAiStatusData::from(snapshot),
                ))))
            }
            AiEffect::AiDownloadPreset {
                preset,
                custom_llama_bin,
                custom_whisper_bin,
            } => Some(AppMessage::Ai(AiMessage::AiDownloadCompleted(
                self.supervisor
                    .download_preset(
                        preset,
                        custom_llama_bin.as_deref(),
                        custom_whisper_bin.as_deref(),
                    )
                    .await,
            ))),
            AiEffect::AiCancelDownload => {
                self.supervisor.cancel_download();
                None
            }
            AiEffect::AiDownloadDiarizationModels => {
                Some(AppMessage::DiarizationDownloadCompleted(
                    self.supervisor.download_diarization_models().await,
                ))
            }
            AiEffect::AiDeleteDiarizationModels => Some(AppMessage::DiarizationDeleteCompleted(
                self.supervisor.delete_diarization_models().await,
            )),
            AiEffect::AiDeletePreset { preset } => Some(AppMessage::Ai(
                AiMessage::AiDownloadCompleted(self.supervisor.delete_preset(preset).await),
            )),
            AiEffect::AiStartManaged { managed, base } => {
                let managed_cfg = ManagedAiConfig::from(&*managed);
                match self
                    .supervisor
                    .ensure_engines_for_capture(&managed_cfg, &AiConfig::from(&*base), false)
                    .await
                {
                    Ok(_) => {
                        let snapshot = self.supervisor.inspect_status(&managed_cfg).await;
                        Some(AppMessage::Ai(AiMessage::AiManagedStatusLoaded(Box::new(
                            ManagedAiStatusData::from(snapshot),
                        ))))
                    }
                    Err(err) => Some(AppMessage::Ai(AiMessage::AiDownloadCompleted(Err(err)))),
                }
            }
            AiEffect::AiStopManaged { config } => {
                self.supervisor.stop_all().await;
                let snapshot = self
                    .supervisor
                    .inspect_status(&ManagedAiConfig::from(&*config))
                    .await;
                Some(AppMessage::Ai(AiMessage::AiManagedStatusLoaded(Box::new(
                    ManagedAiStatusData::from(snapshot),
                ))))
            }
            AiEffect::AiSetKeepWarm { enabled } => {
                // Mirrors the Settings toggle into the live supervisor: a
                // ticking idle watcher stops at once (or re-arms when warmth
                // is switched off) without waiting for another capture.
                self.supervisor.set_keep_warm(enabled);
                debug!(keep_warm = enabled, "managed keep_warm mirrored");
                None
            }
            AiEffect::AiEnrollSelfVoice {
                candidates,
                managed,
            } => {
                let cfg = ManagedAiConfig::from(&*managed);
                let outcome =
                    tokio::task::spawn_blocking(move || enroll_self_voice(candidates, &cfg)).await;
                Some(AppMessage::SelfVoiceEnrolled(match outcome {
                    Ok(result) => result,
                    Err(err) => Err(err.to_string()),
                }))
            }
            AiEffect::AiEmbedVoiceSample { path, managed } => {
                let cfg = ManagedAiConfig::from(&*managed);
                let result =
                    tokio::task::spawn_blocking(move || embed_voice_sample(path, &cfg)).await;
                Some(AppMessage::VoiceSampleEmbedded(match result {
                    Ok(result) => result,
                    Err(err) => Err(err.to_string()),
                }))
            }
            AiEffect::AiRememberTapeSpeaker {
                capture_id,
                cluster_id,
                label,
                existing_profile_id,
                wav_path,
                turns,
                managed,
            } => {
                let cfg = ManagedAiConfig::from(&*managed);
                let result = tokio::task::spawn_blocking(move || {
                    remember_tape_voice(
                        capture_id,
                        cluster_id,
                        label,
                        existing_profile_id,
                        wav_path,
                        turns,
                        &cfg,
                    )
                })
                .await;
                Some(AppMessage::TapeVoiceRemembered(match result {
                    Ok(result) => result,
                    Err(err) => Err(err.to_string()),
                }))
            }
            _ => None,
        }
    }
}

/// Resolve the active speaker embedding model through the shared Pass 1.7
/// Built-in/custom resolver (`None` until a resolved pair exists on disk).
fn diarization_embedding_model(cfg: &ManagedAiConfig) -> Option<std::path::PathBuf> {
    crate::services::resolve_diarization_model_paths(cfg, &crate::services::default_models_dir())
        .ok()
        .flatten()
        .map(|(_seg, emb)| emb)
}

/// "Enroll from voice notes" (ADR-0011 Slice 3): one voiceprint per usable
/// candidate (>= 5 s decoded audio), then the medoid enrollment consensus.
/// Honest errors carry the exact reason — no usable notes or disagreeing
/// samples — and are never reported as a successful enrollment.
fn enroll_self_voice(
    candidates: Vec<(String, String)>,
    cfg: &ManagedAiConfig,
) -> Result<SelfVoiceEnrollOutcome, String> {
    use crate::services::core::diarization::{
        EnrollmentCandidate, encode_embedding, select_enrollment_centroid,
    };
    let emb_model = diarization_embedding_model(cfg)
        .ok_or_else(|| "Install speaker models in Local Models.".to_owned())?;
    let mut enrolled: Vec<EnrollmentCandidate> = Vec::new();
    let mut usable = 0usize;
    for (capture_id, wav_path) in &candidates {
        let path = Path::new(wav_path);
        if wav_duration_secs(path).unwrap_or(0.0) < 5.0 {
            continue;
        }
        usable += 1;
        if let Ok(embedding) = extract_voiceprint(&emb_model, path) {
            enrolled.push(EnrollmentCandidate {
                embedding,
                capture_id: capture_id.clone(),
            });
        }
    }
    if usable == 0 {
        return Err("No voice notes of 5 seconds or more yet. Record a sample instead.".to_owned());
    }
    let consensus = select_enrollment_centroid(&enrolled, None)
        .ok_or_else(|| "The samples disagree. Record a new sample.".to_owned())?;
    let embedding_bytes = encode_embedding(&consensus.centroid).map_err(|err| err.to_string())?;
    Ok(SelfVoiceEnrollOutcome {
        embedding_bytes,
        inliers: consensus.inlier_count as u32,
        total: enrolled.len() as u32,
        skipped: consensus.skipped_count as u32,
    })
}

/// 10-second sample voiceprint: the single-use WAV is deleted whatever the
/// outcome (mobile parity); the encoded centroid bytes feed the self-profile
/// save.
fn embed_voice_sample(path: String, cfg: &ManagedAiConfig) -> Result<Vec<u8>, String> {
    use crate::services::core::diarization::encode_embedding;
    let emb_model = diarization_embedding_model(cfg)
        .ok_or_else(|| "Install speaker models in Local Models.".to_owned())?;
    let wav = Path::new(&path);
    let result = extract_voiceprint(&emb_model, wav);
    let _ = std::fs::remove_file(wav);
    let embedding = result?;
    encode_embedding(&embedding).map_err(|err| err.to_string())
}

/// "Remember this voice": one cluster voiceprint from the tape over the
/// cluster's segment turns; the label becomes the profile display name.
fn remember_tape_voice(
    capture_id: String,
    cluster_id: u32,
    label: String,
    existing_profile_id: Option<String>,
    wav_path: String,
    turns: Vec<(u64, u64)>,
    cfg: &ManagedAiConfig,
) -> Result<TapeVoiceSample, String> {
    use crate::services::core::diarization::{SpeakerTurn, encode_embedding};
    let emb_model = diarization_embedding_model(cfg)
        .ok_or_else(|| "Install speaker models in Local Models.".to_owned())?;
    let speaker_turns: Vec<SpeakerTurn> = turns
        .into_iter()
        .map(|(start_ms, end_ms)| SpeakerTurn {
            start_ms,
            end_ms,
            cluster_id,
        })
        .collect();
    let embedding = extract_cluster_voiceprint(&emb_model, Path::new(&wav_path), &speaker_turns)?;
    let embedding_bytes = encode_embedding(&embedding).map_err(|err| err.to_string())?;
    Ok(TapeVoiceSample {
        capture_id,
        cluster_id,
        label,
        existing_profile_id,
        embedding_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::{AiEffect, AiRuntime, AppEffect, ManagedAiConfig};
    use crate::app::ManagedAiConfigData;
    use crate::services::ModelPreset;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    /// The Stop gate's runtime half: `AiCancelProcessing` flips the tracked
    /// job's shared `Arc<AtomicBool>` (the pipeline checks it at its next
    /// stage boundary) and drops the registry entry. An untracked id is a
    /// no-op — the handler already reset the persisted status.
    #[tokio::test]
    async fn cancel_processing_effect_flips_the_tracked_job_flag() {
        let runtime = AiRuntime::new();
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        runtime
            .jobs
            .lock()
            .await
            .insert("cap-x".to_owned(), Arc::clone(&flag));

        let message = runtime
            .clone()
            .execute_ai(
                AppEffect::Ai(AiEffect::AiCancelProcessing {
                    capture_id: "cap-x".to_owned(),
                }),
                None,
            )
            .await;

        assert!(message.is_none(), "cancellation emits no app message");
        assert!(
            flag.load(Ordering::Acquire),
            "the shared job flag flips immediately"
        );
        assert!(
            runtime.jobs.lock().await.is_empty(),
            "the registry entry is dropped after cancellation"
        );

        // Unknown ids stay harmless.
        let message = runtime
            .clone()
            .execute_ai(
                AppEffect::Ai(AiEffect::AiCancelProcessing {
                    capture_id: "cap-unknown".to_owned(),
                }),
                None,
            )
            .await;
        assert!(message.is_none());
    }

    /// The re-process eviction race: while an older job is still running, a
    /// fresh job for the same capture id replaces the registry entry with a
    /// newer `Arc<AtomicBool>`. The older job finishing must leave the newer
    /// token untouched (otherwise its Stop click becomes a silent no-op),
    /// and only a matching token is removed.
    #[tokio::test]
    async fn remove_job_if_same_leaves_a_newer_arc_untouched() {
        let runtime = AiRuntime::new();
        let old = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fresh = Arc::new(std::sync::atomic::AtomicBool::new(false));
        runtime
            .jobs
            .lock()
            .await
            .insert("cap-x".to_owned(), Arc::clone(&old));
        // The re-process overwrites the entry with the newer token.
        runtime
            .jobs
            .lock()
            .await
            .insert("cap-x".to_owned(), Arc::clone(&fresh));

        // The stale job finishes first: its token no longer matches.
        runtime.remove_job_if_same("cap-x", &old).await;
        assert!(
            Arc::ptr_eq(
                runtime
                    .jobs
                    .lock()
                    .await
                    .get("cap-x")
                    .expect("newer job stays tracked"),
                &fresh
            ),
            "a stale job must never evict the newer Arc for the same capture id"
        );

        // The current job finishes: the matching token is removed.
        runtime.remove_job_if_same("cap-x", &fresh).await;
        assert!(
            runtime.jobs.lock().await.is_empty(),
            "the matching token is removed"
        );

        // An untracked id stays a no-op.
        runtime.remove_job_if_same("cap-unknown", &fresh).await;
        assert!(runtime.jobs.lock().await.is_empty());
    }

    /// Toggling `keep_warm` in Settings dispatches `AppEffect::AiSetKeepWarm`;
    /// it must mirror into the live [`AiSupervisor`](crate::services::AiSupervisor)
    /// right away — an idle watcher already ticking has to stop without
    /// waiting for the next capture to sync the flag.
    #[tokio::test]
    async fn keep_warm_effect_syncs_the_supervisor_immediately() {
        let runtime = AiRuntime::new();
        assert!(
            !runtime.supervisor.keep_warm_enabled(),
            "a fresh supervisor starts un-warmed"
        );
        let message = runtime
            .clone()
            .execute_ai(
                AppEffect::Ai(AiEffect::AiSetKeepWarm { enabled: true }),
                None,
            )
            .await;
        assert!(
            message.is_none(),
            "mirroring keep_warm emits no app message"
        );
        assert!(
            runtime.supervisor.keep_warm_enabled(),
            "the toggle reaches the live supervisor without a capture"
        );
    }

    /// The app-domain config crosses into the `AiSupervisor` by value:
    /// a Custom-preset whisper.cpp GGML `.bin` set in Settings -> Local AI
    /// must reach `ManagedAiConfig::custom_whisper_model`, since
    /// `ensure_engines_for_capture` and `inspect_status` receive exactly
    /// this mapped config.
    #[test]
    fn managed_config_data_maps_custom_whisper_into_supervisor_config() {
        let data = ManagedAiConfigData {
            preset: ModelPreset::Custom,
            custom_whisper_model: Some("/home/user/models/whisper.ggml.bin".to_owned()),
            ..ManagedAiConfigData::default()
        };
        let cfg = ManagedAiConfig::from(&data);
        assert_eq!(
            cfg.custom_whisper_model.as_deref(),
            Some("/home/user/models/whisper.ggml.bin")
        );
    }
}
