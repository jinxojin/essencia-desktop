//! Layer 1 — in-app and OS global hotkey messages.

use super::super::*;

/// On macOS, translate `Cmd` (`command`) chords without `super_key` into
/// `Super` chords so global shortcut validation accepts native Cmd bindings
/// while keeping `Ctrl` rejected on Linux and Windows.
pub fn normalize_global_rebind_combo(combo: HotkeyCombo, is_macos: bool) -> HotkeyCombo {
    if is_macos && combo.command && !combo.super_key {
        HotkeyCombo {
            command: false,
            super_key: true,
            ..combo
        }
    } else {
        combo
    }
}

pub(super) fn update(state: &mut AppState, message: HotkeyMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        HotkeyMessage::BeginHotkeyRebind(action) => {
            // Exactly one rebind capture may be live at a time: starting an
            // in-app rebind cancels a pending global rebind and vice versa.
            state.hotkey_rebind.rebinding_global_hotkey = None;
            state.hotkey_rebind.global_hotkey_rebind_feedback = None;
            state.hotkey_rebind.rebinding_hotkey = Some(action);
            state.hotkey_rebind.hotkey_rebind_feedback = None;
        }
        HotkeyMessage::HotkeyCandidate { combo } => {
            let Some(action) = state.hotkey_rebind.rebinding_hotkey else {
                return effects;
            };
            match combo.validate() {
                Err(reason) => {
                    // Reserved or modifier-less combos: stay in rebind mode
                    // and surface the rejection copy on the row.
                    state.hotkey_rebind.hotkey_rebind_feedback = Some(reason);
                }
                Ok(()) => {
                    if let Some(other) = state.hotkey_bindings.find_conflict(&combo, action) {
                        state.hotkey_rebind.hotkey_rebind_feedback = Some(format!(
                            "{} is already bound to {} — pick another combo.",
                            combo.label(),
                            other.label(),
                        ));
                    } else {
                        state.hotkey_bindings.set(action, combo);
                        state.hotkey_rebind.rebinding_hotkey = None;
                        state.hotkey_rebind.hotkey_rebind_feedback = None;
                        effects.push(AppEffect::Hotkey(HotkeyEffect::StoreSaveHotkeys {
                            bindings: state.hotkey_bindings.encode(),
                        }));
                    }
                }
            }
        }
        HotkeyMessage::ResetHotkeyBindings => {
            state.hotkey_bindings = HotkeyBindings::default();
            state.hotkey_rebind.rebinding_hotkey = None;
            state.hotkey_rebind.hotkey_rebind_feedback = None;
            effects.push(AppEffect::Hotkey(HotkeyEffect::StoreSaveHotkeys {
                bindings: state.hotkey_bindings.encode(),
            }));
        }
        HotkeyMessage::BeginGlobalHotkeyRebind(action) => {
            // Mutually exclusive with in-app rebind capture, same as the
            // in-app begin path mirrored above.
            state.hotkey_rebind.rebinding_hotkey = None;
            state.hotkey_rebind.hotkey_rebind_feedback = None;
            state.hotkey_rebind.rebinding_global_hotkey = Some(action);
            state.hotkey_rebind.global_hotkey_rebind_feedback = None;
        }
        HotkeyMessage::CommitGlobalHotkeyRebind { combo } => {
            let Some(action) = state.hotkey_rebind.rebinding_global_hotkey else {
                return effects;
            };
            let combo = normalize_global_rebind_combo(combo, cfg!(target_os = "macos"));
            match GlobalHotkeyBindings::validate_combo(&combo) {
                Err(reason) => {
                    // Not Super-led, Ctrl-bearing, bare, or reserved: stay
                    // in capture mode and show the rejection copy on the row.
                    state.hotkey_rebind.global_hotkey_rebind_feedback = Some(reason);
                }
                Ok(()) => {
                    if let Some(other) = state.global_hotkey_bindings.find_conflict(&combo, action)
                    {
                        state.hotkey_rebind.global_hotkey_rebind_feedback = Some(format!(
                            "{} is already bound to {} — pick another combo.",
                            combo.label(),
                            other.label(),
                        ));
                    } else {
                        state.global_hotkey_bindings.set(action, combo);
                        state.hotkey_rebind.rebinding_global_hotkey = None;
                        state.hotkey_rebind.global_hotkey_rebind_feedback = None;
                        effects.push(AppEffect::Hotkey(HotkeyEffect::StoreSaveGlobalHotkeys {
                            bindings: state.global_hotkey_bindings.encode(),
                        }));
                    }
                }
            }
        }
        HotkeyMessage::CancelGlobalHotkeyRebind => {
            state.hotkey_rebind.rebinding_global_hotkey = None;
            state.hotkey_rebind.global_hotkey_rebind_feedback = None;
        }
        HotkeyMessage::ResetGlobalHotkeyBindings => {
            state.global_hotkey_bindings = GlobalHotkeyBindings::default();
            state.hotkey_rebind.rebinding_global_hotkey = None;
            state.hotkey_rebind.global_hotkey_rebind_feedback = None;
            effects.push(AppEffect::Hotkey(HotkeyEffect::StoreSaveGlobalHotkeys {
                bindings: state.global_hotkey_bindings.encode(),
            }));
        }
        HotkeyMessage::GlobalHotkeyStatusUpdated(status) => {
            state.global_hotkey_status = status;
        }
        HotkeyMessage::OpenGlobalShortcutPortal => {
            effects.push(AppEffect::Hotkey(HotkeyEffect::OpenGlobalShortcutPortal));
        }
        HotkeyMessage::ApplyNiriGlobalHotkeys => {
            effects.push(AppEffect::Hotkey(HotkeyEffect::ApplyNiriGlobalHotkeys {
                bindings: state.global_hotkey_bindings.encode(),
            }));
        }
        HotkeyMessage::NiriConfigApplied { applied, detail } => {
            state.hotkey_rebind.global_hotkey_rebind_feedback = Some(match (applied, detail) {
                (true, Some(detail)) => detail,
                (true, None) => "Niri global hotkey block applied — backup saved.".to_owned(),
                (false, Some(detail)) => detail,
                (false, None) => "Applying the Niri global hotkey block failed.".to_owned(),
            });
        }
        HotkeyMessage::ToggleCompositorSetup => {
            state.hotkey_rebind.compositor_setup_expanded =
                !state.hotkey_rebind.compositor_setup_expanded;
        }
    }
    effects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_normalizes_cmd_rebind_combo_to_super() {
        let cmd_alt_e = HotkeyCombo {
            command: true,
            super_key: false,
            alt: true,
            shift: false,
            key: "e".to_owned(),
        };
        let normalized = normalize_global_rebind_combo(cmd_alt_e, true);
        assert_eq!(
            normalized,
            HotkeyCombo {
                command: false,
                super_key: true,
                alt: true,
                shift: false,
                key: "e".to_owned(),
            }
        );
        assert!(GlobalHotkeyBindings::validate_combo(&normalized).is_ok());
    }

    #[test]
    fn non_macos_keeps_ctrl_rebind_combo_rejected() {
        let ctrl_alt_e = HotkeyCombo {
            command: true,
            super_key: false,
            alt: true,
            shift: false,
            key: "e".to_owned(),
        };
        let normalized = normalize_global_rebind_combo(ctrl_alt_e.clone(), false);
        assert_eq!(normalized, ctrl_alt_e);
        assert!(GlobalHotkeyBindings::validate_combo(&normalized).is_err());
    }
}
