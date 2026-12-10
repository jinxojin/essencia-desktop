//! Layer-1 IPC runtime bridge: the ONLY place the shell reaches the
//! single-instance Unix socket, so `crate::ui` never imports `services` or
//! `platform` directly. The platform types are re-exported upward verbatim
//! ([`TriggerCommand`], [`default_ipc_socket_path`], [`send_trigger`],
//! [`IpcServer`]); the app layer adds the pure [`trigger_to_app_message`]
//! mapper that turns a wire trigger into an [`AppMessage`] transition.

pub use crate::services::{IpcServer, TriggerCommand, default_ipc_socket_path, send_trigger};

use super::{AppMessage, AppState};

/// Map a global IPC trigger onto the equivalent in-app transition, gated on
/// live state so a trigger never duplicates what is already open:
///
/// * `Capture` → `EssentialKeyTapText` (screen grab + compact note bar).
/// * `Voice` → the `ToggleLongVoice` transition — the exact `Ctrl+Shift+R`
///   behavior: it starts the recording while `voice_mode` is `Idle` and
///   stops it while a long recording runs (`voice_recording`). The contract's
///   `EssentialKeyLongVoiceStart/Stop` pair is realized by this single
///   bidirectional message because the core already branches on state.
/// * `Search` → `ToggleSearch` only while Search is closed (an open Spotlight
///   stays untouched), else `None`.
/// * `Focus` → `None`: the shell only raises/focuses the window.
pub fn trigger_to_app_message(cmd: TriggerCommand, state: &AppState) -> Option<AppMessage> {
    match cmd {
        TriggerCommand::Capture => Some(AppMessage::EssentialKeyTapText),
        TriggerCommand::Voice => Some(AppMessage::ToggleLongVoice),
        TriggerCommand::Search => {
            if state.search_open {
                None
            } else {
                Some(AppMessage::ToggleSearch)
            }
        }
        TriggerCommand::Focus => None,
    }
}

/// True while a voice recording is active (hold or long mode), so callers
/// can phrase the `Voice` trigger's start/stop intent in state terms.
pub fn voice_recording(state: &AppState) -> bool {
    super::VoiceCaptureMode::Idle != state.quick_capture.voice_mode
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{VoiceCaptureMode, boot, update_with_effects};

    #[test]
    fn capture_and_voice_map_unconditionally() {
        let state = boot();
        assert_eq!(
            trigger_to_app_message(TriggerCommand::Capture, &state),
            Some(AppMessage::EssentialKeyTapText)
        );
        assert_eq!(
            trigger_to_app_message(TriggerCommand::Voice, &state),
            Some(AppMessage::ToggleLongVoice)
        );
        assert!(!voice_recording(&state));
    }

    #[test]
    fn voice_trigger_toggles_long_recording_through_the_core() {
        let mut state = boot();
        let fx = update_with_effects(&mut state, AppMessage::ToggleLongVoice);
        assert_eq!(
            state.quick_capture.voice_mode,
            VoiceCaptureMode::LongRecording
        );
        assert!(voice_recording(&state));
        assert!(!fx.is_empty(), "voice start emits the recorder effect");
        let _ = update_with_effects(&mut state, AppMessage::ToggleLongVoice);
        assert_eq!(state.quick_capture.voice_mode, VoiceCaptureMode::Idle);
        assert!(!voice_recording(&state));
    }

    #[test]
    fn search_trigger_only_opens_a_closed_spotlight() {
        let mut state = boot();
        assert_eq!(
            trigger_to_app_message(TriggerCommand::Search, &state),
            Some(AppMessage::ToggleSearch)
        );
        state.search_open = true;
        assert_eq!(trigger_to_app_message(TriggerCommand::Search, &state), None);
    }

    #[test]
    fn focus_trigger_changes_no_app_state() {
        let state = boot();
        assert_eq!(trigger_to_app_message(TriggerCommand::Focus, &state), None);
    }
}
