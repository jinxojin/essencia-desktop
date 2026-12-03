//! Phase 1 root view: title, status placeholder, theme toggle.
//! Intentionally minimal — no chat/MCP product UI yet.

use crate::app::{AppMessage, AppState};
use crate::ui::components::theme_toggle;
use crate::ui::theme::spacing;
use iced::widget::{Column, column, text};

/// The application's root widget.
pub fn root(state: &AppState) -> Column<'_, AppMessage> {
    column![
        text(crate::app::APP_TITLE).size(32),
        text(state.status.clone()).size(16),
        theme_toggle(state.theme),
    ]
    .spacing(spacing::MD)
    .padding(spacing::LG)
}
