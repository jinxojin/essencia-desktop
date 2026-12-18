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
    ANIMATED_TOGGLE_KNOB_SIZE, ANIMATED_TOGGLE_TRACK_HEIGHT, ANIMATED_TOGGLE_TRACK_WIDTH,
    ButtonVariant, COMPACT_CLOSE_SIZE, ICON_BUTTON_SIZE, InputExtras, InputHint,
    SEARCH_ACTION_SIZE, SIDEBAR_ICON_BUTTON_SIZE, SIDEBAR_ICON_SIZE, action_button,
    animated_toggle_switch, checkbox_glyph, checkbox_glyph_animated, chip, chip_appearance,
    clickable_chip, clickable_pill_with_count, icon_button, label_for_input, labeled_input,
    labeled_input_advanced, modal_close_control, quiet_text_button, search_icon,
    search_icon_button, sidebar_dock_button, sidebar_dock_icon, sidebar_icon_button,
    sidebar_panel_icon, toggle_appearance, toggle_switch,
};
pub use feedback::{
    AI_DOT_SIZE, METRIC_SIZE, SegmentState, ai_processing_badge, confirmation_banner, empty_state,
    error_banner, error_banner_style, inline_status_badge, loading_state, metric_display,
    segment_color, segment_states, segmented_bar, status_indicator,
};
pub use state::{ComponentState, state_badge};
pub use surfaces::{
    ModalAnchor, SIDEBAR_DRAWER_WIDTH, card_button, data_row, divider_strong, divider_subtle,
    keycap, list_row_button, media_frame, modal_overlay, modal_overlay_animated,
    nav_item_appearance, sidebar_nav_item, sidebar_overlay_drawer, surface_panel as panel,
    surface_raised_panel as raised_panel,
};

/// The theme toggle button (Light / Dark / Extra Dark OLED tiers).
pub fn theme_toggle(mode: ThemeMode) -> Button<'static, AppMessage> {
    let label = match mode {
        ThemeMode::Light => "Theme: Light",
        ThemeMode::Dark => "Theme: Dark",
        ThemeMode::ExtraDark => "Theme: Extra Dark",
    };
    Button::new(label).on_press(AppMessage::ToggleTheme)
}
