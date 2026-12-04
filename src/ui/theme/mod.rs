//! Design tokens and Iced theme construction.
//!
//! Values mirror `design/TOKENS.toml` (the source of truth). Keep the two in
//! sync when tokens change.

pub mod fonts;
pub mod styles;

use crate::app::ThemeMode;
use iced::theme::Palette;
use iced::{Color, Theme};

/// Monochrome + red signal color set for one presentation mode.
///
/// `accent` is a signal color only; active controls use monochrome
/// inversion, never decorative red (see docs/DESIGN_SYSTEM.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorTokens {
    pub background: &'static str,
    pub surface: &'static str,
    pub surface_raised: &'static str,
    pub text_display: &'static str,
    pub text_primary: &'static str,
    pub text_secondary: &'static str,
    pub text_muted: &'static str,
    pub divider_subtle: &'static str,
    pub divider_strong: &'static str,
    pub accent: &'static str,
    pub accent_text: &'static str,
    pub accent_ink: &'static str,
    pub focus_ring: &'static str,
    pub success: &'static str,
    pub warning: &'static str,
    pub error: &'static str,
}

/// Light-mode tokens — mirror of `[colors.light]` in design/TOKENS.toml.
pub const LIGHT_TOKENS: ColorTokens = ColorTokens {
    background: "#F2F2F2",
    surface: "#FFFFFF",
    surface_raised: "#EAEAEA",
    text_display: "#111111",
    text_primary: "#1C1C1C",
    text_secondary: "#666666",
    text_muted: "#8C8C8C",
    divider_subtle: "#E2E2E2",
    divider_strong: "#CCCCCC",
    accent: "#D71921",
    accent_text: "#C2141C",
    accent_ink: "#FFFFFF",
    focus_ring: "#2563EB",
    success: "#15803D",
    warning: "#B45309",
    error: "#C2141C",
};

/// Dark-mode tokens — mirror of `[colors.dark]` in design/TOKENS.toml.
pub const DARK_TOKENS: ColorTokens = ColorTokens {
    background: "#000000",
    surface: "#0E0E0E",
    surface_raised: "#171717",
    text_display: "#FFFFFF",
    text_primary: "#EDEDED",
    text_secondary: "#8C8C8C",
    text_muted: "#5A5A5A",
    divider_subtle: "#222222",
    divider_strong: "#333333",
    accent: "#D71921",
    accent_text: "#FF4438",
    accent_ink: "#FFFFFF",
    focus_ring: "#3B82F6",
    success: "#22C55E",
    warning: "#F59E0B",
    error: "#FF4438",
};

/// Spacing scale (px) — mirror of `[spacing]` in design/TOKENS.toml.
pub mod spacing {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const SMD: f32 = 12.0;
    pub const MD: f32 = 16.0;
    pub const MLG: f32 = 20.0;
    pub const LG: f32 = 24.0;
    pub const XL: f32 = 32.0;
    pub const XXL: f32 = 48.0;
    pub const XXXL: f32 = 64.0;
}

/// Corner-radius scale (px) — mirror of `[radius]` in design/TOKENS.toml.
/// Cards never exceed `MEDIUM` (8px); there is no large radius.
pub mod radius {
    pub const NONE: f32 = 0.0;
    pub const SMALL: f32 = 6.0;
    pub const MEDIUM: f32 = 8.0;
    pub const PILL: f32 = 9999.0;
}

/// Motion durations (ms) — mirror of `[motion]` in design/TOKENS.toml.
/// No springs; hover feedback is opacity 0.8 or `surface_raised`.
pub mod motion {
    pub const MICRO_MS: u64 = 150;
    pub const TRANSITION_MS: u64 = 250;
    /// Opacity applied on hover states (0.8 of the base element).
    pub const HOVER_OPACITY: f32 = 0.8;
}

/// Typography scale (px) — mirror of `[typography.desktop]` in
/// design/TOKENS.toml. Roles and per-screen budgets live in the TOML.
pub mod typography {
    pub const DISPLAY: f32 = 36.0;
    pub const XL: f32 = 28.0;
    pub const LG: f32 = 22.0;
    pub const MD: f32 = 18.0;
    pub const BODY: f32 = 14.0;
    pub const SMALL: f32 = 13.0;
    pub const CAPTION: f32 = 11.0;
    pub const LINE_HEIGHT_HEADING: f32 = 1.2;
    pub const LINE_HEIGHT_BODY: f32 = 1.5;
}

/// Parses a `#rrggbb` design-token hex string into an [`iced::Color`].
///
/// Panics on malformed tokens — tokens are compile-time constants, so a bad
/// value is a programming error.
pub fn parse_hex(hex: &'static str) -> Color {
    hex.parse::<Color>()
        .unwrap_or_else(|_| panic!("invalid hex color token: {hex}"))
}

/// Builds the Iced [`Palette`] for a mode from the design tokens.
///
/// Mapping: `background` ← token background, `text` ← text_primary,
/// `primary` ← accent (the signal color), `success`/`warning`/`danger` ←
/// the semantic tokens. `accent_text` is the readable red *text* variant,
/// used for red text on surface tiers rather than as the palette primary.
pub fn palette_for(mode: ThemeMode) -> Palette {
    let tokens = tokens_for(mode);
    Palette {
        background: parse_hex(tokens.background),
        text: parse_hex(tokens.text_primary),
        primary: parse_hex(tokens.accent),
        success: parse_hex(tokens.success),
        warning: parse_hex(tokens.warning),
        danger: parse_hex(tokens.error),
    }
}

/// The color tokens for a presentation mode.
pub fn tokens_for(mode: ThemeMode) -> ColorTokens {
    match mode {
        ThemeMode::Light => LIGHT_TOKENS,
        ThemeMode::Dark => DARK_TOKENS,
    }
}

/// The Iced [`Theme`] for a presentation mode, built from design tokens.
pub fn theme_for(mode: ThemeMode) -> Theme {
    let name = match mode {
        ThemeMode::Light => "Open Essential Light",
        ThemeMode::Dark => "Open Essential Dark",
    };
    Theme::custom(name, palette_for(mode))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(hex: u32) -> Color {
        Color {
            r: ((hex >> 16) & 0xFF) as f32 / 255.0,
            g: ((hex >> 8) & 0xFF) as f32 / 255.0,
            b: (hex & 0xFF) as f32 / 255.0,
            a: 1.0,
        }
    }

    #[test]
    fn light_tokens_match_design_spec() {
        assert_eq!(LIGHT_TOKENS.background, "#F2F2F2");
        assert_eq!(LIGHT_TOKENS.surface, "#FFFFFF");
        assert_eq!(LIGHT_TOKENS.surface_raised, "#EAEAEA");
        assert_eq!(LIGHT_TOKENS.text_display, "#111111");
        assert_eq!(LIGHT_TOKENS.text_primary, "#1C1C1C");
        assert_eq!(LIGHT_TOKENS.text_secondary, "#666666");
        assert_eq!(LIGHT_TOKENS.text_muted, "#8C8C8C");
        assert_eq!(LIGHT_TOKENS.divider_subtle, "#E2E2E2");
        assert_eq!(LIGHT_TOKENS.divider_strong, "#CCCCCC");
        assert_eq!(LIGHT_TOKENS.accent, "#D71921");
        assert_eq!(LIGHT_TOKENS.accent_text, "#C2141C");
        assert_eq!(LIGHT_TOKENS.accent_ink, "#FFFFFF");
        assert_eq!(LIGHT_TOKENS.focus_ring, "#2563EB");
        assert_eq!(LIGHT_TOKENS.success, "#15803D");
        assert_eq!(LIGHT_TOKENS.warning, "#B45309");
        assert_eq!(LIGHT_TOKENS.error, "#C2141C");
    }

    #[test]
    fn dark_tokens_match_design_spec() {
        assert_eq!(DARK_TOKENS.background, "#000000");
        assert_eq!(DARK_TOKENS.surface, "#0E0E0E");
        assert_eq!(DARK_TOKENS.surface_raised, "#171717");
        assert_eq!(DARK_TOKENS.text_display, "#FFFFFF");
        assert_eq!(DARK_TOKENS.text_primary, "#EDEDED");
        assert_eq!(DARK_TOKENS.text_secondary, "#8C8C8C");
        assert_eq!(DARK_TOKENS.text_muted, "#5A5A5A");
        assert_eq!(DARK_TOKENS.divider_subtle, "#222222");
        assert_eq!(DARK_TOKENS.divider_strong, "#333333");
        assert_eq!(DARK_TOKENS.accent, "#D71921");
        assert_eq!(DARK_TOKENS.accent_text, "#FF4438");
        assert_eq!(DARK_TOKENS.accent_ink, "#FFFFFF");
        assert_eq!(DARK_TOKENS.focus_ring, "#3B82F6");
        assert_eq!(DARK_TOKENS.success, "#22C55E");
        assert_eq!(DARK_TOKENS.warning, "#F59E0B");
        assert_eq!(DARK_TOKENS.error, "#FF4438");
    }

    #[test]
    fn shared_tokens_are_identical_across_modes() {
        // The signal accent and the ink on it do not change between modes.
        assert_eq!(LIGHT_TOKENS.accent, DARK_TOKENS.accent);
        assert_eq!(LIGHT_TOKENS.accent_ink, DARK_TOKENS.accent_ink);
    }

    #[test]
    fn spacing_and_radius_tokens_match_design_spec() {
        assert_eq!(
            (spacing::XS, spacing::SM, spacing::SMD, spacing::MD),
            (4.0, 8.0, 12.0, 16.0)
        );
        assert_eq!((spacing::MLG, spacing::LG, spacing::XL), (20.0, 24.0, 32.0));
        assert_eq!((spacing::XXL, spacing::XXXL), (48.0, 64.0));
        assert_eq!((radius::NONE, radius::SMALL), (0.0, 6.0));
        assert_eq!((radius::MEDIUM, radius::PILL), (8.0, 9999.0));
    }

    #[test]
    fn motion_and_typography_tokens_match_design_spec() {
        assert_eq!((motion::MICRO_MS, motion::TRANSITION_MS), (150, 250));
        assert_eq!(motion::HOVER_OPACITY, 0.8);
        assert_eq!(
            (typography::DISPLAY, typography::XL, typography::LG),
            (36.0, 28.0, 22.0)
        );
        assert_eq!((typography::MD, typography::BODY), (18.0, 14.0));
        assert_eq!((typography::SMALL, typography::CAPTION), (13.0, 11.0));
        assert_eq!(
            (
                typography::LINE_HEIGHT_HEADING,
                typography::LINE_HEIGHT_BODY
            ),
            (1.2, 1.5)
        );
    }

    #[test]
    fn parse_hex_produces_expected_components() {
        assert_eq!(parse_hex("#D71921"), color(0xD71921));
        assert_eq!(parse_hex("#0E0E0E"), color(0x0E0E0E));
        assert_eq!(parse_hex("#FFFFFF"), Color::WHITE);
    }

    #[test]
    fn palettes_use_token_colors_per_mode() {
        let light = palette_for(ThemeMode::Light);
        assert_eq!(light.background, color(0xF2F2F2));
        assert_eq!(light.text, color(0x1C1C1C));
        assert_eq!(light.primary, color(0xD71921));
        assert_eq!(light.success, color(0x15803D));
        assert_eq!(light.warning, color(0xB45309));
        assert_eq!(light.danger, color(0xC2141C));

        let dark = palette_for(ThemeMode::Dark);
        assert_eq!(dark.background, color(0x000000));
        assert_eq!(dark.text, color(0xEDEDED));
        assert_eq!(dark.primary, color(0xD71921));
        assert_eq!(dark.success, color(0x22C55E));
        assert_eq!(dark.warning, color(0xF59E0B));
        assert_eq!(dark.danger, color(0xFF4438));
    }

    #[test]
    fn themes_per_mode_expose_their_palettes() {
        assert_eq!(
            theme_for(ThemeMode::Light).palette(),
            palette_for(ThemeMode::Light)
        );
        assert_eq!(
            theme_for(ThemeMode::Dark).palette(),
            palette_for(ThemeMode::Dark)
        );
        assert_ne!(
            theme_for(ThemeMode::Light).palette(),
            theme_for(ThemeMode::Dark).palette()
        );
    }
}
