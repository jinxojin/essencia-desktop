//! Keyboard routing for the global shell subscription.
//!
//! Maps raw `iced` keyboard events to [`UiMessage`]s: Search-overlay
//! navigation (`↑`/`↓`/`Enter`), the Quick Capture `Tab`/`Shift+Tab` field
//! cycle, command-modifier workspace shortcuts, and `Esc` overlay close.
//! Auto-repeat events skip shortcut toggles and `Esc` so holding a key
//! down never re-fires a toggle, while arrow-key search navigation and the
//! Tab cycle stay repeatable for smooth key holding.
//!
//! Layer 2 code: depends on [`crate::app`] and `iced` only. This module
//! must never import `crate::database`, `crate::integrations`, or
//! `crate::services`.

use super::UiMessage;
use crate::app::{AppMessage, WorkspaceView};
use iced::keyboard::{Key, Modifiers};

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
/// message is dropped there, so plain `Tab` keeps Iced's native focus
/// traversal everywhere else.
pub(super) fn quick_capture_tab_message(
    key: Key<&str>,
    modifiers: Modifiers,
) -> Option<AppMessage> {
    match key {
        Key::Named(iced::keyboard::key::Named::Tab) if !modifiers.command() => {
            Some(AppMessage::QuickCaptureCycleField {
                reverse: modifiers.shift(),
            })
        }
        _ => None,
    }
}

/// Global shell shortcuts under the platform command modifier
/// (`Ctrl` on Linux/Windows, `Cmd` on macOS): `K` toggles Search, `N`
/// toggles Quick Capture, `B` cycles the sidebar layout, and `1`/`2`/`3`
/// navigate the Essential Space destinations while `,` opens Settings.
/// Non-command keys return `None`.
pub(super) fn workspace_shortcut_message(
    key: Key<&str>,
    modifiers: Modifiers,
) -> Option<AppMessage> {
    if !modifiers.command() {
        return None;
    }
    match key {
        Key::Character("k") => Some(AppMessage::ToggleSearch),
        Key::Character("n") => Some(AppMessage::ToggleQuickCapture),
        Key::Character("b") => Some(AppMessage::ToggleSidebar),
        Key::Character("1") => Some(AppMessage::SelectNav(WorkspaceView::ForYou)),
        Key::Character("2") => Some(AppMessage::SelectNav(WorkspaceView::Library)),
        Key::Character("3") => Some(AppMessage::SelectNav(WorkspaceView::Collections)),
        Key::Character(",") => Some(AppMessage::SelectNav(WorkspaceView::Settings)),
        _ => None,
    }
}

/// Routes a keyboard event into a [`UiMessage`] for the shell subscription.
///
/// `Esc` is handled regardless of [`iced::event::Status`] so pressing it once
/// closes an open Search or Quick Capture modal immediately even while a
/// `text_input` holds focus (Iced's `text_input` captures `Esc` to unfocus
/// itself, which would otherwise swallow the first press under
/// `iced::keyboard::listen()`). All other shortcuts still require
/// [`iced::event::Status::Ignored`] so focused inputs keep normal editing.
///
/// Auto-repeat events (`repeat == true`) never re-fire toggle-style routing:
/// repeated command-modifier shortcuts and repeated `Esc` map to `None` so
/// holding a key down cannot repeatedly open/close a modal or re-cycle the
/// sidebar. Search cursor navigation and the Quick Capture Tab cycle stay
/// repeatable so holding `↑`/`↓`/`Tab` scrolls through results and fields
/// smoothly.
pub(super) fn keyboard_event_to_message(
    event: iced::Event,
    status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<UiMessage> {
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
    if status != iced::event::Status::Ignored {
        return None;
    }
    let key = key.as_ref();
    let routed = if repeat {
        search_nav_message(key.clone())
            .or_else(|| quick_capture_tab_message(key.clone(), modifiers))
    } else {
        search_nav_message(key.clone())
            .or_else(|| workspace_shortcut_message(key.clone(), modifiers))
            .or_else(|| quick_capture_tab_message(key.clone(), modifiers))
    };
    routed.map(UiMessage::App)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{self, QuickCaptureField};
    use crate::ui::{LaunchOptions, quick_capture_field_id, update};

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
        assert!(!state.search_open);
        assert_eq!(state.search_selected_index, 0);
        assert!(state.selected_capture.is_none());

        // Search open: the same messages route through to app-core.
        let _ = update(&mut state, AppMessage::ToggleSearch);
        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("zzz-no-match".to_owned()),
        );
        let _ = update(&mut state, AppMessage::SearchMoveSelection(3));
        assert_eq!(state.search_selected_index, 0, "no results → cursor resets");
    }

    #[test]
    fn workspace_shortcuts_map_command_keys_to_destinations() {
        let command = Modifiers::COMMAND;
        let plain = Modifiers::NONE;
        for (key, view) in [
            ("1", WorkspaceView::ForYou),
            ("2", WorkspaceView::Library),
            ("3", WorkspaceView::Collections),
            (",", WorkspaceView::Settings),
        ] {
            assert_eq!(
                workspace_shortcut_message(Key::Character(key), command),
                Some(AppMessage::SelectNav(view)),
                "Ctrl/Cmd+{key} must navigate to {view:?}"
            );
            // Without the command modifier the keystroke belongs to the input.
            assert_eq!(workspace_shortcut_message(Key::Character(key), plain), None);
        }
        // The pre-existing shell keys keep working under the command modifier.
        assert_eq!(
            workspace_shortcut_message(Key::Character("k"), command),
            Some(AppMessage::ToggleSearch)
        );
        assert_eq!(
            workspace_shortcut_message(Key::Character("n"), command),
            Some(AppMessage::ToggleQuickCapture)
        );
        assert_eq!(
            workspace_shortcut_message(Key::Character("9"), command),
            None
        );
    }

    #[test]
    fn keyboard_routing_end_to_end_moves_and_activates_the_search_cursor() {
        // Open via Ctrl+K mapping, type, then ↓ twice and Enter through the
        // same mapping/gating the subscription + update use.
        let mut state = LaunchOptions::default().boot();
        let command = Modifiers::COMMAND;
        let open = workspace_shortcut_message(Key::Character("k"), command);
        let _ = update(&mut state, open.expect("Ctrl+K toggles Search"));
        assert!(state.search_open);

        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        let _ = update(
            &mut state,
            search_nav_message(Key::Named(iced::keyboard::key::Named::ArrowDown))
                .expect("↓ maps to move-down"),
        );
        let _ = update(
            &mut state,
            search_nav_message(Key::Named(iced::keyboard::key::Named::ArrowDown))
                .expect("second ↓ maps to move-down"),
        );
        assert_eq!(state.search_selected_index, 2);

        let enter = Key::Named(iced::keyboard::key::Named::Enter);
        let _ = update(
            &mut state,
            search_nav_message(enter).expect("Enter maps to activate"),
        );
        // Activation opened the highlighted capture and closed Search.
        assert!(!state.search_open);
        assert!(state.selected_capture.is_some());
        assert_eq!(state.search_selected_index, 0);
    }

    #[test]
    fn quick_capture_tab_cycles_distinct_modal_field_ids() {
        let tab = Key::Named(iced::keyboard::key::Named::Tab);
        assert_eq!(
            quick_capture_tab_message(tab.clone(), Modifiers::empty()),
            Some(AppMessage::QuickCaptureCycleField { reverse: false })
        );
        assert_eq!(
            quick_capture_tab_message(tab.clone(), Modifiers::SHIFT),
            Some(AppMessage::QuickCaptureCycleField { reverse: true })
        );
        assert_eq!(
            quick_capture_tab_message(tab, Modifiers::COMMAND),
            None,
            "Cmd/Ctrl+Tab must never be captured"
        );
        let title_id = quick_capture_field_id(QuickCaptureField::Title);
        let details_id = quick_capture_field_id(QuickCaptureField::Details);
        let due_id = quick_capture_field_id(QuickCaptureField::Due);
        assert_ne!(title_id, details_id);
        assert_ne!(details_id, due_id);
        assert_ne!(title_id, due_id);
    }

    #[test]
    fn ctrl_b_maps_to_sidebar_cycle_under_the_command_modifier() {
        assert_eq!(
            workspace_shortcut_message(Key::Character("b"), Modifiers::COMMAND),
            Some(AppMessage::ToggleSidebar),
            "Ctrl/Cmd+B must cycle the sidebar layout"
        );
        // Without the command modifier the keystroke belongs to the input.
        assert_eq!(
            workspace_shortcut_message(Key::Character("b"), Modifiers::NONE),
            None
        );

        // End-to-end through the same mapping the subscription uses.
        let mut state = LaunchOptions::default().boot();
        let _ = update(
            &mut state,
            workspace_shortcut_message(Key::Character("b"), Modifiers::COMMAND)
                .expect("Ctrl+B flips the sidebar to Undocked"),
        );
        assert_eq!(state.sidebar_mode, app::SidebarMode::Hidden);
        let _ = update(&mut state, AppMessage::ToggleSidebar);
        assert_eq!(state.sidebar_mode, app::SidebarMode::Docked);
    }

    #[test]
    fn escape_closes_overlay_even_when_captured_by_focused_input() {
        let window = iced::window::Id::unique();
        let make_key_press = |key: Key, modifiers: Modifiers, repeat: bool| {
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
        };

        let esc = make_key_press(
            Key::Named(iced::keyboard::key::Named::Escape),
            Modifiers::empty(),
            false,
        );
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
        let enter = make_key_press(
            Key::Named(iced::keyboard::key::Named::Enter),
            Modifiers::empty(),
            false,
        );
        assert_eq!(
            keyboard_event_to_message(enter.clone(), iced::event::Status::Captured, window),
            None
        );
        assert_eq!(
            keyboard_event_to_message(enter, iced::event::Status::Ignored, window),
            Some(UiMessage::App(AppMessage::SearchActivateSelected))
        );
    }

    #[test]
    fn held_shortcut_keys_do_not_re_toggle_modals_but_navigation_repeats_flow() {
        let window = iced::window::Id::unique();
        let make_key_press = |key: Key, modifiers: Modifiers, repeat: bool| {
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
        };

        // The FIRST press of each shortcut maps normally...
        assert_eq!(
            keyboard_event_to_message(
                make_key_press(
                    Key::Character("k".to_owned().into()),
                    Modifiers::COMMAND,
                    false
                ),
                iced::event::Status::Ignored,
                window,
            ),
            Some(UiMessage::App(AppMessage::ToggleSearch))
        );
        // ...but an auto-repeat of Ctrl+K / Ctrl+N / Ctrl+B must NOT
        // re-toggle the modal or re-cycle the sidebar.
        for key in ["k", "n", "b"] {
            assert_eq!(
                keyboard_event_to_message(
                    make_key_press(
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
        // A held `Esc` must not keep re-dispatching CloseOverlay.
        assert_eq!(
            keyboard_event_to_message(
                make_key_press(
                    Key::Named(iced::keyboard::key::Named::Escape),
                    Modifiers::empty(),
                    true,
                ),
                iced::event::Status::Captured,
                window,
            ),
            None,
            "repeat Esc must be swallowed"
        );

        // Search cursor navigation and the Tab cycle STAY repeatable so
        // holding the key scrolls through results/fields smoothly.
        assert_eq!(
            keyboard_event_to_message(
                make_key_press(
                    Key::Named(iced::keyboard::key::Named::ArrowDown),
                    Modifiers::empty(),
                    true,
                ),
                iced::event::Status::Ignored,
                window,
            ),
            Some(UiMessage::App(AppMessage::SearchMoveSelection(1)))
        );
        assert_eq!(
            keyboard_event_to_message(
                make_key_press(
                    Key::Named(iced::keyboard::key::Named::Tab),
                    Modifiers::empty(),
                    true,
                ),
                iced::event::Status::Ignored,
                window,
            ),
            Some(UiMessage::App(AppMessage::QuickCaptureCycleField {
                reverse: false,
            }))
        );

        // End-to-end: one Ctrl+K press opens Search; subsequent auto-repeats
        // produce no message at all, so the modal stays open exactly once.
        let mut state = LaunchOptions::default().boot();
        let UiMessage::App(open) = keyboard_event_to_message(
            make_key_press(
                Key::Character("k".to_owned().into()),
                Modifiers::COMMAND,
                false,
            ),
            iced::event::Status::Ignored,
            window,
        )
        .expect("first Ctrl+K press maps to an app message") else {
            panic!("Ctrl+K must map to UiMessage::App");
        };
        let _ = update(&mut state, open);
        assert!(state.search_open);
        assert_eq!(
            keyboard_event_to_message(
                make_key_press(
                    Key::Character("k".to_owned().into()),
                    Modifiers::COMMAND,
                    true
                ),
                iced::event::Status::Ignored,
                window,
            ),
            None,
            "auto-repeat produces no message, leaving Search open"
        );
    }
}
