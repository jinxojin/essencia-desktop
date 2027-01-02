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

pub mod adw;
pub mod controls;
pub mod feedback;
pub mod state;
pub mod surfaces;
pub mod tape_deck;

use crate::app::{AppMessage, ThemeMode};
use crate::ui::theme::fonts::UI_FONT_SEMIBOLD;
use crate::ui::theme::{spacing, styles, typography};
use iced::widget::{Button, text};

pub use controls::{
    ANIMATED_TOGGLE_KNOB_SIZE, ANIMATED_TOGGLE_TRACK_HEIGHT, ANIMATED_TOGGLE_TRACK_WIDTH,
    ButtonVariant, COMPACT_CLOSE_SIZE, ICON_BUTTON_SIZE, InputExtras, InputHint,
    SEARCH_ACTION_SIZE, SIDEBAR_ICON_BUTTON_SIZE, SIDEBAR_ICON_SIZE, action_button,
    animated_toggle_switch, checkbox_glyph, checkbox_glyph_animated, checkbox_glyph_animated_pack,
    chip, chip_appearance, clickable_chip, clickable_pill_with_count, compact_close_icon_button,
    edit_icon_button_pack, edit_icon_pack, expand_collapse_button, expand_collapse_button_pack,
    expand_collapse_glyph, expand_collapse_glyph_pack, icon_button, icon_label_button,
    icon_label_button_fill, label_for_input, labeled_input, labeled_input_advanced,
    modal_close_control, modal_close_control_pack, model_selector_box, pill_toggle_switch,
    quiet_text_button, search_icon, search_icon_button, search_icon_button_pack, search_icon_pack,
    sidebar_dock_button, sidebar_dock_icon, sidebar_icon_button, sidebar_panel_icon, svg_icon,
    svg_icon_button, toggle_appearance, toggle_switch, trash_icon_button_pack, trash_icon_pack,
};
pub use feedback::{
    AI_DOT_SIZE, METRIC_SIZE, PICA_MASCOT_HEIGHT, PICA_MASCOT_WIDTH, SegmentState, TOAST_WIDTH,
    ai_processing_badge, confirmation_banner, empty_state, empty_state_with_mascot, error_banner,
    error_banner_style, error_banner_with_actions, inline_status_badge, loading_state,
    metric_display, pica_mascot, segment_color, segment_states, segmented_bar, status_indicator,
    toast_card,
};
pub use state::{ComponentState, state_badge};
pub use surfaces::{
    ModalAnchor, SIDEBAR_DRAWER_WIDTH, card_button, card_header, data_row, divider_strong,
    divider_subtle, keycap, keycap_label, list_row_button, media_frame, modal_header,
    modal_overlay, modal_overlay_animated, nav_item_appearance, page_header, section_card,
    sidebar_nav_item, sidebar_nav_pill_item, sidebar_nav_pill_item_with_badge,
    sidebar_overlay_drawer, surface_panel as panel, surface_raised_panel as raised_panel,
};

/// The theme toggle pill button (Light / Dark / Extra Dark OLED tiers).
pub fn theme_toggle(mode: ThemeMode) -> Button<'static, AppMessage> {
    let label = match mode {
        ThemeMode::Light => "Theme: Light",
        ThemeMode::Dark => "Theme: Dark",
        ThemeMode::ExtraDark => "Theme: Extra Dark",
    };
    Button::new(text(label).font(UI_FONT_SEMIBOLD).size(typography::SMALL))
        .padding([spacing::XS, spacing::MD])
        .style(styles::pill_button_style(mode, false))
        .on_press(AppMessage::ToggleTheme)
}
