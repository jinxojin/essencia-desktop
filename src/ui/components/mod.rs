//! Layer 2 — reusable Iced 0.14 component library.
//!
//! The five files here form the component kit:
//! * [`state`] — the five-state machine (`Idle/Running/NeedsInput/Done/Error`)
//!   with geometric glyphs, uppercase labels, and token-derived semantic colors.
//! * [`controls`] — buttons, icon buttons, chips, toggles, labeled inputs.
//! * [`surfaces`] — dividers, panels, sidebar nav, data rows.
//! * [`feedback`] — indicators, badges, segmented bars, metrics, empty/loading
//!   states, error banners.
//!
//! No DB/integration imports; colors come only from `crate::ui::theme`.

pub mod controls;
pub mod feedback;
pub mod state;
pub mod surfaces;

use crate::app::{AppMessage, ThemeMode};
use iced::widget::Button;

pub use controls::{
    ButtonVariant, ICON_BUTTON_SIZE, InputHint, action_button, chip, chip_appearance, icon_button,
    label_for_input, labeled_input, toggle_appearance, toggle_switch,
};
pub use feedback::{
    METRIC_SIZE, SegmentState, empty_state, error_banner, error_banner_style, inline_status_badge,
    loading_state, metric_display, segment_color, segment_states, segmented_bar, status_indicator,
};
pub use state::{ComponentState, state_badge};
pub use surfaces::{
    data_row, divider_strong, divider_subtle, nav_item_appearance, sidebar_nav_item,
    surface_panel as panel, surface_raised_panel as raised_panel,
};

/// The Light/Dark theme toggle button.
pub fn theme_toggle(mode: ThemeMode) -> Button<'static, AppMessage> {
    let label = match mode {
        ThemeMode::Light => "Theme: Light",
        ThemeMode::Dark => "Theme: Dark",
    };
    Button::new(label).on_press(AppMessage::ToggleTheme)
}
