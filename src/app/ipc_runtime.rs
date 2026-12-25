//! Layer-1 IPC runtime bridge: the ONLY place the shell reaches the
//! single-instance Unix socket, so `crate::ui` never imports `services` or
//! `platform` directly. The platform types are re-exported upward verbatim
//! ([`TriggerCommand`], [`default_ipc_socket_path`], [`send_trigger`],
//! [`IpcServer`]); the app layer adds the pure [`trigger_to_app_message`]
//! mapper that turns a wire trigger into an [`AppMessage`] transition.

pub use crate::services::{
    IpcServer, TriggerCommand, default_ipc_socket_path, send_os_notification, send_trigger,
};
// Layer-4 global hotkey runtime vocabulary (ADR-0007), re-exported upward so
// `crate::ui` (Slice 3) drives the runtime without naming `crate::platform`.
pub use crate::services::{
    DesktopSession, GlobalHotkeyCapability, GlobalHotkeyHandle, GlobalHotkeyRuntime,
    GlobalShortcutSpec, PortalConfigOutcome, RebindOutcome, compositor_snippet,
};

use super::{
    AppMessage, AppState, CaptureMessage, GlobalHotkeyAction, GlobalHotkeyBackend,
    GlobalHotkeyBindings, GlobalHotkeyStatus, HotkeyCombo,
};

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
        TriggerCommand::Capture => Some(AppMessage::Capture(CaptureMessage::EssentialKeyTapText)),
        TriggerCommand::Voice => Some(AppMessage::Capture(CaptureMessage::ToggleLongVoice)),
        TriggerCommand::Search => {
            if state.search_overlay.search_open {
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

/// Map a global hotkey action onto the wire trigger the Layer-4 runtime
/// emits when its shortcut fires (ADR-0007: every tier feeds the same
/// `TriggerCommand` channel as the `--trigger` IPC server).
pub fn global_action_to_trigger(action: GlobalHotkeyAction) -> TriggerCommand {
    match action {
        GlobalHotkeyAction::Capture => TriggerCommand::Capture,
        GlobalHotkeyAction::Voice => TriggerCommand::Voice,
        GlobalHotkeyAction::Search => TriggerCommand::Search,
    }
}

/// Convert one validated Layer-1 global combo into a Layer-4
/// [`GlobalShortcutSpec`]. Returns `None` for combos the runtime cannot
/// express: Ctrl-bearing combos (rejected by [`GlobalHotkeyBindings`]) and
/// multi-character or non-alphanumeric main keys (named keys like `space`
/// are not valid global binds).
pub fn global_combo_to_spec(
    action: GlobalHotkeyAction,
    combo: &HotkeyCombo,
) -> Option<GlobalShortcutSpec> {
    if combo.command {
        return None;
    }
    let mut chars = combo.key.chars();
    let key = chars.next()?;
    if chars.next().is_some() || !key.is_ascii_alphanumeric() {
        return None;
    }
    Some(GlobalShortcutSpec {
        command: global_action_to_trigger(action),
        super_key: combo.super_key,
        alt: combo.alt,
        shift: combo.shift,
        key: key.to_ascii_lowercase(),
    })
}

/// Render the full global binding table as Layer-4 specs, in
/// [`GlobalHotkeyAction::ALL`] order; unexpressible combos are skipped.
pub fn global_bindings_to_specs(bindings: &GlobalHotkeyBindings) -> Vec<GlobalShortcutSpec> {
    GlobalHotkeyAction::ALL
        .into_iter()
        .filter_map(|action| global_combo_to_spec(action, bindings.combo(action)))
        .collect()
}

/// Lowercase compositor name for the Settings status detail, e.g. `niri`.
fn desktop_session_label(session: DesktopSession) -> &'static str {
    match session {
        DesktopSession::Windows => "windows",
        DesktopSession::MacOS => "macos",
        DesktopSession::Niri => "niri",
        DesktopSession::Hyprland => "hyprland",
        DesktopSession::Sway => "sway",
        DesktopSession::Kde => "kde",
        DesktopSession::Gnome => "gnome",
        DesktopSession::Cosmic => "cosmic",
        DesktopSession::WaylandOther => "wayland",
        DesktopSession::X11 => "x11",
    }
}

/// Translate the runtime-reported [`GlobalHotkeyCapability`] into the pure
/// Layer-1 [`GlobalHotkeyStatus`] shown in Settings → Hotkeys.
pub fn global_hotkey_status_from_capability(
    capability: GlobalHotkeyCapability,
) -> GlobalHotkeyStatus {
    match capability {
        GlobalHotkeyCapability::Native => GlobalHotkeyStatus {
            backend: GlobalHotkeyBackend::Native,
            detail: None,
        },
        GlobalHotkeyCapability::WaylandPortal => GlobalHotkeyStatus {
            backend: GlobalHotkeyBackend::WaylandPortal,
            detail: None,
        },
        GlobalHotkeyCapability::CompositorConfig { session } => GlobalHotkeyStatus {
            backend: GlobalHotkeyBackend::CompositorConfig,
            detail: Some(desktop_session_label(session).to_owned()),
        },
    }
}

// ---------------------------------------------------------------------------
// Live runtime bridge — Slice 3 (ADR-0007)
//
// Process-global slots for the running Layer-4 runtime, so the Layer-2
// shell can boot the manager exactly once, pump its `TriggerCommand`
// channel into the UI subscription, re-register the native binding table,
// request the portal configuration dialog, and apply the opt-in Niri
// block — without naming `crate::platform` (or tokio types) itself. Both
// slots stay empty in headless unit tests: nothing there starts a runtime,
// so the user's real compositor config is never touched from tests.
// ---------------------------------------------------------------------------

use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedReceiver;

/// Slot holding the live runtime handle (`None` until the shell boots it).
static HOTKEY_RUNTIME: Mutex<Option<Arc<GlobalHotkeyHandle>>> = Mutex::new(None);
/// Slot holding the runtime's trigger receiver, pumped through
/// [`next_hotkey_trigger`] by the Layer-2 subscription.
static HOTKEY_RX: tokio::sync::Mutex<Option<UnboundedReceiver<TriggerCommand>>> =
    tokio::sync::Mutex::const_new(None);

/// `true` once the global hotkey runtime is live in this process.
pub fn global_hotkey_runtime_running() -> bool {
    HOTKEY_RUNTIME
        .lock()
        .map(|slot| slot.is_some())
        .unwrap_or(false)
}

/// Start the Tier-1 native global hotkey runtime synchronously on the calling
/// thread (used on Windows/macOS so `GlobalHotKeyManager` is initialized on the
/// GUI main thread). Idempotent: returns the active status if already running.
pub fn try_start_native_global_hotkeys_on_main_thread(
    bindings: GlobalHotkeyBindings,
) -> Option<GlobalHotkeyStatus> {
    if let Some(handle) = HOTKEY_RUNTIME
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().cloned())
    {
        return Some(global_hotkey_status_from_capability(handle.capability()));
    }
    let mut rx_slot = HOTKEY_RX.try_lock().ok()?;
    let (capability, rx, handle) =
        GlobalHotkeyRuntime::start_native_sync(global_bindings_to_specs(&bindings))?;
    if let Ok(mut slot) = HOTKEY_RUNTIME.lock() {
        *slot = Some(Arc::new(handle));
    }
    *rx_slot = Some(rx);
    Some(global_hotkey_status_from_capability(capability))
}

/// Start the three-tier runtime for `bindings` and report its status.
/// Idempotent: once a runtime is live, later calls return the active
/// capability unchanged — a duplicate load never restarts the manager.
pub async fn start_global_hotkey_runtime(bindings: GlobalHotkeyBindings) -> GlobalHotkeyStatus {
    if let Some(handle) = HOTKEY_RUNTIME
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().cloned())
    {
        return global_hotkey_status_from_capability(handle.capability());
    }
    let (capability, rx, handle) =
        GlobalHotkeyRuntime::start(global_bindings_to_specs(&bindings)).await;
    if let Ok(mut slot) = HOTKEY_RUNTIME.lock() {
        *slot = Some(Arc::new(handle));
    }
    *HOTKEY_RX.lock().await = Some(rx);
    global_hotkey_status_from_capability(capability)
}

/// Await the next trigger from the live runtime channel. Parks (without
/// busy-spinning) until [`start_global_hotkey_runtime`] fills the receiver,
/// then yields one command per call. `None` lets the caller's stream end
/// when the runtime channel closes.
pub async fn next_hotkey_trigger() -> Option<TriggerCommand> {
    loop {
        {
            let mut guard = HOTKEY_RX.lock().await;
            if let Some(rx) = guard.as_mut() {
                return rx.recv().await;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// Re-register the binding table on the live runtime: Tier 1 re-registers
/// the native hotkeys in place; Tier 3 regenerates the snippet and, on
/// Niri, idempotently applies the managed config block. `None` when no
/// runtime is live in this window.
pub fn rebind_global_hotkeys(
    bindings: &GlobalHotkeyBindings,
) -> Option<Result<RebindOutcome, String>> {
    let handle = HOTKEY_RUNTIME.lock().ok()?.as_ref()?.clone();
    Some(handle.rebind(global_bindings_to_specs(bindings)))
}

/// Request the XDG portal's GlobalShortcuts configuration dialog
/// (Tier 2 — portal bindings stay user-owned).
pub async fn open_global_shortcut_portal() -> Result<PortalConfigOutcome, String> {
    let handle = HOTKEY_RUNTIME
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().cloned())
        .ok_or_else(|| "global hotkey runtime is not running in this window".to_owned())?;
    handle.open_portal_config().await
}

/// Live Tier-3 compositor snippet for the current binding table (the
/// Settings → Hotkeys display). `None` unless the runtime status reports a
/// snippet-capable Tier-3 compositor.
pub fn global_compositor_snippet(
    status: &GlobalHotkeyStatus,
    bindings: &GlobalHotkeyBindings,
) -> Option<String> {
    if status.backend != GlobalHotkeyBackend::CompositorConfig {
        return None;
    }
    let session = desktop_session_from_label(status.detail.as_deref()?)?;
    compositor_snippet(session, &global_bindings_to_specs(bindings))
}

/// Inverse of [`desktop_session_label`] for the runtime-reported status
/// detail string.
fn desktop_session_from_label(label: &str) -> Option<DesktopSession> {
    match label {
        "windows" => Some(DesktopSession::Windows),
        "macos" => Some(DesktopSession::MacOS),
        "niri" => Some(DesktopSession::Niri),
        "hyprland" => Some(DesktopSession::Hyprland),
        "sway" => Some(DesktopSession::Sway),
        "kde" => Some(DesktopSession::Kde),
        "gnome" => Some(DesktopSession::Gnome),
        "cosmic" => Some(DesktopSession::Cosmic),
        "wayland" => Some(DesktopSession::WaylandOther),
        "x11" => Some(DesktopSession::X11),
        _ => None,
    }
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
            Some(AppMessage::Capture(CaptureMessage::EssentialKeyTapText))
        );
        assert_eq!(
            trigger_to_app_message(TriggerCommand::Voice, &state),
            Some(AppMessage::Capture(CaptureMessage::ToggleLongVoice))
        );
        assert!(!voice_recording(&state));
    }

    #[test]
    fn voice_trigger_toggles_long_recording_through_the_core() {
        let mut state = boot();
        let fx = update_with_effects(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleLongVoice),
        );
        assert_eq!(
            state.quick_capture.voice_mode,
            VoiceCaptureMode::LongRecording
        );
        assert!(voice_recording(&state));
        assert!(!fx.is_empty(), "voice start emits the recorder effect");
        let _ = update_with_effects(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleLongVoice),
        );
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
        state.search_overlay.search_open = true;
        assert_eq!(trigger_to_app_message(TriggerCommand::Search, &state), None);
    }

    #[test]
    fn focus_trigger_changes_no_app_state() {
        let state = boot();
        assert_eq!(trigger_to_app_message(TriggerCommand::Focus, &state), None);
    }

    #[test]
    fn default_global_bindings_convert_to_runtime_specs() {
        let specs = global_bindings_to_specs(&GlobalHotkeyBindings::default());
        assert_eq!(
            specs,
            vec![
                GlobalShortcutSpec {
                    command: TriggerCommand::Capture,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: 'e',
                },
                GlobalShortcutSpec {
                    command: TriggerCommand::Voice,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: 'r',
                },
                GlobalShortcutSpec {
                    command: TriggerCommand::Search,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: 'k',
                },
            ]
        );
    }

    #[test]
    fn unexpressible_global_combos_are_skipped_not_guessed() {
        // Ctrl-bearing and multi-character keys cannot become Layer-4 specs.
        assert_eq!(
            global_combo_to_spec(
                GlobalHotkeyAction::Capture,
                &HotkeyCombo {
                    command: true,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: "e".to_owned(),
                },
            ),
            None
        );
        assert_eq!(
            global_combo_to_spec(
                GlobalHotkeyAction::Capture,
                &HotkeyCombo {
                    command: false,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: "space".to_owned(),
                },
            ),
            None
        );
        // Uppercase labels normalize to the lowercase runtime key.
        let spec = global_combo_to_spec(
            GlobalHotkeyAction::Search,
            &HotkeyCombo {
                command: false,
                super_key: true,
                alt: false,
                shift: true,
                key: "K".to_owned(),
            },
        );
        assert_eq!(spec.map(|s| s.key), Some('k'));
        assert_eq!(spec.map(|s| s.command), Some(TriggerCommand::Search));
    }

    #[test]
    fn capability_maps_to_layer1_status_labels() {
        assert_eq!(
            global_hotkey_status_from_capability(GlobalHotkeyCapability::Native).summary(),
            "Native OS hotkeys"
        );
        assert_eq!(
            global_hotkey_status_from_capability(GlobalHotkeyCapability::WaylandPortal).summary(),
            "Wayland portal"
        );
        let status =
            global_hotkey_status_from_capability(GlobalHotkeyCapability::CompositorConfig {
                session: DesktopSession::Niri,
            });
        assert_eq!(status.summary(), "Compositor config · niri");
    }

    #[test]
    fn runtime_slots_stay_inert_until_a_real_runtime_starts() {
        // Headless unit tests never boot Layer 4: nothing here can register
        // OS hotkeys or touch the user's compositor config.
        assert!(!global_hotkey_runtime_running());
        assert_eq!(
            rebind_global_hotkeys(&GlobalHotkeyBindings::default()),
            None
        );
    }

    #[test]
    fn tier3_status_maps_back_to_a_live_compositor_snippet() {
        let bindings = GlobalHotkeyBindings::default();
        let niri = GlobalHotkeyStatus {
            backend: GlobalHotkeyBackend::CompositorConfig,
            detail: Some("niri".to_owned()),
        };
        let snippet = global_compositor_snippet(&niri, &bindings).expect("niri snippet");
        assert!(snippet.contains("Super+Alt+E { spawn \"essencia\" \"--trigger\" \"capture\"; }"));
        assert!(snippet.contains("Super+Alt+R { spawn \"essencia\" \"--trigger\" \"voice\"; }"));
        assert!(snippet.contains("Super+Alt+K { spawn \"essencia\" \"--trigger\" \"search\"; }"));
        // Rebind copy flows into the snippet immediately (live generation).
        let mut rebound = bindings.clone();
        rebound.set(
            GlobalHotkeyAction::Capture,
            HotkeyCombo {
                command: false,
                super_key: true,
                alt: true,
                shift: false,
                key: "t".to_owned(),
            },
        );
        let snippet = global_compositor_snippet(&niri, &rebound).expect("rebound snippet");
        assert!(snippet.contains("Super+Alt+T { spawn \"essencia\" \"--trigger\" \"capture\"; }"));
        // Hyprland generates too; sessions without a bind format and every
        // non-Tier-3 backend yield None.
        let hyprland = GlobalHotkeyStatus {
            backend: GlobalHotkeyBackend::CompositorConfig,
            detail: Some("hyprland".to_owned()),
        };
        let snippet = global_compositor_snippet(&hyprland, &bindings).expect("hyprland snippet");
        assert!(snippet.contains("SUPER ALT, E"));
        let cosmic = GlobalHotkeyStatus {
            backend: GlobalHotkeyBackend::CompositorConfig,
            detail: Some("cosmic".to_owned()),
        };
        assert_eq!(global_compositor_snippet(&cosmic, &bindings), None);
        assert_eq!(
            global_compositor_snippet(&GlobalHotkeyStatus::default(), &bindings),
            None
        );
        assert_eq!(
            global_compositor_snippet(
                &GlobalHotkeyStatus {
                    backend: GlobalHotkeyBackend::Native,
                    detail: None,
                },
                &bindings,
            ),
            None
        );
    }
}
