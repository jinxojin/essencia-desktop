//! Layer 1 — opaque Local AI + media runtime exposed by `src/app` so Layer 2
//! (`src/ui`) can drive screen capture, clipboard paste, voice recording, and
//! the capture-intelligence pipeline through [`AppEffect`]s without ever
//! importing `crate::services`, `crate::platform`, or `crate::integrations`.
//!
//! Mirrors [`super::store_runtime`]: the handle is `Clone`, shared across
//! clones via `Arc`, and every return value is an app-domain
//! [`AppMessage`]. Media effects belong to [`EffectFamily::Media`] and AI
//! effects to [`EffectFamily::Ai`]; store and MCP effects are ignored here.
//!
//! Strict isolation: only `std`, `tokio`, and `crate::services` — never
//! `crate::platform`, `crate::integrations`, `crate::database`, or `iced`.

use std::sync::Arc;

use tokio::sync::Mutex;

use crate::services::{
    AiConfig, AudioPlaybackTelemetry, AudioPlayerHandle, CapturePipeline, CapturePipelineInput,
    CaptureProcessor, LocalAiProcessor, ManagedAiConfig, VoiceRecorderHandle, capture_screen_file,
    check_ai_health, open_voice_player, probe_clipboard_text, read_clipboard_media,
};
use tracing::debug;

use super::domain::{
    AiHealthData, AiProcessedCapture, ClipboardAttach, ManagedAiStatusData, RecordedVoiceClip,
};
use super::{AppEffect, AppMessage, EffectFamily};

/// Opaque async handle bridging Media/AI [`AppEffect`]s to the service-layer
/// capture facade and Local AI pipeline. The active [`VoiceRecorderHandle`]
/// lives behind `Arc<Mutex<Option<_>>>` so every clone shares one recorder
/// and [`AiRuntime::live_voice_telemetry`] can poll it synchronously.
#[derive(Clone)]
pub struct AiRuntime {
    recorder: Arc<Mutex<Option<VoiceRecorderHandle>>>,
    player: Arc<Mutex<Option<AudioPlayerHandle>>>,
    supervisor: crate::services::AiSupervisor,
}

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
            player: Arc::new(Mutex::new(None)),
            supervisor: crate::services::AiSupervisor::new(),
        }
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

    /// Execute one [`EffectFamily::Media`] effect (screen capture, clipboard
    /// paste, voice start/stop) and map to an [`AppMessage`]. Foreign-family
    /// effects return `None`.
    pub async fn execute_media(self, effect: AppEffect) -> Option<AppMessage> {
        if effect.family() != EffectFamily::Media {
            return None;
        }
        match effect {
            AppEffect::MediaCaptureScreen { seq, stem } => {
                Some(AppMessage::QuickCaptureScreenReady {
                    seq,
                    result: capture_screen_file(&stem).await,
                })
            }
            AppEffect::MediaPasteClipboard { seq, stem } => {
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
                Some(AppMessage::QuickCaptureClipboardReady { seq, result })
            }
            AppEffect::ProbeClipboard { seq } => Some(AppMessage::ClipboardProbeReady {
                seq,
                result: probe_clipboard_text().await,
            }),
            AppEffect::MediaStartVoice { stem } => {
                let mut slot = self.recorder.lock().await;
                if slot.is_some() {
                    return Some(AppMessage::VoiceRecordingStarted(Err(
                        "voice recording already active".to_owned(),
                    )));
                }
                let started =
                    tokio::task::spawn_blocking(move || VoiceRecorderHandle::start(&stem)).await;
                match started {
                    Ok(Ok(handle)) => {
                        *slot = Some(handle);
                        Some(AppMessage::VoiceRecordingStarted(Ok(())))
                    }
                    Ok(Err(err)) => Some(AppMessage::VoiceRecordingStarted(Err(err))),
                    Err(_) => Some(AppMessage::VoiceRecordingStarted(Err(
                        "voice recorder task failed".to_owned(),
                    ))),
                }
            }
            AppEffect::MediaStopVoice { discard } => {
                let handle = self.recorder.lock().await.take();
                let Some(handle) = handle else {
                    return Some(AppMessage::VoiceRecordingStopped {
                        result: Err("no active voice recording".to_owned()),
                        discard,
                    });
                };
                if discard {
                    handle.cancel();
                    return Some(AppMessage::VoiceRecordingStopped {
                        result: Err("recording discarded".to_owned()),
                        discard: true,
                    });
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
                Some(AppMessage::VoiceRecordingStopped {
                    result,
                    discard: false,
                })
            }
            AppEffect::MediaAudioPlay { path } => {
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
                        Some(AppMessage::AudioPlaybackReady(Ok(duration_ms)))
                    }
                    Ok(Err(err)) => {
                        debug!("voice memo playback failed");
                        Some(AppMessage::AudioPlaybackReady(Err(err)))
                    }
                    Err(_) => Some(AppMessage::AudioPlaybackReady(Err(
                        "audio player task failed".to_owned(),
                    ))),
                }
            }
            AppEffect::MediaAudioPause => {
                let slot = self.player.lock().await;
                if let Some(handle) = slot.as_ref() {
                    handle.pause();
                }
                None
            }
            AppEffect::MediaAudioResume => {
                let slot = self.player.lock().await;
                if let Some(handle) = slot.as_ref() {
                    handle.play_or_resume();
                }
                None
            }
            AppEffect::MediaAudioSeek { fraction } => {
                let slot = self.player.lock().await;
                if let Some(handle) = slot.as_ref() {
                    handle.seek_fraction(fraction);
                }
                None
            }
            AppEffect::MediaAudioStop => {
                if let Some(handle) = self.player.lock().await.take() {
                    handle.stop();
                    debug!("voice memo playback stopped");
                }
                None
            }
            // Store/MCP/AI effects were filtered by the `EffectFamily::Media`
            // gate above; an exhaustive match with NO `_ =>` catch-all keeps
            // a future variant a compile error until it is routed.
            AppEffect::StoreSearch { .. }
            | AppEffect::StoreSaveCapture { .. }
            | AppEffect::StoreSaveTask { .. }
            | AppEffect::StoreToggleTask { .. }
            | AppEffect::StoreDeleteCapture { .. }
            | AppEffect::StoreTrashCapture { .. }
            | AppEffect::StoreRestoreCapture { .. }
            | AppEffect::StorePermanentlyDeleteCapture { .. }
            | AppEffect::StoreEmptyTrash
            | AppEffect::StoreUpdateCaptureContent { .. }
            | AppEffect::StoreDeleteTask { .. }
            | AppEffect::StoreDeleteEvent { .. }
            | AppEffect::StoreDeleteCollection { .. }
            | AppEffect::StoreSaveCollection { .. }
            | AppEffect::StoreToggleCollectionMembership { .. }
            | AppEffect::StoreSaveTheme { .. }
            | AppEffect::StoreSaveExtraDark { .. }
            | AppEffect::StoreSaveSidebarMode { .. }
            | AppEffect::StoreSaveReducedMotion { .. }
            | AppEffect::StoreSaveClipboardSuggest { .. }
            | AppEffect::StoreSaveTaskReminders { .. }
            | AppEffect::StoreSaveHotkeys { .. }
            | AppEffect::StoreSaveGlobalHotkeys { .. }
            | AppEffect::StoreSaveAiConfig { .. }
            | AppEffect::StoreSaveManagedAiConfig { .. }
            | AppEffect::StoreClearWorkspace
            | AppEffect::StoreResetSampleData
            | AppEffect::StoreReloadWorkspace
            | AppEffect::StoreExportBackup { .. }
            | AppEffect::StoreImportBackup { .. }
            | AppEffect::StoreLoadPeerSyncInfo
            | AppEffect::StorePairFromCode { .. }
            | AppEffect::StoreMergeAndPairFromCode { .. }
            | AppEffect::StoreEraseAndPairFromCode { .. }
            | AppEffect::StoreUnpairDevice { .. }
            | AppEffect::StoreSyncPeersNow
            | AppEffect::StoreApplyLanFirewall { .. }
            | AppEffect::StoreRespondPairRequest { .. }
            | AppEffect::StoreSaveSyncPrefs { .. }
            | AppEffect::StoreSetLanListening { .. }
            | AppEffect::AiProcessCapture { .. }
            | AppEffect::AiCheckHealth { .. }
            | AppEffect::AiRefreshManagedStatus { .. }
            | AppEffect::AiDownloadPreset { .. }
            | AppEffect::AiCancelDownload
            | AppEffect::AiDeletePreset { .. }
            | AppEffect::AiStartManaged { .. }
            | AppEffect::AiStopManaged { .. }
            | AppEffect::AiSetKeepWarm { .. }
            | AppEffect::McpStartOAuth { .. }
            | AppEffect::McpCompleteManualCallback(_)
            | AppEffect::McpCancelOAuth
            | AppEffect::McpSyncWorkspace
            | AppEffect::McpCheckHealth
            | AppEffect::McpDisconnect
            | AppEffect::McpFetchDetail { .. }
            | AppEffect::McpFetchTranscript { .. }
            | AppEffect::McpSearchRemote { .. }
            | AppEffect::McpCreateTodo { .. }
            | AppEffect::McpToggleTodo { .. }
            | AppEffect::McpAcceptSuggestion { .. }
            | AppEffect::McpDeleteTodo { .. }
            | AppEffect::OpenGlobalShortcutPortal
            | AppEffect::ApplyNiriGlobalHotkeys { .. }
            | AppEffect::NotifyTaskDue { .. } => {
                unreachable!("checked by EffectFamily::Media")
            }
        }
    }

    /// Execute one [`EffectFamily::Ai`] effect (capture pipeline processing,
    /// endpoint health probe) and map to an [`AppMessage`]. Foreign-family
    /// effects return `None`.
    pub async fn execute_ai(self, effect: AppEffect) -> Option<AppMessage> {
        if effect.family() != EffectFamily::Ai {
            return None;
        }
        match effect {
            AppEffect::AiProcessCapture {
                capture_id,
                text,
                image_path,
                audio_path,
                config,
                managed,
            } => {
                let base = AiConfig::from(&*config);
                // Managed mode launches engines on demand before the
                // pipeline runs; any failure (missing binaries or models)
                // falls back gracefully to the base endpoints, which then
                // hit the pipeline's offline chrono fallback.
                let effective = match self
                    .supervisor
                    .ensure_engines_for_capture(
                        &ManagedAiConfig::from(&*managed),
                        &base,
                        audio_path.is_some(),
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
                let output = pipeline
                    .process(CapturePipelineInput {
                        capture_id,
                        text,
                        image_path,
                        audio_path,
                    })
                    .await;
                Some(AppMessage::AiCaptureProcessed(Box::new(
                    AiProcessedCapture::from(output),
                )))
            }
            AppEffect::AiCheckHealth { config } => {
                let status = check_ai_health(&AiConfig::from(&*config)).await;
                Some(AppMessage::AiHealthChecked(Ok(Box::new(
                    AiHealthData::from(status),
                ))))
            }
            AppEffect::AiRefreshManagedStatus { config } => {
                let snapshot = self
                    .supervisor
                    .inspect_status(&ManagedAiConfig::from(&*config))
                    .await;
                Some(AppMessage::AiManagedStatusLoaded(Box::new(
                    ManagedAiStatusData::from(snapshot),
                )))
            }
            AppEffect::AiDownloadPreset {
                preset,
                custom_llama_bin,
                custom_whisper_bin,
            } => Some(AppMessage::AiDownloadCompleted(
                self.supervisor
                    .download_preset(
                        preset,
                        custom_llama_bin.as_deref(),
                        custom_whisper_bin.as_deref(),
                    )
                    .await,
            )),
            AppEffect::AiCancelDownload => {
                self.supervisor.cancel_download();
                None
            }
            AppEffect::AiDeletePreset { preset } => Some(AppMessage::AiDownloadCompleted(
                self.supervisor.delete_preset(preset).await,
            )),
            AppEffect::AiStartManaged { managed, base } => {
                let managed_cfg = ManagedAiConfig::from(&*managed);
                match self
                    .supervisor
                    .ensure_engines_for_capture(&managed_cfg, &AiConfig::from(&*base), false)
                    .await
                {
                    Ok(_) => {
                        let snapshot = self.supervisor.inspect_status(&managed_cfg).await;
                        Some(AppMessage::AiManagedStatusLoaded(Box::new(
                            ManagedAiStatusData::from(snapshot),
                        )))
                    }
                    Err(err) => Some(AppMessage::AiDownloadCompleted(Err(err))),
                }
            }
            AppEffect::AiStopManaged { config } => {
                self.supervisor.stop_all().await;
                let snapshot = self
                    .supervisor
                    .inspect_status(&ManagedAiConfig::from(&*config))
                    .await;
                Some(AppMessage::AiManagedStatusLoaded(Box::new(
                    ManagedAiStatusData::from(snapshot),
                )))
            }
            AppEffect::AiSetKeepWarm { enabled } => {
                // Mirrors the Settings toggle into the live supervisor: a
                // ticking idle watcher stops at once (or re-arms when warmth
                // is switched off) without waiting for another capture.
                self.supervisor.set_keep_warm(enabled);
                debug!(keep_warm = enabled, "managed keep_warm mirrored");
                None
            }
            // Media/Store/MCP effects were filtered by the `EffectFamily::Ai`
            // gate above; the exhaustive or-pattern keeps a future variant a
            // compile error until it is routed.
            AppEffect::MediaCaptureScreen { .. }
            | AppEffect::MediaPasteClipboard { .. }
            | AppEffect::ProbeClipboard { .. }
            | AppEffect::MediaStartVoice { .. }
            | AppEffect::MediaStopVoice { .. }
            | AppEffect::MediaAudioPlay { .. }
            | AppEffect::MediaAudioPause
            | AppEffect::MediaAudioResume
            | AppEffect::MediaAudioSeek { .. }
            | AppEffect::MediaAudioStop
            | AppEffect::StoreSearch { .. }
            | AppEffect::StoreSaveCapture { .. }
            | AppEffect::StoreSaveTask { .. }
            | AppEffect::StoreToggleTask { .. }
            | AppEffect::StoreDeleteCapture { .. }
            | AppEffect::StoreTrashCapture { .. }
            | AppEffect::StoreRestoreCapture { .. }
            | AppEffect::StorePermanentlyDeleteCapture { .. }
            | AppEffect::StoreEmptyTrash
            | AppEffect::StoreUpdateCaptureContent { .. }
            | AppEffect::StoreDeleteTask { .. }
            | AppEffect::StoreDeleteEvent { .. }
            | AppEffect::StoreDeleteCollection { .. }
            | AppEffect::StoreSaveCollection { .. }
            | AppEffect::StoreToggleCollectionMembership { .. }
            | AppEffect::StoreSaveTheme { .. }
            | AppEffect::StoreSaveExtraDark { .. }
            | AppEffect::StoreSaveSidebarMode { .. }
            | AppEffect::StoreSaveReducedMotion { .. }
            | AppEffect::StoreSaveClipboardSuggest { .. }
            | AppEffect::StoreSaveTaskReminders { .. }
            | AppEffect::StoreSaveHotkeys { .. }
            | AppEffect::StoreSaveGlobalHotkeys { .. }
            | AppEffect::StoreSaveAiConfig { .. }
            | AppEffect::StoreClearWorkspace
            | AppEffect::StoreResetSampleData
            | AppEffect::StoreReloadWorkspace
            | AppEffect::StoreExportBackup { .. }
            | AppEffect::StoreImportBackup { .. }
            | AppEffect::StoreLoadPeerSyncInfo
            | AppEffect::StorePairFromCode { .. }
            | AppEffect::StoreMergeAndPairFromCode { .. }
            | AppEffect::StoreEraseAndPairFromCode { .. }
            | AppEffect::StoreUnpairDevice { .. }
            | AppEffect::StoreSyncPeersNow
            | AppEffect::StoreApplyLanFirewall { .. }
            | AppEffect::StoreRespondPairRequest { .. }
            | AppEffect::StoreSaveSyncPrefs { .. }
            | AppEffect::StoreSetLanListening { .. }
            | AppEffect::StoreSaveManagedAiConfig { .. }
            | AppEffect::McpStartOAuth { .. }
            | AppEffect::McpCompleteManualCallback(_)
            | AppEffect::McpCancelOAuth
            | AppEffect::McpSyncWorkspace
            | AppEffect::McpCheckHealth
            | AppEffect::McpDisconnect
            | AppEffect::McpFetchDetail { .. }
            | AppEffect::McpFetchTranscript { .. }
            | AppEffect::McpSearchRemote { .. }
            | AppEffect::McpCreateTodo { .. }
            | AppEffect::McpToggleTodo { .. }
            | AppEffect::McpAcceptSuggestion { .. }
            | AppEffect::McpDeleteTodo { .. }
            | AppEffect::OpenGlobalShortcutPortal
            | AppEffect::ApplyNiriGlobalHotkeys { .. }
            | AppEffect::NotifyTaskDue { .. } => {
                unreachable!("checked by EffectFamily::Ai")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AiRuntime, AppEffect, ManagedAiConfig};
    use crate::app::ManagedAiConfigData;
    use crate::services::ModelPreset;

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
            .execute_ai(AppEffect::AiSetKeepWarm { enabled: true })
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
