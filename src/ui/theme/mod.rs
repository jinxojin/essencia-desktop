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
    pub essential_yellow: &'static str,
    pub essential_yellow_ink: &'static str,
    pub essential_yellow_text: &'static str,
    pub essential_yellow_surface: &'static str,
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
    essential_yellow: "#F5C400",
    essential_yellow_ink: "#111111",
    essential_yellow_text: "#7A5900",
    essential_yellow_surface: "#FDF6D8",
};

/// Dark-mode tokens — mirror of `[colors.dark]` in design/TOKENS.toml:
/// Nothing's layered neutral dark grays (Milestone A1).
pub const DARK_TOKENS: ColorTokens = ColorTokens {
    background: "#111111",
    surface: "#1A1A1A",
    surface_raised: "#242424",
    text_display: "#FFFFFF",
    text_primary: "#EDEDED",
    text_secondary: "#9A9A9A",
    text_muted: "#6B6B6B",
    divider_subtle: "#2A2A2A",
    divider_strong: "#3D3D3D",
    accent: "#D71921",
    accent_text: "#FF4438",
    accent_ink: "#FFFFFF",
    focus_ring: "#3B82F6",
    success: "#22C55E",
    warning: "#F59E0B",
    error: "#FF4438",
    essential_yellow: "#FFD400",
    essential_yellow_ink: "#111111",
    essential_yellow_text: "#FFD400",
    essential_yellow_surface: "#2B2510",
};

/// Extra Dark (OLED) tokens — mirror of `[colors.extra_dark]` in
/// design/TOKENS.toml: pure black base for OLED displays.
pub const EXTRA_DARK_TOKENS: ColorTokens = ColorTokens {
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
    essential_yellow: "#FFD400",
    essential_yellow_ink: "#111111",
    essential_yellow_text: "#FFD400",
    essential_yellow_surface: "#221D0A",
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
/// Surfaces (cards/panels) use `MEDIUM` (20px; overwritten from the
/// previous 8px cap, 2026-12-14 official-reference rework).
pub mod radius {
    pub const NONE: f32 = 0.0;
    pub const SMALL: f32 = 6.0;
    pub const MEDIUM: f32 = 20.0;
    pub const PILL: f32 = 9999.0;
}

/// A damped-spring motion preset — mirror of one `[motion.springs.*]` table
/// in design/TOKENS.toml.
///
/// `stiffness`/`damping`/`mass` parameter the spring; the motion stops once
/// the distance to target falls below `settle_epsilon` and the velocity
/// falls below `velocity_epsilon`. Every preset is deliberately underdamped
/// (damping ratio ζ = damping / (2·√(stiffness·mass)) < 1) for a playful
/// overshoot-and-settle feel (see docs/DESIGN_SYSTEM.md §5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringToken {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
    pub settle_epsilon: f32,
    pub velocity_epsilon: f32,
}

impl SpringToken {
    /// Damping ratio ζ = damping / (2·√(stiffness·mass)). Below 1 means the
    /// spring overshoots and settles playfully instead of sliding in.
    pub fn damping_ratio(&self) -> f32 {
        self.damping / (2.0 * (self.stiffness * self.mass).sqrt())
    }
}

/// Motion durations (ms) — mirror of `[motion]` in design/TOKENS.toml.
/// Springs are enabled; hover feedback is opacity 0.8 or `surface_raised`.
pub mod motion {
    use super::SpringToken;

    pub const MICRO_MS: u64 = 150;
    pub const TRANSITION_MS: u64 = 250;
    /// Mirror of `spring` in `[motion]`: damped-spring feel is on.
    pub const SPRING_ENABLED: bool = true;
    /// Opacity applied on hover states (0.8 of the base element).
    pub const HOVER_OPACITY: f32 = 0.8;

    /// Damped-spring presets — mirror of `[motion.springs.*]`.
    pub mod springs {
        use super::SpringToken;

        /// Micro-controls: chips, switches, buttons (snappy, playful).
        pub const SNAPPY: SpringToken = SpringToken {
            stiffness: 520.0,
            damping: 28.0,
            mass: 1.0,
            settle_epsilon: 0.001,
            velocity_epsilon: 0.005,
        };
        /// Sidebar/drawer slides.
        pub const DRAWER: SpringToken = SpringToken {
            stiffness: 380.0,
            damping: 30.0,
            mass: 1.0,
            settle_epsilon: 0.001,
            velocity_epsilon: 0.005,
        };
        /// Modals and the detail inspector.
        pub const MODAL: SpringToken = SpringToken {
            stiffness: 440.0,
            damping: 29.0,
            mass: 1.0,
            settle_epsilon: 0.001,
            velocity_epsilon: 0.005,
        };
    }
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
        ThemeMode::ExtraDark => EXTRA_DARK_TOKENS,
    }
}

/// The Iced [`Theme`] for a presentation mode, built from design tokens.
pub fn theme_for(mode: ThemeMode) -> Theme {
    let name = match mode {
        ThemeMode::Light => "Essencia Light",
        ThemeMode::Dark => "Essencia Dark",
        ThemeMode::ExtraDark => "Essencia Extra Dark",
    };
    Theme::custom(name, palette_for(mode))
}

/// Mobile-parity active highlight fill (never red): Essential Yellow in
/// Light, crisp near-white inversion in Dark/Extra Dark.
pub fn highlight_fill(mode: ThemeMode) -> Color {
    match mode {
        ThemeMode::Light => parse_hex("#F5C400"),
        ThemeMode::Dark | ThemeMode::ExtraDark => parse_hex("#EDEDED"),
    }
}

/// Mobile-parity ink painted on top of [`highlight_fill`].
pub fn highlight_ink(mode: ThemeMode) -> Color {
    match mode {
        ThemeMode::Light | ThemeMode::Dark => parse_hex("#111111"),
        ThemeMode::ExtraDark => parse_hex("#000000"),
    }
}

/// Mobile-parity stronger neutral border/glyph grey for crisp separation
/// without jumping to full primary ink.
pub fn grey_strong(mode: ThemeMode) -> Color {
    match mode {
        ThemeMode::Light => parse_hex("#999999"),
        ThemeMode::Dark => parse_hex("#555555"),
        ThemeMode::ExtraDark => parse_hex("#4D4D4D"),
    }
}

/// Card/panel hairline derived without modifying `design/TOKENS.toml`:
/// uses `divider_subtle` in Light/Dark and promotes to `divider_strong`
/// (`#333333`) in Extra Dark so card outlines stay legible on OLED black.
pub fn card_border(mode: ThemeMode) -> Color {
    let tokens = tokens_for(mode);
    match mode {
        ThemeMode::Light | ThemeMode::Dark => parse_hex(tokens.divider_subtle),
        ThemeMode::ExtraDark => parse_hex(tokens.divider_strong),
    }
}

/// Elevated surface helper for modals/floating panels sitting on the page
/// background. Fixes Light's inverted `surface_raised` (`#EAEAEA` < `#F2F2F2`
/// bg) by returning `#FFFFFF` in Light while keeping `surface_raised` in
/// Dark (`#242424`) and Extra Dark (`#171717`).
pub fn surface_elevated(mode: ThemeMode) -> Color {
    match mode {
        ThemeMode::Light => parse_hex("#FFFFFF"),
        ThemeMode::Dark | ThemeMode::ExtraDark => parse_hex(tokens_for(mode).surface_raised),
    }
}

/// Subtle inset surface helper for inner selector boxes sitting inside a
/// `surface` card: `#F6F6F6` on Light `#FFFFFF` cards (instead of the darker
/// `#EAEAEA` `surface_raised`), matching `surface_raised` on Dark/Extra Dark.
pub fn surface_inset(mode: ThemeMode) -> Color {
    match mode {
        ThemeMode::Light => parse_hex("#F6F6F6"),
        ThemeMode::Dark | ThemeMode::ExtraDark => parse_hex(tokens_for(mode).surface_raised),
    }
}

/// Derived tonal surface for the docked sidebar and inspector split panes:
/// gives calm GNOME Adwaita separation from both the workspace canvas and
/// boxed-list cards without modifying `design/TOKENS.toml`.
pub fn sidebar_surface(mode: ThemeMode) -> Color {
    let tokens = tokens_for(mode);
    match mode {
        ThemeMode::Light => parse_hex(tokens.surface_raised),
        ThemeMode::Dark | ThemeMode::ExtraDark => styles::mix_colors(
            parse_hex(tokens.background),
            parse_hex(tokens.surface),
            0.55,
        ),
    }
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
        assert_eq!(LIGHT_TOKENS.essential_yellow, "#F5C400");
        assert_eq!(LIGHT_TOKENS.essential_yellow_ink, "#111111");
        assert_eq!(LIGHT_TOKENS.essential_yellow_text, "#7A5900");
        assert_eq!(LIGHT_TOKENS.essential_yellow_surface, "#FDF6D8");
    }

    #[test]
    fn dark_tokens_match_design_spec() {
        // Nothing's layered neutral dark grays (Milestone A1).
        assert_eq!(DARK_TOKENS.background, "#111111");
        assert_eq!(DARK_TOKENS.surface, "#1A1A1A");
        assert_eq!(DARK_TOKENS.surface_raised, "#242424");
        assert_eq!(DARK_TOKENS.text_display, "#FFFFFF");
        assert_eq!(DARK_TOKENS.text_primary, "#EDEDED");
        assert_eq!(DARK_TOKENS.text_secondary, "#9A9A9A");
        assert_eq!(DARK_TOKENS.text_muted, "#6B6B6B");
        assert_eq!(DARK_TOKENS.divider_subtle, "#2A2A2A");
        assert_eq!(DARK_TOKENS.divider_strong, "#3D3D3D");
        assert_eq!(DARK_TOKENS.accent, "#D71921");
        assert_eq!(DARK_TOKENS.accent_text, "#FF4438");
        assert_eq!(DARK_TOKENS.accent_ink, "#FFFFFF");
        assert_eq!(DARK_TOKENS.focus_ring, "#3B82F6");
        assert_eq!(DARK_TOKENS.success, "#22C55E");
        assert_eq!(DARK_TOKENS.warning, "#F59E0B");
        assert_eq!(DARK_TOKENS.error, "#FF4438");
        assert_eq!(DARK_TOKENS.essential_yellow, "#FFD400");
        assert_eq!(DARK_TOKENS.essential_yellow_ink, "#111111");
        assert_eq!(DARK_TOKENS.essential_yellow_text, "#FFD400");
        assert_eq!(DARK_TOKENS.essential_yellow_surface, "#2B2510");
    }

    #[test]
    fn extra_dark_tokens_match_design_spec() {
        // Pure OLED black tier nested under Dark mode.
        assert_eq!(EXTRA_DARK_TOKENS.background, "#000000");
        assert_eq!(EXTRA_DARK_TOKENS.surface, "#0E0E0E");
        assert_eq!(EXTRA_DARK_TOKENS.surface_raised, "#171717");
        assert_eq!(EXTRA_DARK_TOKENS.text_display, "#FFFFFF");
        assert_eq!(EXTRA_DARK_TOKENS.text_primary, "#EDEDED");
        assert_eq!(EXTRA_DARK_TOKENS.text_secondary, "#8C8C8C");
        assert_eq!(EXTRA_DARK_TOKENS.text_muted, "#5A5A5A");
        assert_eq!(EXTRA_DARK_TOKENS.divider_subtle, "#222222");
        assert_eq!(EXTRA_DARK_TOKENS.divider_strong, "#333333");
        assert_eq!(EXTRA_DARK_TOKENS.accent, "#D71921");
        assert_eq!(EXTRA_DARK_TOKENS.accent_text, "#FF4438");
        assert_eq!(EXTRA_DARK_TOKENS.accent_ink, "#FFFFFF");
        assert_eq!(EXTRA_DARK_TOKENS.focus_ring, "#3B82F6");
        assert_eq!(EXTRA_DARK_TOKENS.success, "#22C55E");
        assert_eq!(EXTRA_DARK_TOKENS.warning, "#F59E0B");
        assert_eq!(EXTRA_DARK_TOKENS.error, "#FF4438");
        assert_eq!(EXTRA_DARK_TOKENS.essential_yellow, "#FFD400");
        assert_eq!(EXTRA_DARK_TOKENS.essential_yellow_ink, "#111111");
        assert_eq!(EXTRA_DARK_TOKENS.essential_yellow_text, "#FFD400");
        assert_eq!(EXTRA_DARK_TOKENS.essential_yellow_surface, "#221D0A");
    }

    #[test]
    fn essential_yellow_is_defined_in_all_three_palettes() {
        assert!(!LIGHT_TOKENS.essential_yellow.is_empty());
        assert!(!DARK_TOKENS.essential_yellow.is_empty());
        assert!(!EXTRA_DARK_TOKENS.essential_yellow.is_empty());
        // The dark tiers share the identical yellow signal pair.
        assert_eq!(
            DARK_TOKENS.essential_yellow,
            EXTRA_DARK_TOKENS.essential_yellow
        );
        assert_eq!(
            DARK_TOKENS.essential_yellow_ink,
            EXTRA_DARK_TOKENS.essential_yellow_ink
        );
        assert_eq!(
            DARK_TOKENS.essential_yellow_text,
            EXTRA_DARK_TOKENS.essential_yellow_text
        );
    }

    #[test]
    fn tokens_toml_mirrors_the_rust_token_structs() {
        // design/TOKENS.toml is the source of truth: every color key in each
        // palette section must equal the matching Rust constant exactly.
        let toml_src = include_str!("../../../design/TOKENS.toml");
        let palettes: [(&str, ColorTokens); 3] = [
            ("[colors.light]", LIGHT_TOKENS),
            ("[colors.dark]", DARK_TOKENS),
            ("[colors.extra_dark]", EXTRA_DARK_TOKENS),
        ];
        for (section, tokens) in palettes {
            let mut in_section = false;
            let mut checked = 0usize;
            for line in toml_src.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if line.starts_with('[') {
                    in_section = line == section;
                    continue;
                }
                if !in_section {
                    continue;
                }
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                let key = key.trim();
                let value = value.trim().trim_matches('"');
                let rust: &'static str = match key {
                    "background" => tokens.background,
                    "surface" => tokens.surface,
                    "surface_raised" => tokens.surface_raised,
                    "text_display" => tokens.text_display,
                    "text_primary" => tokens.text_primary,
                    "text_secondary" => tokens.text_secondary,
                    "text_muted" => tokens.text_muted,
                    "divider_subtle" => tokens.divider_subtle,
                    "divider_strong" => tokens.divider_strong,
                    "accent" => tokens.accent,
                    "accent_text" => tokens.accent_text,
                    "accent_ink" => tokens.accent_ink,
                    "focus_ring" => tokens.focus_ring,
                    "success" => tokens.success,
                    "warning" => tokens.warning,
                    "error" => tokens.error,
                    "essential_yellow" => tokens.essential_yellow,
                    "essential_yellow_ink" => tokens.essential_yellow_ink,
                    "essential_yellow_text" => tokens.essential_yellow_text,
                    "essential_yellow_surface" => tokens.essential_yellow_surface,
                    other => panic!("non-canonical color key in {section}: {other}"),
                };
                assert_eq!(rust, value, "{section}.{key} mismatch");
                checked += 1;
            }
            assert_eq!(checked, 20, "section {section} must define 20 color tokens");
        }
    }

    #[test]
    fn shared_tokens_are_identical_across_modes() {
        // The signal accent and the ink on it do not change between modes.
        assert_eq!(LIGHT_TOKENS.accent, DARK_TOKENS.accent);
        assert_eq!(LIGHT_TOKENS.accent, EXTRA_DARK_TOKENS.accent);
        assert_eq!(LIGHT_TOKENS.accent_ink, DARK_TOKENS.accent_ink);
        assert_eq!(LIGHT_TOKENS.accent_ink, EXTRA_DARK_TOKENS.accent_ink);
        // Dark and Extra Dark share display/primary text and the red text tier.
        assert_eq!(DARK_TOKENS.text_display, EXTRA_DARK_TOKENS.text_display);
        assert_eq!(DARK_TOKENS.text_primary, EXTRA_DARK_TOKENS.text_primary);
        assert_eq!(DARK_TOKENS.accent_text, EXTRA_DARK_TOKENS.accent_text);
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
        assert_eq!((radius::MEDIUM, radius::PILL), (20.0, 9999.0));
    }

    #[test]
    fn motion_and_typography_tokens_match_design_spec() {
        assert_eq!((motion::MICRO_MS, motion::TRANSITION_MS), (150, 250));
        assert_eq!(motion::HOVER_OPACITY, 0.8);
        // `spring = true` is a compile-time mirror of the TOML token.
        const { assert!(motion::SPRING_ENABLED) };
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
    fn spring_presets_match_design_tokens() {
        assert_eq!(
            (
                motion::springs::SNAPPY.stiffness,
                motion::springs::SNAPPY.damping,
                motion::springs::SNAPPY.mass
            ),
            (520.0, 28.0, 1.0)
        );
        assert_eq!(
            (
                motion::springs::DRAWER.stiffness,
                motion::springs::DRAWER.damping,
                motion::springs::DRAWER.mass
            ),
            (380.0, 30.0, 1.0)
        );
        assert_eq!(
            (
                motion::springs::MODAL.stiffness,
                motion::springs::MODAL.damping,
                motion::springs::MODAL.mass
            ),
            (440.0, 29.0, 1.0)
        );
        for preset in [
            motion::springs::SNAPPY,
            motion::springs::DRAWER,
            motion::springs::MODAL,
        ] {
            assert_eq!(preset.settle_epsilon, 0.001);
            assert_eq!(preset.velocity_epsilon, 0.005);
        }
    }

    #[test]
    fn spring_presets_are_underdamped_playful() {
        // ζ = damping / (2·√(stiffness·mass)) < 1 for every preset: all
        // presets overshoot and settle playfully, none is critically damped.
        let snappy = motion::springs::SNAPPY.damping_ratio();
        let drawer = motion::springs::DRAWER.damping_ratio();
        let modal = motion::springs::MODAL.damping_ratio();
        for zeta in [snappy, drawer, modal] {
            assert!(zeta > 0.0 && zeta < 1.0, "preset not underdamped: {zeta}");
        }
        // snappy is the springiest of the three.
        assert!(snappy < modal && modal < drawer);
        assert!((snappy - 28.0 / (2.0 * 520.0f32.sqrt())).abs() < 1e-5);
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
        assert_eq!(dark.background, color(0x111111));
        assert_eq!(dark.text, color(0xEDEDED));
        assert_eq!(dark.primary, color(0xD71921));
        assert_eq!(dark.success, color(0x22C55E));
        assert_eq!(dark.warning, color(0xF59E0B));
        assert_eq!(dark.danger, color(0xFF4438));

        let extra_dark = palette_for(ThemeMode::ExtraDark);
        assert_eq!(extra_dark.background, color(0x000000));
        assert_eq!(extra_dark.text, color(0xEDEDED));
        assert_eq!(extra_dark.primary, color(0xD71921));
        assert_eq!(extra_dark.success, color(0x22C55E));
        assert_eq!(extra_dark.warning, color(0xF59E0B));
        assert_eq!(extra_dark.danger, color(0xFF4438));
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
        assert_eq!(
            theme_for(ThemeMode::ExtraDark).palette(),
            palette_for(ThemeMode::ExtraDark)
        );
        assert_ne!(
            theme_for(ThemeMode::Light).palette(),
            theme_for(ThemeMode::Dark).palette()
        );
        assert_ne!(
            theme_for(ThemeMode::Dark).palette(),
            theme_for(ThemeMode::ExtraDark).palette()
        );
    }

    // --- WCAG 2.1 AA contrast audit (Phase 2 parity + Phase 7) ----------
    //
    // Pure sRGB math over the hex token strings: relative luminance per
    // WCAG 2.1, then the (L1 + 0.05) / (L2 + 0.05) contrast ratio. Body
    // text must reach 4.5:1; large text (≥18px bold / ≥24px), UI parts,
    // and the focus ring must reach 3.0:1. `design/TOKENS.toml` is the
    // source of truth and is NEVER adjusted here — marginal pairs are
    // recorded as findings in docs/ACCESSIBILITY.md instead.
    fn wcag_luminance(hex: &str) -> f64 {
        let value = u32::from_str_radix(&hex[1..], 16).expect("token is #RRGGBB");
        let channel = |shift: u32| {
            let c = ((value >> shift) & 0xFF) as f64 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    /// WCAG 2.1 contrast ratio between two `#RRGGBB` tokens (1.0..21.0).
    fn contrast_ratio(foreground: &str, background: &str) -> f64 {
        let mut a = wcag_luminance(foreground);
        let mut b = wcag_luminance(background);
        if a < b {
            std::mem::swap(&mut a, &mut b);
        }
        (a + 0.05) / (b + 0.05)
    }

    fn assert_body_pair(foreground: &str, background: &str, label: &str) {
        let ratio = contrast_ratio(foreground, background);
        assert!(ratio >= 4.5, "{label}: {ratio:.2}:1 < 4.5:1 (AA body)");
    }

    fn assert_ui_pair(foreground: &str, background: &str, label: &str) {
        let ratio = contrast_ratio(foreground, background);
        assert!(ratio >= 3.0, "{label}: {ratio:.2}:1 < 3.0:1 (AA UI/large)");
    }

    /// (foreground, background) text pairs that must clear 4.5:1 in every
    /// palette: display/primary/secondary text on the three surface tiers,
    /// the red signal text tier, status colors, ink-on-yellow, and the
    /// Essential Yellow label pair.
    fn body_pairs(tokens: ColorTokens) -> [(&'static str, &'static str, &'static str); 17] {
        [
            (tokens.text_display, tokens.background, "display/bg"),
            (tokens.text_display, tokens.surface, "display/surface"),
            (tokens.text_primary, tokens.background, "primary/bg"),
            (tokens.text_primary, tokens.surface, "primary/surface"),
            (tokens.text_primary, tokens.surface_raised, "primary/raised"),
            (tokens.text_secondary, tokens.background, "secondary/bg"),
            (tokens.text_secondary, tokens.surface, "secondary/surface"),
            (
                tokens.text_secondary,
                tokens.surface_raised,
                "secondary/raised",
            ),
            (tokens.accent_text, tokens.background, "accent_text/bg"),
            (tokens.accent_text, tokens.surface, "accent_text/surface"),
            (tokens.error, tokens.surface, "error/surface"),
            (tokens.success, tokens.surface, "success/surface"),
            (tokens.warning, tokens.surface, "warning/surface"),
            (
                tokens.essential_yellow_ink,
                tokens.essential_yellow,
                "yi_ink/yellow",
            ),
            (
                tokens.essential_yellow_text,
                tokens.essential_yellow_surface,
                "yi_text/yi_surface",
            ),
            (
                tokens.essential_yellow_text,
                tokens.background,
                "yi_text/bg",
            ),
            (
                tokens.essential_yellow_text,
                tokens.surface,
                "yi_text/surface",
            ),
        ]
    }

    #[test]
    fn light_body_pairs_meet_wcag_aa() {
        for (fg, bg, pair) in body_pairs(LIGHT_TOKENS) {
            assert_body_pair(fg, bg, &format!("Light {pair}"));
        }
    }

    #[test]
    fn dark_body_pairs_meet_wcag_aa() {
        for (fg, bg, pair) in body_pairs(DARK_TOKENS) {
            assert_body_pair(fg, bg, &format!("Dark {pair}"));
        }
    }

    #[test]
    fn extra_dark_body_pairs_meet_wcag_aa() {
        for (fg, bg, pair) in body_pairs(EXTRA_DARK_TOKENS) {
            assert_body_pair(fg, bg, &format!("ExtraDark {pair}"));
        }
    }

    #[test]
    fn focus_rings_meet_wcag_aa_ui_contrast() {
        let palettes = [
            ("Light", LIGHT_TOKENS),
            ("Dark", DARK_TOKENS),
            ("ExtraDark", EXTRA_DARK_TOKENS),
        ];
        for (name, tokens) in palettes {
            assert_ui_pair(
                tokens.focus_ring,
                tokens.background,
                &format!("{name} focus/bg"),
            );
            assert_ui_pair(
                tokens.focus_ring,
                tokens.surface,
                &format!("{name} focus/surface"),
            );
        }
    }

    #[test]
    fn ui_parts_and_signal_fills_meet_wcag_aa() {
        let palettes = [
            ("Light", LIGHT_TOKENS),
            ("Dark", DARK_TOKENS),
            ("ExtraDark", EXTRA_DARK_TOKENS),
        ];
        for (name, tokens) in palettes {
            // Red signal fill as a UI part and its white ink as label text.
            assert_ui_pair(
                tokens.accent,
                tokens.background,
                &format!("{name} accent/bg"),
            );
            assert_ui_pair(
                tokens.accent,
                tokens.surface,
                &format!("{name} accent/surface"),
            );
            assert_body_pair(
                tokens.accent_ink,
                tokens.accent,
                &format!("{name} accent_ink/accent"),
            );
        }
        // Essential Yellow as a UI fill on the dark tiers (its ink carries
        // the label; on the light tier the fill is decorative, see below).
        assert_body_pair(
            DARK_TOKENS.essential_yellow,
            DARK_TOKENS.background,
            "Dark yellow/bg",
        );
        assert_body_pair(
            DARK_TOKENS.essential_yellow,
            DARK_TOKENS.surface,
            "Dark yellow/surface",
        );
        assert_body_pair(
            EXTRA_DARK_TOKENS.essential_yellow,
            EXTRA_DARK_TOKENS.background,
            "ExtraDark yellow/bg",
        );
        assert_body_pair(
            EXTRA_DARK_TOKENS.essential_yellow,
            EXTRA_DARK_TOKENS.surface,
            "ExtraDark yellow/surface",
        );
    }

    #[test]
    fn essential_yellow_light_label_meets_elevated_target() {
        // docs/ACCESSIBILITY.md holds the AI-badge label pair to a tighter
        // 5.5:1 target than plain AA body (measured ≈5.94:1).
        assert!(
            contrast_ratio(
                LIGHT_TOKENS.essential_yellow_text,
                LIGHT_TOKENS.essential_yellow_surface
            ) >= 5.5,
            "Light yi_text/yi_surface must reach the 5.5:1 badge target"
        );
    }

    #[test]
    fn muted_text_passes_as_large_text_on_background_tiers() {
        // `text_muted` is reserved for large text / UI parts only (3.0:1).
        let palettes = [
            ("Light", LIGHT_TOKENS),
            ("Dark", DARK_TOKENS),
            ("ExtraDark", EXTRA_DARK_TOKENS),
        ];
        for (name, tokens) in palettes {
            assert_ui_pair(
                tokens.text_muted,
                tokens.background,
                &format!("{name} muted/bg"),
            );
        }
        // Light/Dark muted also clear 3.0:1 on the card surface tier.
        assert_ui_pair(
            LIGHT_TOKENS.text_muted,
            LIGHT_TOKENS.surface,
            "Light muted/surface",
        );
        assert_ui_pair(
            DARK_TOKENS.text_muted,
            DARK_TOKENS.surface,
            "Dark muted/surface",
        );
    }

    #[test]
    fn known_marginal_pairs_are_recorded_findings_not_assertions() {
        // Honest audit findings pinned so a future token change that FIXES
        // (or worsens) them fails loudly instead of silently. Recorded in
        // docs/ACCESSIBILITY.md; TOKENS.toml parity tests forbid editing.
        // 1. Extra Dark muted on card tiers is under 3.0:1 even for large
        //    text → muted copy must sit on the OLED background, not on
        //    #0E0E0E/#171717 surfaces.
        assert!(
            contrast_ratio(EXTRA_DARK_TOKENS.text_muted, EXTRA_DARK_TOKENS.surface) < 3.0,
            "recorded: ExtraDark muted/surface measured ≈2.80:1"
        );
        // 2. Dark muted on the raised tier is just under 3.0:1.
        assert!(
            contrast_ratio(DARK_TOKENS.text_muted, DARK_TOKENS.surface_raised) < 3.0,
            "recorded: Dark muted/raised measured ≈2.91:1"
        );
        // 3. The Light Essential Yellow fill is decorative on light
        //    surfaces — text on it rides through `essential_yellow_ink` /
        //    `essential_yellow_text`, never the fill vs surface itself.
        assert!(
            contrast_ratio(LIGHT_TOKENS.essential_yellow, LIGHT_TOKENS.surface) < 3.0,
            "recorded: Light yellow/surface is decorative-only"
        );
        // 4. Light muted on the plain background is razor-thin (≈3.00:1).
        assert!(
            contrast_ratio(LIGHT_TOKENS.text_muted, LIGHT_TOKENS.background) < 3.1,
            "recorded: Light muted/bg measured ≈3.00:1 — zero margin"
        );
    }

    #[test]
    fn mobile_parity_derived_helpers_match_expected_colors() {
        assert_eq!(highlight_fill(ThemeMode::Light), color(0xF5C400));
        assert_eq!(highlight_fill(ThemeMode::Dark), color(0xEDEDED));
        assert_eq!(highlight_fill(ThemeMode::ExtraDark), color(0xEDEDED));

        assert_eq!(highlight_ink(ThemeMode::Light), color(0x111111));
        assert_eq!(highlight_ink(ThemeMode::Dark), color(0x111111));
        assert_eq!(highlight_ink(ThemeMode::ExtraDark), color(0x000000));

        assert_eq!(grey_strong(ThemeMode::Light), color(0x999999));
        assert_eq!(grey_strong(ThemeMode::Dark), color(0x555555));
        assert_eq!(grey_strong(ThemeMode::ExtraDark), color(0x4D4D4D));

        assert_eq!(card_border(ThemeMode::Light), color(0xE2E2E2));
        assert_eq!(card_border(ThemeMode::Dark), color(0x2A2A2A));
        assert_eq!(card_border(ThemeMode::ExtraDark), color(0x333333));

        assert_eq!(surface_elevated(ThemeMode::Light), color(0xFFFFFF));
        assert_eq!(surface_elevated(ThemeMode::Dark), color(0x242424));
        assert_eq!(surface_elevated(ThemeMode::ExtraDark), color(0x171717));

        assert_eq!(surface_inset(ThemeMode::Light), color(0xF6F6F6));
        assert_eq!(surface_inset(ThemeMode::Dark), color(0x242424));
        assert_eq!(surface_inset(ThemeMode::ExtraDark), color(0x171717));
    }

    #[test]
    fn sidebar_surface_differs_from_background_in_all_modes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let bg = parse_hex(tokens_for(mode).background);
            let side = sidebar_surface(mode);
            assert_ne!(
                side, bg,
                "sidebar_surface must separate from background in {mode:?}"
            );
        }
    }
}
