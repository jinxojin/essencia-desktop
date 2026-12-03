//! Layer 1 — pure application core.
//!
//! This module must never import `iced`, `crate::database`, or
//! `crate::integrations`. It holds application state, messages, and
//! state-transition logic in plain Rust.

use tracing::debug;

/// Presentation mode toggled by the user (Light / Dark).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

impl ThemeMode {
    /// The opposite of the current mode.
    pub fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }
}

/// Messages the UI layer can send to the app core.
///
/// Phase 1 keeps this intentionally tiny — no chat/MCP product messages yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMessage {
    /// Switch between light and dark themes.
    ToggleTheme,
}

/// Minimal Phase 1 application state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    /// Current presentation mode.
    pub theme: ThemeMode,
    /// Status placeholder shown in the shell.
    pub status: String,
}

/// Initial status line for the placeholder.
pub const INITIAL_STATUS: &str = "Ready — no provider connected";

/// Application window/shell title.
pub const APP_TITLE: &str = "Open Essential";

/// Initial application state (light theme, placeholder status).
pub fn boot() -> AppState {
    AppState {
        theme: ThemeMode::Light,
        status: INITIAL_STATUS.to_owned(),
    }
}

/// Pure state transition — the only Phase 1 message toggles the theme.
pub fn update(state: &mut AppState, message: AppMessage) {
    match message {
        AppMessage::ToggleTheme => {
            state.theme = state.theme.toggled();
            debug!(theme = ?state.theme, "theme toggled");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boots_with_light_theme_and_placeholder_status() {
        let state = boot();
        assert_eq!(state.theme, ThemeMode::Light);
        assert_eq!(state.status, INITIAL_STATUS);
    }

    #[test]
    fn toggle_switches_light_to_dark() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleTheme);
        assert_eq!(state.theme, ThemeMode::Dark);
    }

    #[test]
    fn toggling_twice_returns_to_light() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleTheme);
        update(&mut state, AppMessage::ToggleTheme);
        assert_eq!(state.theme, ThemeMode::Light);
    }

    #[test]
    fn theme_toggle_does_not_touch_status() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleTheme);
        assert_eq!(state.status, INITIAL_STATUS);
    }

    #[test]
    fn mode_toggle_is_involutive() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            assert_eq!(mode.toggled().toggled(), mode);
        }
    }
}
