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
    AiConfig, CapturePipeline, CapturePipelineInput, CaptureProcessor, LocalAiProcessor,
    VoiceRecorderHandle, capture_screen_file, check_ai_health, read_clipboard_media,
};

use super::domain::{AiHealthData, AiProcessedCapture, ClipboardAttach, RecordedVoiceClip};
use super::{AppEffect, AppMessage, EffectFamily};

/// Opaque async handle bridging Media/AI [`AppEffect`]s to the service-layer
/// capture facade and Local AI pipeline. The active [`VoiceRecorderHandle`]
/// lives behind `Arc<Mutex<Option<_>>>` so every clone shares one recorder
/// and [`AiRuntime::live_voice_telemetry`] can poll it synchronously.
#[derive(Clone)]
pub struct AiRuntime {
    recorder: Arc<Mutex<Option<VoiceRecorderHandle>>>,
}

impl std::fmt::Debug for AiRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let recording = self
            .recorder
            .try_lock()
            .map(|slot| slot.is_some())
            .unwrap_or(false);
        f.debug_struct("AiRuntime")
            .field("recording", &recording)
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
            // Store/MCP/AI effects were filtered by the `EffectFamily::Media`
            // gate above; an exhaustive match with NO `_ =>` catch-all keeps
            // a future variant a compile error until it is routed.
            AppEffect::StoreSearch { .. }
            | AppEffect::StoreSaveCapture { .. }
            | AppEffect::StoreSaveTask { .. }
            | AppEffect::StoreToggleTask { .. }
            | AppEffect::StoreDeleteCapture { .. }
            | AppEffect::StoreDeleteTask { .. }
            | AppEffect::StoreDeleteCollection { .. }
            | AppEffect::StoreSaveCollection { .. }
            | AppEffect::StoreToggleCollectionMembership { .. }
            | AppEffect::StoreSaveTheme { .. }
            | AppEffect::StoreSaveExtraDark { .. }
            | AppEffect::StoreSaveSidebarMode { .. }
            | AppEffect::StoreSaveReducedMotion { .. }
            | AppEffect::StoreSaveAiConfig { .. }
            | AppEffect::StoreClearWorkspace
            | AppEffect::StoreResetSampleData
            | AppEffect::StoreReloadWorkspace
            | AppEffect::AiProcessCapture { .. }
            | AppEffect::AiCheckHealth { .. }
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
            | AppEffect::McpDeleteTodo { .. } => unreachable!("checked by EffectFamily::Media"),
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
            } => {
                let pipeline = CapturePipeline::Local(LocalAiProcessor {
                    config: AiConfig::from(&*config),
                });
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
            // Media/Store/MCP effects were filtered by the `EffectFamily::Ai`
            // gate above; the exhaustive or-pattern keeps a future variant a
            // compile error until it is routed.
            AppEffect::MediaCaptureScreen { .. }
            | AppEffect::MediaPasteClipboard { .. }
            | AppEffect::MediaStartVoice { .. }
            | AppEffect::MediaStopVoice { .. }
            | AppEffect::StoreSearch { .. }
            | AppEffect::StoreSaveCapture { .. }
            | AppEffect::StoreSaveTask { .. }
            | AppEffect::StoreToggleTask { .. }
            | AppEffect::StoreDeleteCapture { .. }
            | AppEffect::StoreDeleteTask { .. }
            | AppEffect::StoreDeleteCollection { .. }
            | AppEffect::StoreSaveCollection { .. }
            | AppEffect::StoreToggleCollectionMembership { .. }
            | AppEffect::StoreSaveTheme { .. }
            | AppEffect::StoreSaveExtraDark { .. }
            | AppEffect::StoreSaveSidebarMode { .. }
            | AppEffect::StoreSaveReducedMotion { .. }
            | AppEffect::StoreSaveAiConfig { .. }
            | AppEffect::StoreClearWorkspace
            | AppEffect::StoreResetSampleData
            | AppEffect::StoreReloadWorkspace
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
            | AppEffect::McpDeleteTodo { .. } => unreachable!("checked by EffectFamily::Ai"),
        }
    }
}
