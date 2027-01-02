//! Keyboard routing for the global shell subscription.
//!
//! Maps raw `iced` keyboard events to [`UiMessage`]s WITHOUT reading app
//! state (Iced 0.14 requires subscription closures to be non-capturing):
//! Search-overlay navigation (`↑`/`↓`/`Enter`), the Quick Capture `Tab`/
//! `Shift+Tab` field cycle, `Esc` overlay close, and normalised *hotkey
//! candidates* — every `Command`/`Alt`/`Logo` (Super) combo press is emitted
//! verbatim and
//! resolved against `shell.app.hotkey_bindings` inside
//! [`crate::ui::update_shell`], which owns rebind capture, the Essential
//! Key tap/hold gesture, `Ctrl+1..=N` sidebar navigation, and dispatch.
//! Auto-repeat events skip candidate/`Esc` routing so holding a key down
//! never re-fires a shortcut, while arrow-key search navigation and the Tab
//! cycle stay repeatable for smooth key holding.
//!
//! Layer 2 code: depends on [`crate::app`], `iced`, and the sibling Layer 2
//! nav list in [`crate::ui::views`] only. This module
//! must never import `crate::database`, `crate::integrations`, or
//! `crate::services`.

use super::UiMessage;
use super::views::SIDEBAR_NAV_VIEWS;
use crate::app::{AppMessage, CaptureMessage, HotkeyCombo, HotkeyMessage, WorkspaceView};
use iced::keyboard::{Key, Modifiers, key::Named};

/// Maps Search-overlay navigation keys (state-independent — Iced 0.14
/// requires subscription closures to be non-capturing): `↓` →
/// `SearchMoveSelection(1)`, `↑` → `SearchMoveSelection(-1)`, and `Enter` →
/// `SearchActivateSelected`. Every other key maps to `None` so the keystroke
/// keeps flowing to the focused widget. The overlay gate lives in [`update`]:
/// while Search is closed both cursor messages are dropped there, so the
/// routing only ever touches state when `state.search_open` is true.
pub(super) fn search_nav_message(key: Key<&str>) -> Option<AppMessage> {
    match key {
        Key::Named(iced::keyboard::key::Named::ArrowDown) => {
            Some(AppMessage::SearchMoveSelection(1))
        }
        Key::Named(iced::keyboard::key::Named::ArrowUp) => {
            Some(AppMessage::SearchMoveSelection(-1))
        }
        Key::Named(iced::keyboard::key::Named::Enter) => Some(AppMessage::SearchActivateSelected),
        _ => None,
    }
}

/// Maps the `Tab` key to the Quick Capture field cycle (state-independent —
/// Iced 0.14 requires subscription closures to be non-capturing): `Tab` →
/// `QuickCaptureCycleField { reverse: false }`, `Shift+Tab` →
/// `QuickCaptureCycleField { reverse: true }`. Command-modified `Tab` and every
/// other key map to `None` so the keystroke keeps flowing to the focused
/// widget. The gate lives in [`update`]: while Quick Capture is CLOSED the
/// message falls back to the shell's native focus cycle
/// ([`crate::ui::focus_cycle_task`]), so plain `Tab` traverses focusable
/// widgets everywhere else.
pub(super) fn quick_capture_tab_message(
    key: Key<&str>,
    modifiers: Modifiers,
) -> Option<AppMessage> {
    match key {
        Key::Named(iced::keyboard::key::Named::Tab) if !modifiers.command() => Some(
            AppMessage::Capture(CaptureMessage::QuickCaptureCycleField {
                reverse: modifiers.shift(),
            }),
        ),
        _ => None,
    }
}

/// Normalises a logical key into the lowercase label stored inside
/// [`HotkeyCombo`]: single characters lowercased (`N` → `n`, `,` stays `,`),
/// plus a curated named-key vocabulary (Esc, Enter, Space, Tab,
/// arrows, page keys, `F1`..`F12`). Bare modifier keys, multi-character
/// digraphs, and unidentified keys normalise to `None` so they can never be
/// bound or captured as hotkey candidates.
pub(super) fn key_label(key: Key<&str>) -> Option<String> {
    match key {
        Key::Character(raw) => {
            if raw.chars().count() != 1 {
                return None;
            }
            Some(raw.to_lowercase())
        }
        Key::Named(named) => named_label(named).map(str::to_owned),
        Key::Unidentified => None,
    }
}

/// Named-key vocabulary accepted by [`key_label`] (lowercase labels).
fn named_label(named: Named) -> Option<&'static str> {
    match named {
        Named::Escape => Some("escape"),
        Named::Enter => Some("enter"),
        Named::Space => Some("space"),
        Named::Tab => Some("tab"),
        Named::Backspace => Some("backspace"),
        Named::Delete => Some("delete"),
        Named::Insert => Some("insert"),
        Named::Home => Some("home"),
        Named::End => Some("end"),
        Named::PageUp => Some("page-up"),
        Named::PageDown => Some("page-down"),
        Named::ArrowUp => Some("arrow-up"),
        Named::ArrowDown => Some("arrow-down"),
        Named::ArrowLeft => Some("arrow-left"),
        Named::ArrowRight => Some("arrow-right"),
        Named::F1 => Some("f1"),
        Named::F2 => Some("f2"),
        Named::F3 => Some("f3"),
        Named::F4 => Some("f4"),
        Named::F5 => Some("f5"),
        Named::F6 => Some("f6"),
        Named::F7 => Some("f7"),
        Named::F8 => Some("f8"),
        Named::F9 => Some("f9"),
        Named::F10 => Some("f10"),
        Named::F11 => Some("f11"),
        Named::F12 => Some("f12"),
        _ => None,
    }
}

/// Emits a normalised hotkey candidate for every FIRST (non-auto-repeat)
/// press of a key held with `Command` (Ctrl/Cmd), `Alt`, or `Logo` (Super) —
/// state-free, so the subscription closure stays zero-sized. When
/// [`AppState`] is capturing a **global** hotkey (`rebinding_global_hotkey`),
/// the Super tier matters: `modifiers.logo()` flows into the candidate's
/// `super_key` so users can bind `Super + Alt/Shift + letter` combos. On
/// macOS iced reports Cmd as the Logo bit, so a Cmd press never claims
/// the Super tier — it is the command key there. Off macOS Ctrl is the
/// command modifier and must not cancel Super: Super+Ctrl keeps both bits.
/// [`crate::ui::update_shell`] resolves the candidate against `shell.app.hotkey_bindings`: rebind
/// capture, the Essential Key gesture, paste gating, sidebar navigation,
/// and the remaining workspace shortcuts all live there. Unmodified or
/// modifier-only presses emit nothing and keep flowing to the focused
/// widget.
pub(super) fn hotkey_candidate_message(
    key: Key<&str>,
    modifiers: Modifiers,
    repeat: bool,
) -> Option<UiMessage> {
    if repeat || (!modifiers.command() && !modifiers.alt() && !modifiers.logo()) {
        return None;
    }
    let label = key_label(key)?;
    Some(UiMessage::App(AppMessage::Hotkey(
        HotkeyMessage::HotkeyCandidate {
            combo: HotkeyCombo {
                command: modifiers.command(),
                alt: modifiers.alt(),
                // macOS folds Cmd into the Logo bit (`command()` == `logo()`
                // there), so only there does a held command key cancel the
                // Super tier. Off macOS Ctrl is the command modifier —
                // Super+Ctrl must keep `super_key`.
                super_key: modifiers.logo() && !(cfg!(target_os = "macos") && modifiers.command()),
                shift: modifiers.shift(),
                key: label,
            },
        },
    )))
}

/// Maps every `KeyReleased` of a normalisable key to
/// [`UiMessage::KeyReleaseLabel`]. The shell gates the message on its own
/// `essential_key_down` flag AND the currently bound Essential Key combo,
/// so a plain key lift is a downstream no-op — the release match never
/// depends on modifiers (lifts report stale modifier state).
pub(super) fn key_release_message(key: Key<&str>) -> Option<UiMessage> {
    Some(UiMessage::KeyReleaseLabel(key_label(key)?))
}

/// Pure, testable digit lookup into the canonical sidebar nav list:
/// `Ctrl/Cmd+n` selects `SIDEBAR_NAV_VIEWS[n - 1]`; digits outside
/// `1..=N` (and `0`) map to `None`, so a shortcut can never drift from the
/// rendered sidebar. The shell applies this only to plain Command-digit
/// candidates — the nav shortcuts are deliberately NOT rebindable.
pub(super) fn sidebar_nav_shortcut(label: &str) -> Option<WorkspaceView> {
    let index = label.parse::<usize>().ok()?.checked_sub(1)?;
    SIDEBAR_NAV_VIEWS.get(index).copied()
}

/// Routes a keyboard event into a [`UiMessage`] for the shell subscription.
///
/// `Esc` is handled regardless of [`iced::event::Status`] so pressing it once
/// closes an open Search or Quick Capture modal immediately even while a
/// `text_input` holds focus (Iced's `text_input` captures `Esc` to unfocus
/// itself, which would otherwise swallow the first press under
/// `iced::keyboard::listen()`). Hotkey candidates (`Command`/`Alt`/`Logo`
/// combos)
/// likewise bypass the gate — bound hotkeys are global gestures that must
/// fire even while an input is focused, and the shell decides what they
/// mean. All other shortcuts still require [`iced::event::Status::Ignored`]
/// so focused inputs keep normal editing.
///
/// Window focus/close events are NOT mapped here: the multi-window daemon
/// delivers them tagged per-window through `iced::window::events()`
/// (`UiMessage::WindowEvent`), so only the window HOLDING a capture can
/// abort an in-flight Essential Key hold recording.
///
/// Auto-repeat events (`repeat == true`) never re-fire toggle-style routing:
/// repeated hotkey candidates and repeated `Esc` map to `None` so holding a
/// key down cannot repeatedly open/close a modal, re-cycle the sidebar, or
/// restart the hold timer. Search cursor navigation and the Quick Capture
/// Tab cycle stay repeatable so holding `↑`/`↓`/`Tab` scrolls through
/// results and fields smoothly.
pub(super) fn keyboard_event_to_message(
    event: iced::Event,
    status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<UiMessage> {
    if matches!(event, iced::Event::Window(_)) {
        // Per-window focus/close events arrive through
        // `iced::window::events()` as `UiMessage::WindowEvent`, tagged with
        // the originating window, so the keyboard stream forwards nothing
        // for them.
        return None;
    }
    if let iced::Event::Keyboard(iced::keyboard::Event::KeyReleased { key, .. }) = &event {
        return key_release_message(key.as_ref());
    }
    let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
        key,
        modifiers,
        repeat,
        ..
    }) = event
    else {
        return None;
    };
    if matches!(key.as_ref(), Key::Named(iced::keyboard::key::Named::Escape)) {
        if repeat {
            return None;
        }
        return Some(UiMessage::App(AppMessage::CloseOverlay));
    }
    if !repeat {
        // Command/Alt/Logo hotkey candidates bypass the focus gate (gated in
        // update_shell against the persisted binding table). Candidate
        // routing runs FIRST: while a rebind row is armed, Ctrl+M is captured
        // as the new binding instead of dispatching the tape hotkey behind
        // the Settings dialog.
        if let Some(message) = hotkey_candidate_message(key.as_ref(), modifiers, false) {
            return Some(message);
        }
        // Ctrl+M fallback: off macOS the candidate gate above always claims
        // Ctrl combos (`command()` aliases `control()`), so this only fires
        // on macOS — where Ctrl never matches the candidate gate. The handler
        // decides from state: drop a `[MM:SS]` marker while a take is live,
        // otherwise open Tape Mode.
        if modifiers.control()
            && let Some(message) = ctrl_meeting_hotkey_message(key.as_ref(), modifiers)
        {
            return Some(UiMessage::App(message));
        }
    }
    if status != iced::event::Status::Ignored {
        return None;
    }
    let key = key.as_ref();
    let routed = search_nav_message(key.clone())
        .or_else(|| quick_capture_tab_message(key.clone(), modifiers))
        // Plain `m` in an unfocused field adds a meeting marker (the
        // handler ignores it unless a meeting recording is active).
        .or_else(|| meeting_marker_message(key, modifiers));
    routed.map(UiMessage::App)
}

/// `M` (plain) maps to [`CaptureMessage::AddMeetingMarker`]: the app handler
/// gates on an active meeting recording, so the mapping is always safe to
/// emit (marker-only — the `Ctrl+M` form is the context tape hotkey in
/// [`ctrl_meeting_hotkey_message`]). Only passes when no other modifier is
/// held; `command()` is an alias for `control()` off macOS (iced 0.14), so
/// the bare form requires every modifier bit clear.
fn meeting_marker_message(key: Key<&str>, modifiers: Modifiers) -> Option<AppMessage> {
    let Key::Character(char) = key else {
        return None;
    };
    if !char.eq_ignore_ascii_case("m") {
        return None;
    }
    let bare = !modifiers.control()
        && !modifiers.command()
        && !modifiers.alt()
        && !modifiers.shift()
        && !modifiers.logo();
    bare.then_some(AppMessage::Capture(CaptureMessage::AddMeetingMarker))
}

/// `Ctrl+M` fallback mapping to [`CaptureMessage::TapeModeHotkey`]: the
/// handler drops a bare `[MM:SS]` marker while a take is live and opens the
/// Tape Mode overlay otherwise (plain `M` stays marker-only). Off macOS the
/// candidate gate in [`hotkey_candidate_message`] always claims Ctrl combos
/// first (`command()` aliases `control()` there), so this only fires on
/// macOS — where `!logo()` excludes Cmd+M (the Command key folds into the
/// Logo bit). Off macOS the unbound Ctrl+M tape dispatch happens in
/// [`crate::ui::shell::route_hotkey_candidate`] instead.
fn ctrl_meeting_hotkey_message(key: Key<&str>, modifiers: Modifiers) -> Option<AppMessage> {
    let Key::Character(char) = key else {
        return None;
    };
    if !char.eq_ignore_ascii_case("m") {
        return None;
    }
    let ctrl_only =
        modifiers.control() && !modifiers.alt() && !modifiers.shift() && !modifiers.logo();
    ctrl_only.then_some(AppMessage::Capture(CaptureMessage::TapeModeHotkey))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{GlobalHotkeyAction, HotkeyAction};
    use crate::ui::{LaunchOptions, ShellState, quick_capture_field_id, update, update_shell};

    fn key_press_event(key: Key, modifiers: Modifiers, repeat: bool) -> iced::Event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat,
        })
    }

    fn key_release_event(key: Key) -> iced::Event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyReleased {
            key: key.clone(),
            modified_key: key,
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers: Modifiers::COMMAND,
        })
    }

    #[test]
    fn essential_key_release_maps_to_release_label_regardless_of_modifiers() {
        // The Essential Key lift must reach the shell even with stale
        // modifier state, so release mapping is modifier-free.
        let window = iced::window::Id::unique();
        assert_eq!(
            keyboard_event_to_message(
                key_release_event(Key::Character("n".to_owned().into())),
                iced::event::Status::Captured,
                window,
            ),
            Some(UiMessage::KeyReleaseLabel("n".to_owned())),
        );
        // Unnormalisable keys release nothing.
        assert_eq!(
            keyboard_event_to_message(
                key_release_event(Key::Character("ae".to_owned().into())),
                iced::event::Status::Ignored,
                window,
            ),
            None,
        );
    }

    fn candidate(key: &str, modifiers: Modifiers) -> UiMessage {
        UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
            combo: HotkeyCombo {
                command: modifiers.command(),
                alt: modifiers.alt(),
                // Mirrors hotkey_candidate_message's Super folding.
                super_key: modifiers.logo() && !(cfg!(target_os = "macos") && modifiers.command()),
                shift: modifiers.shift(),
                key: key.to_owned(),
            },
        }))
    }

    #[test]
    fn ctrl_m_maps_to_the_context_tape_hotkey_and_plain_m_stays_marker_only() {
        // Candidate routing runs first: off macOS `command()` aliases
        // `control()`, so Ctrl+M is captured as a hotkey candidate here and
        // the shell dispatches the tape hotkey for the unbound combo; on
        // macOS Ctrl never matches the candidate gate, so the keyboard layer
        // dispatches the tape hotkey directly.
        let window = iced::window::Id::unique();
        let ctrl_m = keyboard_event_to_message(
            key_press_event(
                Key::Character("m".to_owned().into()),
                Modifiers::CTRL,
                false,
            ),
            iced::event::Status::Ignored,
            window,
        );
        if cfg!(target_os = "macos") {
            assert_eq!(
                ctrl_m,
                Some(UiMessage::App(AppMessage::Capture(
                    CaptureMessage::TapeModeHotkey,
                ))),
            );
        } else {
            assert_eq!(
                ctrl_m,
                Some(UiMessage::App(AppMessage::Hotkey(
                    HotkeyMessage::HotkeyCandidate {
                        combo: HotkeyCombo {
                            command: true,
                            alt: false,
                            super_key: false,
                            shift: false,
                            key: "m".to_owned(),
                        },
                    },
                ))),
            );
        }
        // The plain `M` form still maps through the unfocused-field route —
        // marker-only, never the context hotkey.
        assert_eq!(
            keyboard_event_to_message(
                key_press_event(
                    Key::Character("m".to_owned().into()),
                    Modifiers::NONE,
                    false
                ),
                iced::event::Status::Ignored,
                window,
            ),
            Some(UiMessage::App(AppMessage::Capture(
                CaptureMessage::AddMeetingMarker,
            ))),
        );
        // Ctrl+Shift+M is neither hotkey (whatever it maps to, it is never
        // the marker message nor the context tape hotkey).
        let shifted = keyboard_event_to_message(
            key_press_event(
                Key::Character("m".to_owned().into()),
                Modifiers::CTRL | Modifiers::SHIFT,
                false,
            ),
            iced::event::Status::Ignored,
            window,
        );
        assert_ne!(
            shifted,
            Some(UiMessage::App(AppMessage::Capture(
                CaptureMessage::AddMeetingMarker,
            ))),
        );
        assert_ne!(
            shifted,
            Some(UiMessage::App(AppMessage::Capture(
                CaptureMessage::TapeModeHotkey,
            ))),
        );
    }

    #[test]
    fn ctrl_m_rebind_captures_the_combo_and_unbound_ctrl_m_opens_tape() {
        let window = iced::window::Id::unique();
        // `COMMAND` is Ctrl off macOS and Cmd on macOS — the only modifier
        // that becomes a hotkey candidate on every platform.
        let command_m_event = || {
            keyboard_event_to_message(
                key_press_event(
                    Key::Character("m".to_owned().into()),
                    Modifiers::COMMAND,
                    false,
                ),
                iced::event::Status::Ignored,
                window,
            )
            .expect("Ctrl+M candidate")
        };

        // Local rebind row armed: Ctrl+M is captured as the new Search
        // binding — the tape deck never opens behind the Settings dialog.
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(
                HotkeyAction::Search,
            ))),
        );
        let _ = update_shell(&mut shell, command_m_event());
        assert_eq!(shell.app.hotkey_bindings.search.key, "m");
        assert_eq!(
            shell.app.hotkey_rebind.rebinding_hotkey, None,
            "a save exits capture mode"
        );
        assert!(!shell.app.meeting.open, "the tape deck never opened");

        // Global rebind capture outranks live dispatch: Ctrl+M routes
        // through CommitGlobalHotkeyRebind and is rejected (Ctrl-bearing),
        // so the row stays armed and the deck still never opens.
        let mut global = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut global,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::BeginGlobalHotkeyRebind(
                GlobalHotkeyAction::Capture,
            ))),
        );
        let _ = update_shell(&mut global, command_m_event());
        assert_eq!(
            global.app.hotkey_rebind.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Capture),
            "a rejected combo stays in capture mode"
        );
        assert!(
            global
                .app
                .hotkey_rebind
                .global_hotkey_rebind_feedback
                .is_some(),
            "the rejection copy pins on the row"
        );
        assert!(!global.app.meeting.open, "the tape deck never opened");

        // Unbound Ctrl+M outside any rebind: the candidate routes through
        // the shell, which dispatches the tape hotkey — the deck opens.
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut shell,
            keyboard_event_to_message(
                key_press_event(
                    Key::Character("m".to_owned().into()),
                    Modifiers::CTRL,
                    false,
                ),
                iced::event::Status::Ignored,
                window,
            )
            .expect("Ctrl+M candidate"),
        );
        assert!(shell.app.meeting.open);
        assert_eq!(shell.app.meeting.phase, crate::app::MeetingPhase::Starting);
    }

    #[test]
    fn search_nav_maps_arrows_and_enter_and_the_update_gate_drops_them_when_closed() {
        assert_eq!(
            search_nav_message(Key::Named(iced::keyboard::key::Named::ArrowDown)),
            Some(AppMessage::SearchMoveSelection(1))
        );
        assert_eq!(
            search_nav_message(Key::Named(iced::keyboard::key::Named::ArrowUp)),
            Some(AppMessage::SearchMoveSelection(-1))
        );
        assert_eq!(
            search_nav_message(Key::Named(iced::keyboard::key::Named::Enter)),
            Some(AppMessage::SearchActivateSelected)
        );
        // Ordinary typing keys are never mapped — they keep flowing to the
        // focused widget untouched.
        assert_eq!(search_nav_message(Key::Character("x")), None);

        // Search closed: the update gate drops both cursor messages, so state
        // is untouched — nothing is swallowed.
        let mut state = LaunchOptions::default().boot();
        let _ = update(&mut state, AppMessage::SearchMoveSelection(1));
        let _ = update(&mut state, AppMessage::SearchActivateSelected);
        assert!(!state.search_overlay.search_open);
        assert_eq!(state.search_overlay.search_selected_index, 0);
        assert!(state.selected_capture.is_none());

        // Search open: the same messages route through to app-core.
        let _ = update(&mut state, AppMessage::ToggleSearch);
        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("zzz-no-match".to_owned()),
        );
        let _ = update(&mut state, AppMessage::SearchMoveSelection(3));
        assert_eq!(
            state.search_overlay.search_selected_index, 0,
            "no results → cursor resets"
        );
    }

    #[test]
    fn key_labels_normalise_characters_and_the_curated_named_vocabulary() {
        assert_eq!(key_label(Key::Character("N")), Some("n".to_owned()));
        assert_eq!(key_label(Key::Character(",")), Some(",".to_owned()));
        assert_eq!(key_label(Key::Character("1")), Some("1".to_owned()));
        assert_eq!(
            key_label(Key::Named(Named::Escape)),
            Some("escape".to_owned())
        );
        assert_eq!(
            key_label(Key::Named(Named::Space)),
            Some("space".to_owned())
        );
        assert_eq!(
            key_label(Key::Named(Named::ArrowDown)),
            Some("arrow-down".to_owned())
        );
        assert_eq!(key_label(Key::Named(Named::F5)), Some("f5".to_owned()));
        // Modifier keys, digraphs, and unidentified keys are never bindable.
        assert_eq!(key_label(Key::Named(Named::Shift)), None);
        assert_eq!(key_label(Key::Named(Named::Control)), None);
        assert_eq!(key_label(Key::Character("")), None);
        assert_eq!(key_label(Key::Character("ae")), None);
        assert_eq!(key_label(Key::Unidentified), None);
    }

    #[test]
    fn command_and_alt_presses_emit_hotkey_candidates_and_plain_keys_do_not() {
        let command = Modifiers::COMMAND;
        let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        assert_eq!(
            hotkey_candidate_message(Key::Character("k"), command, false),
            Some(candidate("k", command))
        );
        assert_eq!(
            hotkey_candidate_message(Key::Character("R"), command_shift, false),
            Some(candidate("r", command_shift)),
            "shifted characters normalise to the base label with shift=true"
        );
        assert_eq!(
            hotkey_candidate_message(Key::Named(Named::F5), Modifiers::ALT, false),
            Some(candidate("f5", Modifiers::ALT))
        );
        // Unmodified keys belong to the focused widget.
        assert_eq!(
            hotkey_candidate_message(Key::Character("k"), Modifiers::NONE, false),
            None
        );
        // Auto-repeat never re-fires a shortcut.
        assert_eq!(
            hotkey_candidate_message(Key::Character("k"), command, true),
            None
        );
    }

    #[test]
    fn ctrl_digits_track_the_canonical_sidebar_nav_list_in_lockstep() {
        for (index, view) in SIDEBAR_NAV_VIEWS.iter().enumerate() {
            let digit = (index + 1).to_string();
            assert_eq!(
                sidebar_nav_shortcut(digit.as_str()),
                Some(*view),
                "digit {digit} must map to {view:?}"
            );
        }
        let next = (SIDEBAR_NAV_VIEWS.len() + 1).to_string();
        assert_eq!(sidebar_nav_shortcut(next.as_str()), None);
        assert_eq!(sidebar_nav_shortcut("0"), None);
        assert_eq!(sidebar_nav_shortcut("j"), None);
    }

    #[test]
    fn shell_routes_default_hotkeys_end_to_end_through_the_binding_table() {
        let window = iced::window::Id::unique();
        let command = Modifiers::COMMAND;
        let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;

        let mut shell = ShellState::new(LaunchOptions::default().boot());

        // Ctrl+K opens Spotlight Search even while the event was CAPTURED
        // by a focused widget: the shell (not the mapper) decides.
        let routed = keyboard_event_to_message(
            key_press_event(Key::Character("k".to_owned().into()), command, false),
            iced::event::Status::Captured,
            window,
        );
        assert_eq!(routed, Some(candidate("k", command)));
        let _ = update_shell(&mut shell, routed.expect("Ctrl+K candidate"));
        assert!(shell.app.search_overlay.search_open);

        // Ctrl+B cycles the sidebar; Ctrl+, opens Settings.
        let _ = update_shell(
            &mut shell,
            keyboard_event_to_message(
                key_press_event(Key::Character("b".to_owned().into()), command, false),
                iced::event::Status::Ignored,
                window,
            )
            .expect("Ctrl+B candidate"),
        );
        assert_eq!(shell.app.sidebar_mode, crate::app::SidebarMode::Hidden);
        let _ = update_shell(
            &mut shell,
            keyboard_event_to_message(
                key_press_event(Key::Character(",".to_owned().into()), command, false),
                iced::event::Status::Ignored,
                window,
            )
            .expect("Ctrl+, candidate"),
        );
        assert_eq!(shell.app.view, WorkspaceView::Settings);

        // Ctrl+Shift+R toggles long voice recording both directions.
        let _ = update_shell(
            &mut shell,
            keyboard_event_to_message(
                key_press_event(Key::Character("r".to_owned().into()), command_shift, false),
                iced::event::Status::Ignored,
                window,
            )
            .expect("Ctrl+Shift+R candidate"),
        );
        assert_eq!(
            shell.app.quick_capture.voice_mode,
            crate::app::VoiceCaptureMode::LongRecording
        );
        let _ = update_shell(
            &mut shell,
            keyboard_event_to_message(
                key_press_event(Key::Character("r".to_owned().into()), command_shift, false),
                iced::event::Status::Ignored,
                window,
            )
            .expect("second Ctrl+Shift+R candidate"),
        );
        assert_eq!(
            shell.app.quick_capture.voice_mode,
            crate::app::VoiceCaptureMode::Idle
        );

        // Ctrl+1..=N stay dynamic against the canonical sidebar list.
        let first = keyboard_event_to_message(
            key_press_event(Key::Character("1".to_owned().into()), command, false),
            iced::event::Status::Ignored,
            window,
        )
        .expect("Ctrl+1 candidate");
        let _ = update_shell(&mut shell, first);
        assert_eq!(shell.app.view, SIDEBAR_NAV_VIEWS[0]);

        // An unbound combo resolves to a no-op — no state touched.
        let _ = update_shell(
            &mut shell,
            keyboard_event_to_message(
                key_press_event(Key::Character("j".to_owned().into()), command, false),
                iced::event::Status::Ignored,
                window,
            )
            .expect("Ctrl+J candidate"),
        );
        assert!(!shell.app.search_overlay.search_open);

        // Auto-repeat Ctrl+K produces no message at all: Search stays open
        // exactly once.
        assert_eq!(
            keyboard_event_to_message(
                key_press_event(Key::Character("k".to_owned().into()), command, true),
                iced::event::Status::Ignored,
                window,
            ),
            None
        );
    }

    #[test]
    fn essential_key_press_and_release_follow_the_rebound_combo() {
        let window = iced::window::Id::unique();
        let command = Modifiers::COMMAND;

        // Default Essential Key: Ctrl+N press arms the gesture, the key
        // release resolves the tap.
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut shell,
            keyboard_event_to_message(
                key_press_event(Key::Character("n".to_owned().into()), command, false),
                iced::event::Status::Captured,
                window,
            )
            .expect("Ctrl+N candidate"),
        );
        assert!(shell.essential_key_down);
        let _ = update_shell(
            &mut shell,
            key_release_message(Key::Character("n")).expect("lift"),
        );
        assert!(!shell.essential_key_down);
        assert!(
            shell.app.quick_capture_open,
            "tap opens the text capture bar"
        );

        // A stray lift of the same key with no armed gesture is a no-op.
        let mut idle = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut idle,
            key_release_message(Key::Character("n")).expect("lift"),
        );
        assert!(!idle.app.quick_capture_open);

        // Rebind Essential Key to Ctrl+Space: the press/release pair follows
        // the NEW combo with zero shell restart.
        let mut rebound = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut rebound,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(
                HotkeyAction::EssentialKey,
            ))),
        );
        let _ = update_shell(
            &mut rebound,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: HotkeyCombo {
                    command: true,
                    alt: false,
                    super_key: false,
                    shift: false,
                    key: "space".to_owned(),
                },
            })),
        );
        assert_eq!(rebound.app.hotkey_bindings.essential_key.key, "space");
        // The old key is now inert…
        let _ = update_shell(
            &mut rebound,
            keyboard_event_to_message(
                key_press_event(Key::Character("n".to_owned().into()), command, false),
                iced::event::Status::Ignored,
                window,
            )
            .expect("Ctrl+N candidate"),
        );
        assert!(!rebound.essential_key_down, "Ctrl+N is no longer bound");
        // …and the new combo carries the tap/hold gesture.
        let _ = update_shell(
            &mut rebound,
            keyboard_event_to_message(
                key_press_event(Key::Named(Named::Space), command, false),
                iced::event::Status::Captured,
                window,
            )
            .expect("Ctrl+Space candidate"),
        );
        assert!(rebound.essential_key_down);
        let _ = update_shell(
            &mut rebound,
            key_release_message(Key::Named(Named::Space)).expect("lift"),
        );
        assert!(!rebound.essential_key_down);
        assert!(
            rebound.app.quick_capture_open,
            "rebound tap opens the capture bar"
        );
    }

    #[test]
    fn rebind_capture_mode_intercepts_candidates_before_dispatch() {
        let window = iced::window::Id::unique();
        let command = Modifiers::COMMAND;
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(
                HotkeyAction::Search,
            ))),
        );
        assert_eq!(
            shell.app.hotkey_rebind.rebinding_hotkey,
            Some(HotkeyAction::Search)
        );

        // Ctrl+J during rebind SAVES the combo instead of doing nothing.
        let _ = update_shell(
            &mut shell,
            keyboard_event_to_message(
                key_press_event(Key::Character("j".to_owned().into()), command, false),
                iced::event::Status::Ignored,
                window,
            )
            .expect("Ctrl+J candidate"),
        );
        assert_eq!(shell.app.hotkey_bindings.search.key, "j");
        assert_eq!(
            shell.app.hotkey_rebind.rebinding_hotkey, None,
            "a save exits capture mode"
        );

        // While rebinding, the Essential Key gesture must NOT arm: Ctrl+N is
        // intercepted as a candidate and rejected as a duplicate of the
        // Essential Key binding itself.
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(
                HotkeyAction::Settings,
            ))),
        );
        let _ = update_shell(
            &mut shell,
            keyboard_event_to_message(
                key_press_event(Key::Character("n".to_owned().into()), command, false),
                iced::event::Status::Captured,
                window,
            )
            .expect("Ctrl+N candidate"),
        );
        assert!(
            !shell.essential_key_down,
            "no capture gesture while rebinding"
        );
        assert!(!shell.app.quick_capture_open);
        let feedback = shell
            .app
            .hotkey_rebind
            .hotkey_rebind_feedback
            .clone()
            .expect("conflict copy");
        assert!(feedback.contains("CTRL+N"));
        assert!(feedback.contains("Quick Capture"));

        // Esc (via CloseOverlay) cancels capture mode.
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::CloseOverlay));
        assert_eq!(shell.app.hotkey_rebind.rebinding_hotkey, None);
        assert_eq!(shell.app.hotkey_rebind.hotkey_rebind_feedback, None);
    }

    #[test]
    fn paste_candidate_only_applies_while_the_capture_bar_is_open() {
        let window = iced::window::Id::unique();
        let command = Modifiers::COMMAND;
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        // Closed bar: the candidate is a no-op, normal input paste survives.
        let _ = update_shell(
            &mut shell,
            keyboard_event_to_message(
                key_press_event(Key::Character("v".to_owned().into()), command, false),
                iced::event::Status::Captured,
                window,
            )
            .expect("Ctrl+V candidate"),
        );
        assert!(shell.app.clipboard_preview.is_some());
        assert!(!shell.app.quick_capture_open);
    }

    #[test]
    fn escape_closes_overlay_even_when_captured_by_focused_input() {
        let window = iced::window::Id::unique();
        let esc = key_press_event(Key::Named(Named::Escape), Modifiers::empty(), false);
        // Must fire immediately on BOTH Captured (focused text_input) and Ignored.
        assert_eq!(
            keyboard_event_to_message(esc.clone(), iced::event::Status::Captured, window),
            Some(UiMessage::App(AppMessage::CloseOverlay))
        );
        assert_eq!(
            keyboard_event_to_message(esc, iced::event::Status::Ignored, window),
            Some(UiMessage::App(AppMessage::CloseOverlay))
        );

        // Non-Escape captured keys (e.g. Enter/Tab consumed by a widget) stay gated.
        let enter = key_press_event(Key::Named(Named::Enter), Modifiers::empty(), false);
        assert_eq!(
            keyboard_event_to_message(enter.clone(), iced::event::Status::Captured, window),
            None
        );
        assert_eq!(
            keyboard_event_to_message(enter, iced::event::Status::Ignored, window),
            Some(UiMessage::App(AppMessage::SearchActivateSelected))
        );

        // A held Esc must not keep re-dispatching CloseOverlay.
        assert_eq!(
            keyboard_event_to_message(
                key_press_event(Key::Named(Named::Escape), Modifiers::empty(), true),
                iced::event::Status::Captured,
                window,
            ),
            None,
            "repeat Esc must be swallowed"
        );
    }

    #[test]
    fn navigation_repeats_flow_but_held_hotkeys_do_not_re_fire() {
        let window = iced::window::Id::unique();

        // Search cursor navigation and the Tab cycle STAY repeatable so
        // holding the key scrolls through results/fields smoothly.
        assert_eq!(
            keyboard_event_to_message(
                key_press_event(Key::Named(Named::ArrowDown), Modifiers::empty(), true),
                iced::event::Status::Ignored,
                window,
            ),
            Some(UiMessage::App(AppMessage::SearchMoveSelection(1)))
        );
        assert_eq!(
            keyboard_event_to_message(
                key_press_event(Key::Named(Named::Tab), Modifiers::empty(), true),
                iced::event::Status::Ignored,
                window,
            ),
            Some(UiMessage::App(AppMessage::Capture(
                CaptureMessage::QuickCaptureCycleField { reverse: false }
            )))
        );

        // Held Command shortcuts emit nothing at all (repeat candidates).
        for key in ["k", "n", "b", "1"] {
            assert_eq!(
                keyboard_event_to_message(
                    key_press_event(
                        Key::Character(key.to_owned().into()),
                        Modifiers::COMMAND,
                        true
                    ),
                    iced::event::Status::Ignored,
                    window,
                ),
                None,
                "repeat Ctrl/Cmd+{key} must not re-fire the shortcut"
            );
        }

        // Window focus/close events route through the per-window daemon
        // stream (`UiMessage::WindowEvent` via `iced::window::events()`), so
        // the keyboard adapter forwards NOTHING for them: only the window
        // actually holding a capture may abort an Essential Key hold.
        assert_eq!(
            keyboard_event_to_message(
                iced::Event::Window(iced::window::Event::Unfocused),
                iced::event::Status::Ignored,
                window,
            ),
            None
        );
    }

    #[test]
    fn keyboard_routing_end_to_end_moves_and_activates_the_search_cursor() {
        // Open via the Ctrl+K candidate + shell routing, type, then ↓ twice
        // and Enter through the same mapping/gating the subscription uses.
        let window = iced::window::Id::unique();
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let open = keyboard_event_to_message(
            key_press_event(
                Key::Character("k".to_owned().into()),
                Modifiers::COMMAND,
                false,
            ),
            iced::event::Status::Ignored,
            window,
        )
        .expect("Ctrl+K maps to a candidate");
        let _ = update_shell(&mut shell, open);
        assert!(shell.app.search_overlay.search_open);

        let _ = update(
            &mut shell.app,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        let _ = update(
            &mut shell.app,
            search_nav_message(Key::Named(Named::ArrowDown)).expect("↓ maps to move-down"),
        );
        let _ = update(
            &mut shell.app,
            search_nav_message(Key::Named(Named::ArrowDown)).expect("second ↓ maps to move-down"),
        );
        assert_eq!(shell.app.search_overlay.search_selected_index, 2);

        let enter = Key::Named(Named::Enter);
        let _ = update(
            &mut shell.app,
            search_nav_message(enter).expect("Enter maps to activate"),
        );
        // Activation opened the highlighted capture and closed Search.
        assert!(!shell.app.search_overlay.search_open);
        assert!(shell.app.selected_capture.is_some());
        assert_eq!(shell.app.search_overlay.search_selected_index, 0);
    }

    #[test]
    fn quick_capture_tab_cycles_distinct_modal_field_ids() {
        let tab = Key::Named(Named::Tab);
        assert_eq!(
            quick_capture_tab_message(tab.clone(), Modifiers::empty()),
            Some(AppMessage::Capture(
                CaptureMessage::QuickCaptureCycleField { reverse: false }
            ))
        );
        assert_eq!(
            quick_capture_tab_message(tab.clone(), Modifiers::SHIFT),
            Some(AppMessage::Capture(
                CaptureMessage::QuickCaptureCycleField { reverse: true }
            ))
        );
        assert_eq!(
            quick_capture_tab_message(tab, Modifiers::COMMAND),
            None,
            "Cmd/Ctrl+Tab must never be captured"
        );
        let title_id = quick_capture_field_id(crate::app::QuickCaptureField::Title);
        let details_id = quick_capture_field_id(crate::app::QuickCaptureField::Details);
        let due_id = quick_capture_field_id(crate::app::QuickCaptureField::Due);
        assert_ne!(title_id, details_id);
        assert_ne!(details_id, due_id);
        assert_ne!(title_id, due_id);
    }

    #[test]
    fn logo_super_key_flows_into_hotkey_candidates_for_global_rebind() {
        assert_eq!(
            hotkey_candidate_message(Key::Character("e"), Modifiers::LOGO | Modifiers::ALT, false),
            Some(candidate("e", Modifiers::LOGO | Modifiers::ALT)),
            "Super+Alt+E — the global Capture default — must flow with super_key set"
        );
        assert_eq!(
            hotkey_candidate_message(
                Key::Character("k"),
                Modifiers::LOGO | Modifiers::SHIFT,
                false
            ),
            Some(candidate("k", Modifiers::LOGO | Modifiers::SHIFT)),
        );
        assert_eq!(
            hotkey_candidate_message(Key::Character("e"), Modifiers::LOGO, false),
            Some(candidate("e", Modifiers::LOGO)),
            "Super alone still flows; app-core rejects a bare combo"
        );
        assert_eq!(
            hotkey_candidate_message(Key::Character("e"), Modifiers::LOGO, true),
            None,
            "auto-repeat never re-fires, even with Super held"
        );
        // The platform command modifier (Ctrl, or Cmd≡Logo on macOS) + Alt
        // is a command combo, never a Super combo.
        assert!(matches!(
            hotkey_candidate_message(
                Key::Character("e"),
                Modifiers::COMMAND | Modifiers::ALT,
                false
            ),
            Some(UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate{ combo, .. })))
                if combo.command && combo.alt && !combo.super_key
        ));
        assert_eq!(
            hotkey_candidate_message(Key::Character("c"), Modifiers::NONE, false),
            None
        );
        assert_eq!(
            hotkey_candidate_message(Key::Character("c"), Modifiers::SHIFT, false),
            None
        );
    }

    #[test]
    fn logo_plus_ctrl_preserves_super_key_off_macos() {
        // Off macOS Ctrl is the platform command modifier; folding it out
        // of the Super tier is macOS-only behaviour (Cmd ≡ Logo there), so
        // a Super+Ctrl press must keep both bits.
        let modifiers = Modifiers::LOGO | Modifiers::CTRL;
        assert_eq!(
            hotkey_candidate_message(Key::Character("e"), modifiers, false),
            Some(candidate("e", modifiers)),
            "the test helper must mirror production folding for Super+Ctrl"
        );
        let combo = match hotkey_candidate_message(Key::Character("e"), modifiers, false) {
            Some(UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo,
                ..
            }))) => combo,
            other => panic!("Super+Ctrl+E must emit a candidate, got {other:?}"),
        };
        if cfg!(target_os = "macos") {
            // Cmd ≡ Logo there, so the Logo bit folds into command and
            // never claims the Super tier.
            assert!(!combo.super_key, "macOS folds the command key out of Super");
        } else {
            assert!(
                combo.super_key,
                "Super+Ctrl+E must keep super_key off macOS"
            );
        }
        assert!(
            combo.command,
            "command stays set: Ctrl off macOS, Logo (≡Cmd) on macOS"
        );
    }

    #[test]
    fn escape_cancels_global_rebind_capture_before_touching_overlays() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.app.hotkey_rebind.rebinding_global_hotkey = Some(GlobalHotkeyAction::Capture);
        shell.app.hotkey_rebind.global_hotkey_rebind_feedback = Some("stale copy".to_owned());
        shell.app.search_overlay.search_open = true;
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::CloseOverlay));
        assert_eq!(shell.app.hotkey_rebind.rebinding_global_hotkey, None);
        assert!(
            shell
                .app
                .hotkey_rebind
                .global_hotkey_rebind_feedback
                .is_none(),
            "cancel clears the stale conflict copy"
        );
        assert!(
            shell.app.search_overlay.search_open,
            "Esc during rebind only cancels the rebind"
        );
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::CloseOverlay));
        assert!(
            !shell.app.search_overlay.search_open,
            "inactive capture restores overlay closing"
        );
    }

    #[test]
    fn shell_routes_super_candidates_through_global_rebind_validation() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::BeginGlobalHotkeyRebind(
                GlobalHotkeyAction::Capture,
            ))),
        );
        assert_eq!(
            shell.app.hotkey_rebind.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Capture)
        );
        // Super+Alt+K conflicts with the Search default: capture stays open.
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: HotkeyCombo {
                    command: false,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: "k".to_owned(),
                },
            })),
        );
        let feedback = shell
            .app
            .hotkey_rebind
            .global_hotkey_rebind_feedback
            .clone()
            .expect("conflict copy");
        assert!(feedback.contains("SUPER+ALT+K"));
        assert!(feedback.contains("Global Search"));
        assert_eq!(
            shell.app.hotkey_rebind.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Capture)
        );
        // A free Super+Alt+T commits and clears capture.
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: HotkeyCombo {
                    command: false,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: "t".to_owned(),
                },
            })),
        );
        assert_eq!(shell.app.hotkey_rebind.rebinding_global_hotkey, None);
        assert_eq!(shell.app.global_hotkey_bindings.capture.key, "t");
        assert!(
            shell
                .app
                .hotkey_rebind
                .global_hotkey_rebind_feedback
                .is_none()
        );
    }
}
