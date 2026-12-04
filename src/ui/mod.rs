//! Layer 2 — Iced 0.14 UI shell.
//!
//! Depends on [`crate::app`] and `iced` only. This layer must never import
//! `crate::database` or `crate::integrations`.

pub mod components;
pub mod theme;
pub mod views;

use crate::app::{APP_TITLE, AppMessage, AppState};

/// Runs the Iced application with the bundled OFL fonts registered, the
/// token-derived theme, and Geist as the default family.
pub fn run() -> iced::Result {
    let mut app = iced::application(crate::app::boot, update, views::root)
        .theme(|state: &AppState| theme::theme_for(state.theme))
        .title(APP_TITLE);

    for font_bytes in theme::fonts::ALL_FONTS {
        app = app.font(*font_bytes);
    }

    app.default_font(theme::fonts::UI_FONT).run()
}

/// Bridges UI messages into the pure app-core transition.
fn update(state: &mut AppState, message: AppMessage) {
    crate::app::update(state, message);
}
