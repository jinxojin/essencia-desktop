//! Layer 2 — reusable Iced 0.14 widget styles.
//!
//! Every color, radius and border here derives from the design tokens via
//! [`super::tokens_for`]; there are no hex literals, drop shadows, decorative
//! gradients, or glassmorphism anywhere in this module (design/TOKENS.toml
//! `motion` forbids them). The one gradient is the Pass 1.7 horizontal
//! scroll-overflow edge fade ([`edge_fade_style`]), a clipped-track mask that
//! paints the page background token from opaque to transparent. Hover
//! feedback follows the token rule: opacity 0.8 or a switch to
//! `surface_raised`.

mod adw;
mod buttons;
mod controls;
mod overlays;
#[cfg(test)]
mod tests;

pub use adw::*;
pub use buttons::*;
pub use controls::*;
pub use overlays::*;

use iced::widget::button::{self, Status as ButtonStatus};
use iced::widget::container;
use iced::{Background, Border, Color, Degrees, Shadow, Theme, Vector, gradient};

use crate::app::ThemeMode;

use super::fonts::{DISPLAY_FONT, EDITORIAL_FONT, MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use super::{card_border, motion, parse_hex, radius, tokens_for};

/// Mobile-parity radius for inner selector boxes and floating toasts sitting
/// inside `radius::MEDIUM` (20px) cards without altering `radius::SMALL` (6px).
pub(crate) const INNER_CARD_RADIUS: f32 = 12.0;

/// GNOME HIG / Libadwaita desktop geometry constants (all on the 4px grid).
pub const ADW_CARD_RADIUS: f32 = 12.0;

/// Concentric inner radius for rows inside a `12px`-radius `1px`-bordered boxed list.
pub const ADW_INNER_RADIUS: f32 = ADW_CARD_RADIUS - 1.0;

pub const ADW_NAV_RADIUS: f32 = 8.0;

pub const ADW_TOGGLE_RADIUS: f32 = 8.0;

/// Corner rounding applied to a row inside a rounded `boxed_list`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowCorners {
    None,
    Top,
    Bottom,
    Both,
}

/// Maps [`RowCorners`] to concentric `iced::border::Radius` matching `boxed_list`.
pub(super) fn row_radius(corners: RowCorners) -> iced::border::Radius {
    match corners {
        RowCorners::None => iced::border::Radius::default(),
        RowCorners::Top => iced::border::top(ADW_INNER_RADIUS),
        RowCorners::Bottom => iced::border::bottom(ADW_INNER_RADIUS),
        RowCorners::Both => iced::border::radius(ADW_INNER_RADIUS),
    }
}

/// Pressed-state alpha emphasis — visibly distinct from `motion::HOVER_OPACITY` (0.8).
pub(crate) const PRESSED_EMPHASIS: f32 = 0.68;

/// Status emphasis per the control rule: full for active, hover fades to
/// 0.8 (`motion`), press deepens to 0.68, disabled renders at 0.5 alpha
/// with no hover emphasis.
pub(crate) fn status_emphasis(status: ButtonStatus) -> f32 {
    match status {
        ButtonStatus::Active => 1.0,
        ButtonStatus::Hovered => motion::HOVER_OPACITY,
        ButtonStatus::Pressed => PRESSED_EMPHASIS,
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

/// Horizontal edge-fade strip width (px) for scrollable filter rails — matches
/// the mobile `horizontalScrollEdgeFade` visual language.
pub const EDGE_FADE_WIDTH: f32 = 24.0;

/// Shared edge-fade gradient mask: opaque `ink` on the outer edge (left
/// when `fade_on_left`, right otherwise) fading to fully transparent
/// inward. The one sanctioned gradient in the design system (Pass 1.7
/// scroll-overflow mask); zero shadows, caller-supplied ink.
fn edge_fade_gradient_style(
    ink: Color,
    fade_on_left: bool,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let clear = with_alpha(ink, 0.0);
    let (start, end) = if fade_on_left {
        (ink, clear)
    } else {
        (clear, ink)
    };
    let fade = gradient::Linear::new(Degrees(90.0))
        .add_stop(0.0, start)
        .add_stop(1.0, end);
    move |_| container::Style {
        background: Some(Background::Gradient(fade.into())),
        text_color: None,
        border: Border::default(),
        shadow: no_shadow(),
        snap: false,
    }
}

/// Theme-aware edge fade for horizontally scrollable filter rails. The 24px
/// strip paints `tokens.background` from opaque on the outer edge (left when
/// `fade_on_left`, right otherwise) to fully transparent inward, hiding the
/// clipped pill edge without a hard wall. Zero shadows; token-derived only.
pub fn edge_fade_style(
    mode: ThemeMode,
    fade_on_left: bool,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    edge_fade_gradient_style(parse_hex(tokens_for(mode).background), fade_on_left)
}

/// Sidebar-surface edge fade for rails sitting on the Detail Inspector's
/// split pane: the strip must paint [`super::sidebar_surface`] (the pane's
/// own background), not `tokens.background`, or the fade reads as a hard
/// wall against the panel it covers. Same geometry and zero-shadow contract
/// as [`edge_fade_style`].
pub fn sidebar_edge_fade_style(
    mode: ThemeMode,
    fade_on_left: bool,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    edge_fade_gradient_style(super::sidebar_surface(mode), fade_on_left)
}

/// Scales a color's alpha channel by `factor` (hover `0.8`, disabled `0.5`).
pub(crate) fn with_alpha(color: Color, factor: f32) -> Color {
    Color {
        a: color.a * factor,
        ..color
    }
}

/// Flat border with a token color, no shadow (shadows are forbidden).
pub(super) fn token_border(color_hex: &'static str, width: f32, radius_px: f32) -> Border {
    Border {
        color: parse_hex(color_hex),
        width,
        radius: radius_px.into(),
    }
}

/// Flat container style: optional text color and background fill, an explicit
/// border color/width/radius, zero shadow, and no snap.
pub(super) fn flat_container(
    text_color: Option<Color>,
    background: Option<Color>,
    border_color: Color,
    border_width: f32,
    border_radius: f32,
) -> container::Style {
    container::Style {
        text_color,
        background: background.map(Background::Color),
        border: Border {
            color: border_color,
            width: border_width,
            radius: border_radius.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// Base panel: `surface` background, `card_border` hairline (`#333333` on
/// Extra Dark), `medium` radius.
pub fn surface_panel(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let border = card_border(mode);
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_primary)),
            Some(parse_hex(tokens.surface)),
            border,
            1.0,
            radius::MEDIUM,
        )
    }
}

/// Raised panel: `surface_raised` background, strong hairline, `medium`
/// radius. Used for nested cards and active/selected surfaces.
pub fn surface_raised_panel(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_primary)),
            Some(parse_hex(tokens.surface_raised)),
            parse_hex(tokens.divider_strong),
            1.0,
            radius::MEDIUM,
        )
    }
}

/// Inline confirmation banner: raised surface with an `error` hairline and
/// `medium` radius — the red signal paired with a Destructive confirm.
#[cfg(test)]
pub fn confirmation_banner_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_primary)),
            Some(parse_hex(tokens.surface_raised)),
            parse_hex(tokens.error),
            1.0,
            radius::MEDIUM,
        )
    }
}

/// Clamp spring progress into `[0.0, 1.0]` for alpha/opacity derivations, so
/// a playful overshoot above `1.0` or undershoot below `0.0` never produces
/// alpha outside the valid `0.0..=1.0` range.
pub fn progress_clamped(progress: f32) -> f32 {
    progress.clamp(0.0, 1.0)
}

/// Clamp spring progress from below at `0.0` for layout lengths, so a spring
/// dipping below zero mid-retract never yields a negative width/height.
pub fn progress_non_negative(progress: f32) -> f32 {
    progress.max(0.0)
}

/// Linear interpolation between two token-derived colors at `t` (clamped to
/// `0.0..=1.0`). Both endpoints always come from the palette — never hex.
pub fn mix_colors(from: Color, to: Color, t: f32) -> Color {
    let t = progress_clamped(t);
    if t <= 0.0 {
        return from;
    }
    if t >= 1.0 {
        return to;
    }
    Color {
        r: from.r + (to.r - from.r) * t,
        g: from.g + (to.g - from.g) * t,
        b: from.b + (to.b - from.b) * t,
        a: from.a + (to.a - from.a) * t,
    }
}

/// Dims an already-built container style to the shared disabled alpha.
pub(super) fn dimmed_container_style(
    style: iced::widget::container::Style,
) -> iced::widget::container::Style {
    let iced::widget::container::Style {
        text_color,
        background,
        border,
        shadow,
        snap,
    } = style;
    iced::widget::container::Style {
        text_color: text_color.map(|color| with_alpha(color, DISABLED_ALPHA)),
        background: background.map(|background| match background {
            Background::Color(color) => Background::Color(with_alpha(color, DISABLED_ALPHA)),
            other => other,
        }),
        border: Border {
            color: with_alpha(border.color, DISABLED_ALPHA),
            ..border
        },
        shadow,
        snap,
    }
}

/// Role fonts exposed beside the styles so views pair widget styles with the
/// bundled families without importing `theme::fonts` paths directly.
pub const FONT_UI: iced::font::Font = UI_FONT;

pub const FONT_UI_EMPHASIS: iced::font::Font = UI_FONT_SEMIBOLD;

pub const FONT_MONO: iced::font::Font = MONO_FONT;

pub const FONT_DISPLAY: iced::font::Font = DISPLAY_FONT;

pub const FONT_EDITORIAL: iced::font::Font = EDITORIAL_FONT;

/// Shared disabled alpha for inert controls (the disabled-control rule:
/// 0.5 alpha, no hover emphasis).
const DISABLED_ALPHA: f32 = 0.5;

/// Shared processing-card button builder parameterized only by corner radius.
pub(super) fn processing_card_button_style_with_radius(
    mode: ThemeMode,
    selected: bool,
    radius_px: f32,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let fill = parse_hex(if selected {
        tokens.surface_raised
    } else {
        tokens.surface
    });
    let yellow_border = with_alpha(parse_hex(tokens.essential_yellow), 0.55);
    let ink = parse_hex(tokens.text_primary);
    move |_, status| {
        let emphasis = status_emphasis(status);
        button::Style {
            background: Some(Background::Color(with_alpha(fill, emphasis))),
            text_color: ink,
            border: Border {
                color: yellow_border,
                width: 1.5,
                radius: radius_px.into(),
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Shared capture-card button builder parameterized only by corner radius.
pub(super) fn card_button_style_with_radius(
    mode: ThemeMode,
    selected: bool,
    radius_px: f32,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let fill = parse_hex(if selected {
        tokens.surface_raised
    } else {
        tokens.surface
    });
    let idle_border = card_border(mode);
    let strong_border = parse_hex(tokens.divider_strong);
    let ink = parse_hex(tokens.text_primary);
    move |_, status| {
        let emphasis = status_emphasis(status);
        button::Style {
            background: Some(Background::Color(with_alpha(fill, emphasis))),
            text_color: ink,
            border: Border {
                color: if selected
                    || matches!(status, ButtonStatus::Hovered | ButtonStatus::Pressed)
                {
                    strong_border
                } else {
                    idle_border
                },
                width: 1.0,
                radius: radius_px.into(),
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
}
