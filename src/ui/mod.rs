//! Layer 2 — Iced 0.14 UI shell.
//!
//! Depends on [`crate::app`] and `iced` only. This layer must never import
//! `crate::database` or `crate::integrations`.

pub mod components;
pub mod theme;
pub mod views;

use crate::app::{APP_TITLE, AppMessage, AppState};

/// Runs the Phase 1 Iced application: title, status placeholder, and
/// Light/Dark theme toggle.
pub fn run() -> iced::Result {
    iced::application(crate::app::boot, update, views::root)
        .theme(|state: &AppState| theme::theme_for(state.theme))
        .title(APP_TITLE)
        .run()
}

/// Bridges UI messages into the pure app-core transition.
fn update(state: &mut AppState, message: AppMessage) {
    crate::app::update(state, message);
}
