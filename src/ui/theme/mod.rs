//! Design tokens and Iced theme construction.
//!
//! Values mirror `design/TOKENS.toml` (the source of truth). Keep the two in
//! sync when tokens change.

use crate::app::ThemeMode;
use iced::theme::Palette;
use iced::{Color, Theme};

/// Monochrome + red color set for one presentation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorTokens {
    pub background: &'static str,
    pub surface: &'static str,
    pub text_primary: &'static str,
    pub text_secondary: &'static str,
    pub divider: &'static str,
    pub accent: &'static str,
}

/// Light-mode tokens — mirror of `[light]` in design/TOKENS.toml.
pub const LIGHT_TOKENS: ColorTokens = ColorTokens {
    background: "#F4F4F4",
    surface: "#FFFFFF",
    text_primary: "#111111",
    text_secondary: "#737373",
    divider: "#E2E2E2",
    accent: "#D71920",
};

/// Dark-mode tokens — mirror of `[dark]` in design/TOKENS.toml.
pub const DARK_TOKENS: ColorTokens = ColorTokens {
    background: "#101010",
    surface: "#1C1C1C",
    text_primary: "#FFFFFF",
    text_secondary: "#A0A0A0",
    divider: "#303030",
    accent: "#E02D35",
};

/// Spacing scale (px) — mirror of `[spacing]` in design/TOKENS.toml.
pub mod spacing {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 16.0;
    pub const LG: f32 = 24.0;
    pub const XL: f32 = 32.0;
    pub const XXL: f32 = 48.0;
}

/// Corner-radius scale (px) — mirror of `[radius]` in design/TOKENS.toml.
pub mod radius {
    pub const SMALL: f32 = 6.0;
    pub const MEDIUM: f32 = 10.0;
    pub const LARGE: f32 = 16.0;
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
/// Phase 1 mapping: `background` ← token background, `text` ← text_primary,
/// `primary` ← accent; `success`/`warning`/`danger` reuse the monochrome
/// secondary / accent palette until semantic tokens exist.
pub fn palette_for(mode: ThemeMode) -> Palette {
    let tokens = tokens_for(mode);
    Palette {
        background: parse_hex(tokens.background),
        text: parse_hex(tokens.text_primary),
        primary: parse_hex(tokens.accent),
        success: parse_hex(tokens.text_secondary),
        warning: parse_hex(tokens.text_secondary),
        danger: parse_hex(tokens.accent),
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
        assert_eq!(LIGHT_TOKENS.background, "#F4F4F4");
        assert_eq!(LIGHT_TOKENS.surface, "#FFFFFF");
        assert_eq!(LIGHT_TOKENS.text_primary, "#111111");
        assert_eq!(LIGHT_TOKENS.text_secondary, "#737373");
        assert_eq!(LIGHT_TOKENS.divider, "#E2E2E2");
        assert_eq!(LIGHT_TOKENS.accent, "#D71920");
    }

    #[test]
    fn dark_tokens_match_design_spec() {
        assert_eq!(DARK_TOKENS.background, "#101010");
        assert_eq!(DARK_TOKENS.surface, "#1C1C1C");
        assert_eq!(DARK_TOKENS.text_primary, "#FFFFFF");
        assert_eq!(DARK_TOKENS.text_secondary, "#A0A0A0");
        assert_eq!(DARK_TOKENS.divider, "#303030");
        assert_eq!(DARK_TOKENS.accent, "#E02D35");
    }

    #[test]
    fn spacing_and_radius_tokens_match_design_spec() {
        assert_eq!((spacing::XS, spacing::SM, spacing::MD), (4.0, 8.0, 16.0));
        assert_eq!((spacing::LG, spacing::XL, spacing::XXL), (24.0, 32.0, 48.0));
        assert_eq!(
            (radius::SMALL, radius::MEDIUM, radius::LARGE),
            (6.0, 10.0, 16.0)
        );
    }

    #[test]
    fn parse_hex_produces_expected_components() {
        assert_eq!(parse_hex("#D71920"), color(0xD71920));
        assert_eq!(parse_hex("#101010"), color(0x101010));
        assert_eq!(parse_hex("#FFFFFF"), Color::WHITE);
    }

    #[test]
    fn palettes_use_token_colors_per_mode() {
        let light = palette_for(ThemeMode::Light);
        assert_eq!(light.background, color(0xF4F4F4));
        assert_eq!(light.text, color(0x111111));
        assert_eq!(light.primary, color(0xD71920));

        let dark = palette_for(ThemeMode::Dark);
        assert_eq!(dark.background, color(0x101010));
        assert_eq!(dark.text, color(0xFFFFFF));
        assert_eq!(dark.primary, color(0xE02D35));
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
