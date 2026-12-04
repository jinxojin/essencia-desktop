//! The five-state component state machine shared by all widgets.
//!
//! Every state renders as a distinct *geometric* glyph plus an uppercase
//! label — never color alone — so state stays legible for color-blind users.
//! Semantic colors derive 100% from the design tokens: red is reserved for
//! [`ComponentState::Error`], and [`ComponentState::Running`] uses
//! monochrome inversion like active controls (docs/DESIGN_SYSTEM.md).

use crate::app::ThemeMode;
use crate::ui::theme::fonts::{UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::styles::no_shadow;
use crate::ui::theme::{parse_hex, radius, spacing, tokens_for, typography};

use iced::widget::{container, row, text};
use iced::{Background, Border, Color, Element};

/// The five lifecycle states a component can display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentState {
    /// Nothing is happening; the control is at rest.
    Idle,
    /// Work is in flight; the control is busy.
    Running,
    /// The component waits for user input to proceed.
    NeedsInput,
    /// Work finished successfully.
    Done,
    /// Work failed or was refused; the only red state.
    Error,
}

impl ComponentState {
    /// A distinct geometric glyph per state (shape carries meaning, not hue).
    pub fn shape_glyph(self) -> &'static str {
        match self {
            Self::Idle => "○",
            Self::Running => "◐",
            Self::NeedsInput => "◇",
            Self::Done => "●",
            Self::Error => "✕",
        }
    }

    /// The uppercase label paired with the glyph.
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "IDLE",
            Self::Running => "RUNNING",
            Self::NeedsInput => "NEEDS INPUT",
            Self::Done => "DONE",
            Self::Error => "ERROR",
        }
    }

    /// `true` while the component is doing work (`Running`).
    pub fn is_busy(self) -> bool {
        matches!(self, Self::Running)
    }

    /// Token-derived foreground color for this state in `mode`.
    pub fn foreground(self, mode: ThemeMode) -> Color {
        let tokens = tokens_for(mode);
        match self {
            Self::Idle => parse_hex(tokens.text_secondary),
            // Monochrome inversion, same rule as primary controls.
            Self::Running => parse_hex(tokens.background),
            Self::NeedsInput => parse_hex(tokens.focus_ring),
            Self::Done => parse_hex(tokens.success),
            Self::Error => parse_hex(tokens.accent_ink),
        }
    }

    /// Token-derived background color for this state in `mode`.
    pub fn background(self, mode: ThemeMode) -> Color {
        let tokens = tokens_for(mode);
        match self {
            Self::Idle => parse_hex(tokens.surface),
            Self::Running => parse_hex(tokens.text_primary),
            Self::NeedsInput => parse_hex(tokens.surface_raised),
            Self::Done => parse_hex(tokens.surface_raised),
            // Red appears here only — the exclusive error signal.
            Self::Error => parse_hex(tokens.error),
        }
    }

    /// Text color for backgroundless indicators (status glyph/label drawn on a
    /// plain surface, no pill fill). Never `background` (invisible Running) or
    /// `accent_ink` (invisible Error); every value is readable on both the
    /// `background` and `surface` tiers in both modes (see contrast tests).
    pub fn indicator_color(self, mode: ThemeMode) -> Color {
        let tokens = tokens_for(mode);
        match self {
            Self::Idle => parse_hex(tokens.text_secondary),
            Self::Running => parse_hex(tokens.text_primary),
            Self::NeedsInput => parse_hex(tokens.focus_ring),
            Self::Done => parse_hex(tokens.success),
            // accent_text is the readable *text* red; red fills stay exclusive.
            Self::Error => parse_hex(tokens.accent_text),
        }
    }
}

/// Glyph + uppercase label pill for `state`, usable anywhere a lifecycle
/// indicator is needed. Purely presentational: produces no messages.
pub fn state_badge<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    state: ComponentState,
) -> Element<'a, Message> {
    let foreground = state.foreground(mode);
    let background = state.background(mode);
    container(
        row![
            text(state.shape_glyph()).font(UI_FONT).size(typography::MD),
            text(state.label())
                .font(UI_FONT_SEMIBOLD)
                .size(typography::CAPTION),
        ]
        .spacing(spacing::SM)
        .align_y(iced::Alignment::Center),
    )
    .padding([spacing::XS, spacing::SMD])
    .style(move |_| container::Style {
        text_color: Some(foreground),
        background: Some(Background::Color(background)),
        border: Border {
            color: background,
            width: 1.0,
            radius: radius::PILL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppMessage;

    const ALL: [ComponentState; 5] = [
        ComponentState::Idle,
        ComponentState::Running,
        ComponentState::NeedsInput,
        ComponentState::Done,
        ComponentState::Error,
    ];
    const MODES: [ThemeMode; 2] = [ThemeMode::Light, ThemeMode::Dark];

    #[test]
    fn glyphs_are_distinct_geometric_shapes() {
        let glyphs: Vec<&str> = ALL.iter().map(|state| state.shape_glyph()).collect();
        let unique: Vec<&str> = glyphs
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>()
            .iter()
            .copied()
            .collect();
        assert_eq!(unique.len(), 5, "every state needs a distinct glyph");
    }

    #[test]
    fn labels_are_uppercase() {
        for state in ALL {
            assert_eq!(state.label(), state.label().to_uppercase());
        }
    }

    #[test]
    fn is_busy_only_for_running() {
        for state in ALL {
            assert_eq!(state.is_busy(), state == ComponentState::Running);
        }
    }

    #[test]
    fn semantic_colors_are_token_derived_in_both_modes() {
        for mode in MODES {
            let tokens = tokens_for(mode);
            let hex = |t: &'static str| parse_hex(t);
            assert_eq!(
                ComponentState::Idle.foreground(mode),
                hex(tokens.text_secondary)
            );
            assert_eq!(ComponentState::Idle.background(mode), hex(tokens.surface));
            // Running = monochrome inversion.
            assert_eq!(
                ComponentState::Running.foreground(mode),
                hex(tokens.background)
            );
            assert_eq!(
                ComponentState::Running.background(mode),
                hex(tokens.text_primary)
            );
            assert_eq!(
                ComponentState::NeedsInput.foreground(mode),
                hex(tokens.focus_ring)
            );
            assert_eq!(
                ComponentState::NeedsInput.background(mode),
                hex(tokens.surface_raised)
            );
            assert_eq!(ComponentState::Done.foreground(mode), hex(tokens.success));
            assert_eq!(
                ComponentState::Done.background(mode),
                hex(tokens.surface_raised)
            );
            assert_eq!(
                ComponentState::Error.foreground(mode),
                hex(tokens.accent_ink)
            );
            assert_eq!(ComponentState::Error.background(mode), hex(tokens.error));
        }
    }

    #[test]
    fn red_is_exclusive_to_error_state() {
        for mode in MODES {
            let red = parse_hex(tokens_for(mode).error);
            for state in ALL {
                let is_error = state == ComponentState::Error;
                assert_eq!(
                    state.background(mode) == red || state.foreground(mode) == red,
                    is_error,
                    "red signal leaked into {state:?}"
                );
            }
        }
    }

    #[test]
    fn state_badge_constructs_for_every_variant_in_both_modes() {
        for mode in MODES {
            for state in ALL {
                let _badge: Element<'static, AppMessage> = state_badge(mode, state);
            }
        }
    }

    #[test]
    fn indicator_color_is_token_derived_and_never_invisible() {
        for mode in MODES {
            let tokens = tokens_for(mode);
            let hex = |t: &'static str| parse_hex(t);
            assert_eq!(
                ComponentState::Idle.indicator_color(mode),
                hex(tokens.text_secondary)
            );
            assert_eq!(
                ComponentState::Running.indicator_color(mode),
                hex(tokens.text_primary)
            );
            assert_eq!(
                ComponentState::NeedsInput.indicator_color(mode),
                hex(tokens.focus_ring)
            );
            assert_eq!(
                ComponentState::Done.indicator_color(mode),
                hex(tokens.success)
            );
            assert_eq!(
                ComponentState::Error.indicator_color(mode),
                hex(tokens.accent_text)
            );
            for state in ALL {
                let ink = state.indicator_color(mode);
                assert_ne!(ink, hex(tokens.background));
                assert_ne!(ink, hex(tokens.surface));
                assert_ne!(ink, hex(tokens.accent_ink));
            }
        }
    }

    /// sRGB relative luminance (BT.709 weights on linearized channels).
    fn luminance(color: Color) -> f32 {
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    #[test]
    fn indicator_colors_contrast_with_background_and_surface_in_both_modes() {
        for mode in MODES {
            let tokens = tokens_for(mode);
            let plain_tiers = [parse_hex(tokens.background), parse_hex(tokens.surface)];
            for state in ALL {
                let ink = state.indicator_color(mode);
                for tier in plain_tiers {
                    assert!(
                        (luminance(ink) - luminance(tier)).abs() >= 0.2,
                        "{state:?} indicator lacks a luminance gap on a plain surface tier"
                    );
                }
            }
        }
    }
}
