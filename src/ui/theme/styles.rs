//! Layer 2 — reusable Iced 0.14 widget styles.
//!
//! Every color, radius and border here derives from the design tokens via
//! [`super::tokens_for`]; there are no hex literals, drop shadows, gradients,
//! or glassmorphism anywhere in this module (design/TOKENS.toml `motion`
//! forbids them). Hover feedback follows the token rule: opacity 0.8 or a
//! switch to `surface_raised`.

use iced::widget::button::Status as ButtonStatus;
use iced::widget::rule::FillMode;
use iced::widget::text_input::Status as InputStatus;
use iced::widget::{button, container, rule, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector};

use crate::app::ThemeMode;

use super::fonts::{DISPLAY_FONT, EDITORIAL_FONT, MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use super::{motion, parse_hex, radius, tokens_for};

/// Status emphasis per the control rule: full for active, hover fades to
/// 0.8 (`motion`), disabled renders at 0.5 alpha with no hover emphasis.
pub(crate) fn status_emphasis(status: ButtonStatus) -> f32 {
    match status {
        ButtonStatus::Active => 1.0,
        ButtonStatus::Hovered | ButtonStatus::Pressed => motion::HOVER_OPACITY,
        ButtonStatus::Disabled => 0.5,
    }
}

/// The zero-shadow baseline: fully transparent, no offset, no blur.
pub(crate) fn no_shadow() -> Shadow {
    Shadow {
        color: Color::TRANSPARENT,
        offset: Vector::new(0.0, 0.0),
        blur_radius: 0.0,
    }
}

/// Scales a color's alpha channel by `factor` (hover `0.8`, disabled `0.5`).
pub(crate) fn with_alpha(color: Color, factor: f32) -> Color {
    Color {
        a: color.a * factor,
        ..color
    }
}

/// Flat border with a token color, no shadow (shadows are forbidden).
pub(crate) fn token_border(color_hex: &'static str, width: f32, radius_px: f32) -> Border {
    Border {
        color: parse_hex(color_hex),
        width,
        radius: radius_px.into(),
    }
}

/// Base panel: `surface` background, subtle hairline, `medium` radius.
pub fn surface_panel(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| container::Style {
        text_color: Some(parse_hex(tokens.text_primary)),
        background: Some(Background::Color(parse_hex(tokens.surface))),
        border: token_border(tokens.divider_subtle, 1.0, radius::MEDIUM),
        shadow: no_shadow(),
        snap: false,
    }
}

/// Raised panel: `surface_raised` background, strong hairline, `medium`
/// radius. Used for nested cards and active/selected surfaces.
pub fn surface_raised_panel(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| container::Style {
        text_color: Some(parse_hex(tokens.text_primary)),
        background: Some(Background::Color(parse_hex(tokens.surface_raised))),
        border: token_border(tokens.divider_strong, 1.0, radius::MEDIUM),
        shadow: no_shadow(),
        snap: false,
    }
}

/// Primary button: monochrome inversion — fill `text_primary`, label
/// `background`, `text_primary` hairline. Never red: `accent` is a signal
/// color only (docs/COMPONENTS.md). Hover fades to 0.8; disabled renders at
/// 0.5 alpha with no hover emphasis.
pub fn primary_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let base = parse_hex(tokens.text_primary);
    let label = parse_hex(tokens.background);
    move |_, status| {
        let emphasis = status_emphasis(status);
        let fill = with_alpha(base, emphasis);
        button::Style {
            background: Some(Background::Color(fill)),
            text_color: with_alpha(label, emphasis),
            border: Border {
                color: fill,
                width: 1.0,
                radius: radius::SMALL.into(),
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Secondary button: outlined control on the current surface tier.
pub fn secondary_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        let background = match status {
            ButtonStatus::Active | ButtonStatus::Disabled => None,
            ButtonStatus::Hovered | ButtonStatus::Pressed => {
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            }
        };
        let disabled_factor = if matches!(status, ButtonStatus::Disabled) {
            0.5
        } else {
            1.0
        };
        let mut border = token_border(tokens.divider_strong, 1.0, radius::SMALL);
        border.color = with_alpha(border.color, disabled_factor);
        button::Style {
            background,
            text_color: with_alpha(parse_hex(tokens.text_primary), disabled_factor),
            border,
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Ghost button: borderless text-only control; hover reveals `surface_raised`.
pub fn ghost_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        let background = match status {
            ButtonStatus::Active | ButtonStatus::Disabled => None,
            ButtonStatus::Hovered | ButtonStatus::Pressed => {
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            }
        };
        let disabled_factor = if matches!(status, ButtonStatus::Disabled) {
            0.5
        } else {
            1.0
        };
        button::Style {
            background,
            text_color: with_alpha(parse_hex(tokens.text_secondary), disabled_factor),
            border: token_border(tokens.divider_subtle, 0.0, radius::SMALL),
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Destructive button: the `error` signal fill with `accent_ink` text.
/// Reserved for confirmations with consequences, never decoration.
/// Disabled renders at 0.5 alpha, per the shared control rule.
pub fn destructive_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        let emphasis = status_emphasis(status);
        let base = with_alpha(parse_hex(tokens.error), emphasis);
        button::Style {
            background: Some(Background::Color(base)),
            text_color: with_alpha(parse_hex(tokens.accent_ink), emphasis),
            border: Border {
                color: base,
                width: 1.0,
                radius: radius::SMALL.into(),
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Chip / pill: `surface_raised` fill, subtle hairline, full-round radius.
pub fn chip_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| container::Style {
        text_color: Some(parse_hex(tokens.text_secondary)),
        background: Some(Background::Color(parse_hex(tokens.surface_raised))),
        border: token_border(tokens.divider_subtle, 1.0, radius::PILL),
        shadow: no_shadow(),
        snap: false,
    }
}

/// Text input: `surface` well, `text_secondary` placeholder, `divider_strong`
/// hairline, `focus_ring` while focused, `small` radius.
pub fn input_style(
    mode: ThemeMode,
) -> impl Fn(&Theme, InputStatus) -> text_input::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        let border = match status {
            InputStatus::Focused { .. } => token_border(tokens.focus_ring, 1.0, radius::SMALL),
            InputStatus::Active | InputStatus::Hovered | InputStatus::Disabled => {
                token_border(tokens.divider_strong, 1.0, radius::SMALL)
            }
        };
        text_input::Style {
            background: Background::Color(parse_hex(tokens.surface)),
            border,
            icon: parse_hex(tokens.text_secondary),
            placeholder: parse_hex(tokens.text_secondary),
            value: parse_hex(tokens.text_primary),
            selection: with_alpha(parse_hex(tokens.focus_ring), motion::HOVER_OPACITY),
        }
    }
}

/// Hairline separator in `divider_subtle`.
pub fn divider_subtle_style(mode: ThemeMode) -> impl Fn(&Theme) -> rule::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| rule::Style {
        color: parse_hex(tokens.divider_subtle),
        radius: radius::NONE.into(),
        fill_mode: FillMode::Full,
        snap: true,
    }
}

/// Structural separator in `divider_strong`.
pub fn divider_strong_style(mode: ThemeMode) -> impl Fn(&Theme) -> rule::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| rule::Style {
        color: parse_hex(tokens.divider_strong),
        radius: radius::NONE.into(),
        fill_mode: FillMode::Full,
        snap: true,
    }
}

/// Role fonts exposed beside the styles so views pair widget styles with the
/// bundled families without importing `theme::fonts` paths directly.
pub const FONT_UI: iced::font::Font = UI_FONT;
pub const FONT_UI_EMPHASIS: iced::font::Font = UI_FONT_SEMIBOLD;
pub const FONT_MONO: iced::font::Font = MONO_FONT;
pub const FONT_DISPLAY: iced::font::Font = DISPLAY_FONT;
pub const FONT_EDITORIAL: iced::font::Font = EDITORIAL_FONT;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::LIGHT_TOKENS;
    use crate::ui::theme::theme_for;

    fn hex(token: &'static str) -> Color {
        parse_hex(token)
    }

    #[test]
    fn panel_styles_derive_100_percent_from_tokens() {
        let light = theme_for(ThemeMode::Light);
        let panel = surface_panel(ThemeMode::Light)(&light);
        assert_eq!(panel.background, Some(Background::Color(hex("#FFFFFF"))));
        assert_eq!(panel.text_color, Some(hex("#1C1C1C")));
        assert_eq!(panel.border.color, hex("#E2E2E2"));
        assert_eq!(panel.border.width, 1.0);

        let raised = surface_raised_panel(ThemeMode::Dark)(&theme_for(ThemeMode::Dark));
        assert_eq!(raised.background, Some(Background::Color(hex("#171717"))));
        assert_eq!(raised.border.color, hex("#333333"));
    }

    #[test]
    fn button_styles_are_token_derived_and_shadowless() {
        let light = theme_for(ThemeMode::Light);
        let primary = primary_button(ThemeMode::Light)(&light, ButtonStatus::Active);
        // Monochrome inversion: fill `text_primary`, label `background`,
        // `text_primary` border — never the red `accent` token.
        assert_eq!(primary.background, Some(Background::Color(hex("#1C1C1C"))));
        assert_eq!(primary.text_color, hex("#F2F2F2"));
        assert_eq!(primary.border.color, hex("#1C1C1C"));
        assert_ne!(primary.background, Some(Background::Color(hex("#D71921"))));
        assert_ne!(primary.text_color, hex("#D71921"));

        let dark = theme_for(ThemeMode::Dark);
        let dark_primary = primary_button(ThemeMode::Dark)(&dark, ButtonStatus::Active);
        assert_eq!(
            dark_primary.background,
            Some(Background::Color(hex("#EDEDED")))
        );
        assert_eq!(dark_primary.text_color, hex("#000000"));

        let hovered = primary_button(ThemeMode::Light)(&light, ButtonStatus::Hovered);
        let base = hex("#1C1C1C");
        assert_eq!(
            hovered.background,
            Some(Background::Color(with_alpha(base, motion::HOVER_OPACITY)))
        );
        let Background::Color(hover) = hovered.background.unwrap() else {
            panic!("primary hover style must have a solid background");
        };
        assert!((hover.a - base.a * 0.8).abs() < 1e-6);

        let destructive =
            destructive_button(ThemeMode::Dark)(&theme_for(ThemeMode::Dark), ButtonStatus::Active);
        assert_eq!(
            destructive.background,
            Some(Background::Color(hex("#FF4438")))
        );

        for style in [
            primary,
            secondary_button(ThemeMode::Light)(&light, ButtonStatus::Active),
            ghost_button(ThemeMode::Light)(&light, ButtonStatus::Active),
            destructive,
        ] {
            assert_eq!(style.shadow.color, Color::TRANSPARENT);
            assert_eq!(style.shadow.blur_radius, 0.0);
        }
    }

    #[test]
    fn disabled_fill_buttons_render_at_half_opacity_without_hover() {
        let light = theme_for(ThemeMode::Light);
        let disabled = primary_button(ThemeMode::Light)(&light, ButtonStatus::Disabled);
        let Background::Color(bg) = disabled.background.unwrap() else {
            panic!("disabled primary style must have a solid background");
        };
        assert!((bg.a - 0.5).abs() < 1e-6);
        assert!((disabled.text_color.a - 0.5).abs() < 1e-6);
        assert!((disabled.border.color.a - 0.5).abs() < 1e-6);
        // Same rgb as the active base, only dimmed — no hover emphasis.
        assert_eq!(Color { a: 1.0, ..bg }, hex("#1C1C1C"));

        let destructive_disabled =
            destructive_button(ThemeMode::Light)(&light, ButtonStatus::Disabled);
        assert!((destructive_disabled.text_color.a - 0.5).abs() < 1e-6);
        let Background::Color(destructive_bg) = destructive_disabled.background.unwrap() else {
            panic!("disabled destructive style must have a solid background");
        };
        assert!((destructive_bg.a - 0.5).abs() < 1e-6);
    }

    #[test]
    fn chip_and_input_styles_follow_tokens() {
        let light = theme_for(ThemeMode::Light);
        let chip = chip_style(ThemeMode::Light)(&light);
        assert_eq!(chip.background, Some(Background::Color(hex("#EAEAEA"))));

        let idle = input_style(ThemeMode::Light)(&light, InputStatus::Active);
        assert_eq!(idle.border.color, hex("#CCCCCC"));
        // The well sits on `surface`, not the page `background`; the
        // placeholder uses `text_secondary` so it stays legible in Dark.
        let tokens = tokens_for(ThemeMode::Light);
        assert_eq!(idle.background, Background::Color(hex(tokens.surface)));
        assert_eq!(idle.placeholder, hex(tokens.text_secondary));

        let focused =
            input_style(ThemeMode::Light)(&light, InputStatus::Focused { is_hovered: false });
        assert_eq!(focused.border.color, hex("#2563EB"));
    }

    #[test]
    fn dividers_use_the_two_divider_tokens_only() {
        let light = theme_for(ThemeMode::Light);
        assert_eq!(
            divider_subtle_style(ThemeMode::Light)(&light).color,
            hex("#E2E2E2")
        );
        assert_eq!(
            divider_strong_style(ThemeMode::Light)(&light).color,
            hex("#CCCCCC")
        );
        assert_eq!(
            divider_subtle_style(ThemeMode::Dark)(&theme_for(ThemeMode::Dark)).color,
            hex("#222222")
        );
    }

    #[test]
    fn no_style_ever_carries_a_shadow() {
        let light = theme_for(ThemeMode::Light);
        assert_eq!(surface_panel(ThemeMode::Light)(&light).shadow, no_shadow());
        assert_eq!(chip_style(ThemeMode::Light)(&light).shadow, no_shadow());
        assert_eq!(
            primary_button(ThemeMode::Light)(&light, ButtonStatus::Pressed).shadow,
            no_shadow()
        );
        assert_eq!(LIGHT_TOKENS.background, "#F2F2F2");
    }
}
