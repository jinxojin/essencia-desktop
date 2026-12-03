//! Integration tests across the 5-layer boundaries: pure app state drives
//! theme selection, and boundary stub types stay inert.

use open_essential::app::{AppMessage, ThemeMode, boot, update};
use open_essential::database::DatabaseConfig;
use open_essential::integrations::IntegrationRegistry;
use open_essential::platform::PlatformTarget;
use open_essential::services::ServiceRegistry;
use open_essential::ui::theme::{DARK_TOKENS, LIGHT_TOKENS, palette_for, theme_for};

#[test]
fn app_state_transitions_drive_theme_selection() {
    let mut state = boot();
    assert_eq!(
        theme_for(state.theme).palette(),
        palette_for(ThemeMode::Light)
    );

    update(&mut state, AppMessage::ToggleTheme);
    assert_eq!(state.theme, ThemeMode::Dark);
    assert_eq!(
        theme_for(state.theme).palette(),
        palette_for(ThemeMode::Dark)
    );

    assert_eq!(
        theme_for(ThemeMode::Light).palette().primary,
        open_essential::ui::theme::parse_hex(LIGHT_TOKENS.accent)
    );
    assert_eq!(
        theme_for(ThemeMode::Dark).palette().primary,
        open_essential::ui::theme::parse_hex(DARK_TOKENS.accent)
    );
}

#[test]
fn boundary_stubs_are_inert_in_phase_1() {
    assert_eq!(DatabaseConfig::PLACEHOLDER.filename, "open-essential.db");
    assert_eq!(IntegrationRegistry::new(), IntegrationRegistry::default());
    assert_eq!(ServiceRegistry::new(), ServiceRegistry);
    assert!(!PlatformTarget::detect().os.is_empty());
}
