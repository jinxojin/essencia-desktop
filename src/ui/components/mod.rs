//! Reusable Phase 1 widgets. No DB/integration imports.

use crate::app::{AppMessage, ThemeMode};
use iced::widget::Button;

/// The Light/Dark theme toggle button.
pub fn theme_toggle(mode: ThemeMode) -> Button<'static, AppMessage> {
    let label = match mode {
        ThemeMode::Light => "Theme: Light",
        ThemeMode::Dark => "Theme: Dark",
    };
    Button::new(label).on_press(AppMessage::ToggleTheme)
}
