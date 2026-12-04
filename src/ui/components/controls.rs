//! Interactive controls: buttons, icon buttons with tooltips, chips,
//! toggle switches, and labeled inputs.
//!
//! All styling flows through [`crate::ui::theme::styles`] — no hex literals,
//! no shadows. Primary/selected/active controls invert to monochrome; the
//! red `error` token appears only on destructive controls.

use crate::app::ThemeMode;
use crate::ui::theme::fonts::{MONO_FONT_MEDIUM, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::styles::{self, chip_style, input_style, no_shadow, surface_raised_panel};
use crate::ui::theme::{motion, parse_hex, radius, spacing, tokens_for, typography};

use iced::widget::button::Status as ButtonStatus;
use iced::widget::toggler::Status as TogglerStatus;
use iced::widget::tooltip::Position;
use iced::widget::{Column, container, text, text_input, toggler, tooltip};
use iced::{Background, Border, Color, Element, Length, Theme};

use std::borrow::Cow;

/// Which of the four token button roles a control uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    /// Monochrome inversion: fill `text_primary`, label `background`.
    Primary,
    /// Outlined control on the current surface tier.
    Secondary,
    /// Borderless text-only control.
    Ghost,
    /// Red signal fill for confirmations with consequences — never decoration.
    Destructive,
}

impl ButtonVariant {
    /// The theme style function backing this variant.
    pub fn style_fn(
        self,
        mode: ThemeMode,
    ) -> impl Fn(&Theme, ButtonStatus) -> iced::widget::button::Style + Copy + 'static {
        move |theme, status| match self {
            Self::Primary => styles::primary_button(mode)(theme, status),
            Self::Secondary => styles::secondary_button(mode)(theme, status),
            Self::Ghost => styles::ghost_button(mode)(theme, status),
            Self::Destructive => styles::destructive_button(mode)(theme, status),
        }
    }
}

/// Fixed square footprint for [`icon_button`] — 32x32, glyph centered.
pub const ICON_BUTTON_SIZE: f32 = 32.0;

/// A token-styled text button with a centered label; `None` press renders it
/// disabled.
pub fn action_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    variant: ButtonVariant,
    label: impl Into<Cow<'a, str>>,
    on_press: Option<Message>,
) -> iced::widget::Button<'a, Message> {
    let label: Cow<'a, str> = label.into();
    let button = iced::widget::button(
        text(label)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .align_x(iced::Alignment::Center),
    )
    .padding([spacing::SM, spacing::MLG])
    .style(variant.style_fn(mode));
    match on_press {
        Some(message) => button.on_press(message),
        None => button,
    }
}

/// A compact glyph button with a hover tooltip beneath it — a fixed 32x32
/// square with the glyph centered on both axes.
pub fn icon_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    variant: ButtonVariant,
    glyph: impl Into<Cow<'a, str>>,
    tooltip_label: &'a str,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let glyph: Cow<'a, str> = glyph.into();
    let square = container(
        text(glyph)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::MD)
            .align_x(iced::Alignment::Center),
    )
    .width(Length::Fill)
    .align_x(iced::Alignment::Center)
    .align_y(iced::Alignment::Center);
    let button = iced::widget::button(square)
        .width(ICON_BUTTON_SIZE)
        .height(ICON_BUTTON_SIZE)
        .padding(0)
        .style(variant.style_fn(mode));
    let button = match on_press {
        Some(message) => button.on_press(message),
        None => button,
    };
    let tip = container(
        text(tooltip_label)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL),
    )
    .padding([spacing::XS, spacing::SMD])
    .style(surface_raised_panel(mode));
    tooltip(button, tip, Position::Bottom).into()
}

/// The container style for a chip pill; `selected` inverts to monochrome.
pub fn chip_appearance(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let base = chip_style(mode);
    move |theme| {
        if selected {
            let ink = parse_hex(tokens.text_primary);
            iced::widget::container::Style {
                text_color: Some(parse_hex(tokens.background)),
                background: Some(Background::Color(ink)),
                border: Border {
                    color: ink,
                    width: 1.0,
                    radius: radius::PILL.into(),
                },
                shadow: no_shadow(),
                snap: false,
            }
        } else {
            base(theme)
        }
    }
}

/// A non-interactive chip pill with a centered label. Selected chips invert to
/// monochrome — never red (red is a destructive/error signal only).
pub fn chip<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    selected: bool,
) -> Element<'a, Message> {
    let label: Cow<'a, str> = label.into();
    container(
        text(label)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .align_x(iced::Alignment::Center),
    )
    .align_x(iced::Alignment::Center)
    .padding([spacing::XS, spacing::MD])
    .style(chip_appearance(mode, selected))
    .into()
}

/// The monochrome-inverted toggler style: on-state fills with `text_primary`
/// and the knob becomes `background`; off-state is an outlined well.
pub fn toggle_appearance(
    mode: ThemeMode,
) -> impl Fn(&Theme, TogglerStatus) -> iced::widget::toggler::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        let (is_toggled, emphasis) = match status {
            TogglerStatus::Active { is_toggled } => (is_toggled, 1.0),
            TogglerStatus::Hovered { is_toggled } => (is_toggled, motion::HOVER_OPACITY),
            TogglerStatus::Disabled { is_toggled } => (is_toggled, 0.5),
        };
        let ink = with_alpha_local(parse_hex(tokens.text_primary), emphasis);
        let knob = with_alpha_local(parse_hex(tokens.background), emphasis);
        let hairline = with_alpha_local(parse_hex(tokens.divider_strong), emphasis);
        iced::widget::toggler::Style {
            background: if is_toggled {
                Background::Color(ink)
            } else {
                Background::Color(parse_hex(tokens.background))
            },
            background_border_width: 1.0,
            background_border_color: if is_toggled { ink } else { hairline },
            foreground: if is_toggled {
                Background::Color(knob)
            } else {
                Background::Color(ink)
            },
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: Some(parse_hex(tokens.text_primary)),
            border_radius: Some(radius::PILL.into()),
            padding_ratio: 0.125,
        }
    }
}

fn with_alpha_local(color: Color, factor: f32) -> Color {
    Color {
        a: color.a * factor,
        ..color
    }
}

/// A labeled toggle switch with the monochrome-inverted toggler style.
pub fn toggle_switch<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    is_on: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> iced::widget::Toggler<'a, Message> {
    let label: Cow<'a, str> = label.into();
    toggler(is_on)
        .label(label)
        .on_toggle(on_toggle)
        .style(toggle_appearance(mode))
}

/// Auxiliary text rendered under a labeled input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputHint<'a> {
    /// Helper or error copy.
    pub text: &'a str,
    /// When `true` the hint renders in the `error` token (invalid input).
    pub error: bool,
}

/// The label line rendered above an input.
pub fn label_for_input<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let label: Cow<'a, str> = label.into();
    text(label)
        .font(UI_FONT_SEMIBOLD)
        .size(typography::SMALL)
        .color(parse_hex(tokens.text_secondary))
        .into()
}

/// A labeled text input: label above, field in the middle, an optional
/// helper/error line below.
///
/// `mono` switches the field to the Geist Mono family for identifiers or
/// codes; the focus ring uses the `focus_ring` token via [`input_style`].
pub fn labeled_input<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    placeholder: impl Into<Cow<'a, str>>,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
    hint: Option<InputHint<'a>>,
    mono: bool,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let placeholder: Cow<'a, str> = placeholder.into();
    let field: Element<'a, Message> = text_input(placeholder.as_ref(), value)
        .on_input(on_input)
        .font(if mono { MONO_FONT_MEDIUM } else { UI_FONT })
        .size(typography::BODY)
        .padding(spacing::SMD)
        .style(input_style(mode))
        .into();
    let mut stack =
        Column::with_children(vec![label_for_input(mode, label), field]).spacing(spacing::XS);
    if let Some(hint) = hint {
        let hint_color = if hint.error {
            parse_hex(tokens.error)
        } else {
            parse_hex(tokens.text_secondary)
        };
        stack = stack.push(
            text(hint.text)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .color(hint_color),
        );
    }
    stack.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppMessage;
    use crate::ui::theme::theme_for;

    const VARIANTS: [ButtonVariant; 4] = [
        ButtonVariant::Primary,
        ButtonVariant::Secondary,
        ButtonVariant::Ghost,
        ButtonVariant::Destructive,
    ];
    const MODES: [ThemeMode; 2] = [ThemeMode::Light, ThemeMode::Dark];

    #[test]
    fn action_button_constructs_enabled_and_disabled_in_both_modes() {
        for mode in MODES {
            for variant in VARIANTS {
                let _on: iced::widget::Button<'static, AppMessage> =
                    action_button(mode, variant, "Save", Some(AppMessage::ToggleTheme));
                let _off: iced::widget::Button<'static, AppMessage> =
                    action_button(mode, variant, "Save", None);
            }
        }
    }

    #[test]
    fn primary_and_destructive_styles_are_token_derived() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let primary = ButtonVariant::Primary.style_fn(mode)(&theme, ButtonStatus::Active);
            assert_eq!(
                primary.background,
                Some(Background::Color(parse_hex(tokens.text_primary)))
            );
            assert_eq!(primary.text_color, parse_hex(tokens.background));

            let destructive =
                ButtonVariant::Destructive.style_fn(mode)(&theme, ButtonStatus::Active);
            assert_eq!(
                destructive.background,
                Some(Background::Color(parse_hex(tokens.error)))
            );
            assert_eq!(destructive.text_color, parse_hex(tokens.accent_ink));

            // Non-destructive variants never render the red fill.
            for variant in [
                ButtonVariant::Primary,
                ButtonVariant::Secondary,
                ButtonVariant::Ghost,
            ] {
                let style = variant.style_fn(mode)(&theme, ButtonStatus::Active);
                assert_ne!(
                    style.background,
                    Some(Background::Color(parse_hex(tokens.error)))
                );
            }
        }
    }

    #[test]
    fn chip_selected_inverts_to_monochrome_never_red() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let selected = chip_appearance(mode, true)(&theme);
            assert_eq!(
                selected.background,
                Some(Background::Color(parse_hex(tokens.text_primary)))
            );
            assert_eq!(selected.text_color, Some(parse_hex(tokens.background)));
            assert_ne!(
                selected.background,
                Some(Background::Color(parse_hex(tokens.error)))
            );

            let unselected = chip_appearance(mode, false)(&theme);
            assert_eq!(
                unselected.background,
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            );

            let _chip: Element<'static, AppMessage> = chip(mode, "focus", true);
        }
    }

    #[test]
    fn toggle_switch_uses_monochrome_inverted_toggler() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let on = toggle_appearance(mode)(&theme, TogglerStatus::Active { is_toggled: true });
            assert_eq!(
                on.background,
                Background::Color(parse_hex(tokens.text_primary))
            );
            assert_eq!(
                on.foreground,
                Background::Color(parse_hex(tokens.background))
            );
            let off = toggle_appearance(mode)(&theme, TogglerStatus::Active { is_toggled: false });
            assert_eq!(
                off.background_border_color,
                parse_hex(tokens.divider_strong)
            );
            let hovered =
                toggle_appearance(mode)(&theme, TogglerStatus::Hovered { is_toggled: true });
            assert_eq!(
                hovered.background,
                Background::Color(with_alpha_local(
                    parse_hex(tokens.text_primary),
                    motion::HOVER_OPACITY
                ))
            );

            let _toggle: iced::widget::Toggler<'static, AppMessage> =
                toggle_switch(mode, "Focus mode", true, |_on: bool| {
                    AppMessage::ToggleTheme
                });
        }
    }

    #[test]
    fn labeled_input_constructs_with_helper_and_error_in_both_modes() {
        for mode in MODES {
            let tokens = tokens_for(mode);
            let plain: Element<'static, AppMessage> = labeled_input(
                mode,
                "Provider",
                "Provider name",
                "abc",
                |_v: String| AppMessage::ToggleTheme,
                Some(InputHint {
                    text: "Shown as-is",
                    error: false,
                }),
                false,
            );
            let error: Element<'static, AppMessage> = labeled_input(
                mode,
                "API key",
                "api key",
                "",
                |_v: String| AppMessage::ToggleTheme,
                Some(InputHint {
                    text: "Required",
                    error: true,
                }),
                true,
            );
            let _plain: Element<'static, AppMessage> = plain;
            let _error: Element<'static, AppMessage> = error;
            // Error hint color is the red token; helper color never is.
            let error_color = parse_hex(tokens.error);
            let helper_color = parse_hex(tokens.text_secondary);
            assert_ne!(error_color, helper_color);
            let _label: Element<'static, AppMessage> = label_for_input(mode, "Name");
            let _bare: Element<'static, AppMessage> = labeled_input(
                mode,
                "Name",
                "",
                "",
                |_v: String| AppMessage::ToggleTheme,
                None,
                false,
            );
        }
    }

    #[test]
    fn icon_button_constructs_with_tooltip() {
        const { assert!(ICON_BUTTON_SIZE == 32.0) };
        for mode in MODES {
            let _icon: Element<'static, AppMessage> = icon_button(
                mode,
                ButtonVariant::Ghost,
                "⋯",
                "More actions",
                Some(AppMessage::ToggleTheme),
            );
        }
    }
}
