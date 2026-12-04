//! Structural surfaces: dividers, panels, sidebar navigation, and data rows.
//!
//! Flat surfaces only: hairline borders, token backgrounds, zero shadows,
//! zero gradients (design/TOKENS.toml `motion`).

use crate::app::ThemeMode;
use crate::ui::theme::fonts::UI_FONT_SEMIBOLD;
use crate::ui::theme::styles::{self, no_shadow, status_emphasis};
use crate::ui::theme::{parse_hex, radius, spacing, tokens_for, typography};

use iced::widget::button::Status as ButtonStatus;
use iced::widget::{button, container, rule, text};
use iced::{Background, Border, Color, Element, Theme};

use std::borrow::Cow;

/// Hairline separator in `divider_subtle`.
pub fn divider_subtle(mode: ThemeMode) -> iced::widget::Rule<'static> {
    rule::horizontal(1).style(styles::divider_subtle_style(mode))
}

/// Structural separator in `divider_strong` — a 1px hairline (the design
/// system ships no 2px rules).
pub fn divider_strong(mode: ThemeMode) -> iced::widget::Rule<'static> {
    rule::horizontal(1).style(styles::divider_strong_style(mode))
}

/// Card surface: `surface` background, subtle hairline, `medium` radius.
pub fn surface_panel<'a, Message>(
    mode: ThemeMode,
    content: impl Into<Element<'a, Message>>,
) -> iced::widget::Container<'a, Message> {
    container(content)
        .padding(spacing::LG)
        .style(styles::surface_panel(mode))
}

/// Nested/active surface: `surface_raised` background, strong hairline.
pub fn surface_raised_panel<'a, Message>(
    mode: ThemeMode,
    content: impl Into<Element<'a, Message>>,
) -> iced::widget::Container<'a, Message> {
    container(content)
        .padding(spacing::MD)
        .style(styles::surface_raised_panel(mode))
}

/// Sidebar nav style: active items invert to monochrome, inactive items sit
/// flat with `text_secondary`; hover lifts to `surface_raised`.
pub fn nav_item_appearance(
    mode: ThemeMode,
    active: bool,
) -> impl Fn(&Theme, ButtonStatus) -> iced::widget::button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        if active {
            let emphasis = status_emphasis(status);
            let ink = Color {
                a: parse_hex(tokens.text_primary).a * emphasis,
                ..parse_hex(tokens.text_primary)
            };
            iced::widget::button::Style {
                background: Some(Background::Color(ink)),
                text_color: Color {
                    a: parse_hex(tokens.background).a * emphasis,
                    ..parse_hex(tokens.background)
                },
                border: Border {
                    color: ink,
                    width: 1.0,
                    radius: radius::SMALL.into(),
                },
                shadow: no_shadow(),
                snap: false,
            }
        } else {
            let background = match status {
                ButtonStatus::Active | ButtonStatus::Disabled => None,
                ButtonStatus::Hovered | ButtonStatus::Pressed => {
                    Some(Background::Color(parse_hex(tokens.surface_raised)))
                }
            };
            let factor = if matches!(status, ButtonStatus::Disabled) {
                0.5
            } else {
                1.0
            };
            iced::widget::button::Style {
                background,
                text_color: Color {
                    a: parse_hex(tokens.text_secondary).a * factor,
                    ..parse_hex(tokens.text_secondary)
                },
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: radius::SMALL.into(),
                },
                shadow: no_shadow(),
                snap: false,
            }
        }
    }
}

/// A sidebar navigation entry; the active item uses monochrome inversion.
pub fn sidebar_nav_item<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    active: bool,
    on_press: Option<Message>,
) -> iced::widget::Button<'a, Message> {
    let item = button(
        text(label.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY),
    )
    .width(iced::Length::Fill)
    .padding([spacing::SM, spacing::MD])
    .style(nav_item_appearance(mode, active));
    match on_press {
        Some(message) => item.on_press(message),
        None => item,
    }
}

/// A flat row of cells on the base surface tier, separated hairlines handled
/// by the caller via [`divider_subtle`].
pub fn data_row<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    cells: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    container(
        iced::widget::Row::with_children(cells)
            .spacing(spacing::MD)
            .align_y(iced::Alignment::Center),
    )
    .padding([spacing::SMD, spacing::MLG])
    .style(styles::surface_panel(mode))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{AppMessage, ThemeMode};
    use crate::ui::theme::theme_for;

    const MODES: [ThemeMode; 2] = [ThemeMode::Light, ThemeMode::Dark];

    #[test]
    fn dividers_use_the_strong_and_subtle_tokens() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            assert_eq!(
                styles::divider_subtle_style(mode)(&theme).color,
                parse_hex(tokens.divider_subtle)
            );
            assert_eq!(
                styles::divider_strong_style(mode)(&theme).color,
                parse_hex(tokens.divider_strong)
            );
            let _subtle: iced::widget::Rule<'static> = divider_subtle(mode);
            let _strong: iced::widget::Rule<'static> = divider_strong(mode);
        }
    }

    #[test]
    fn panels_are_token_derived_and_shadowless() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let panel = styles::surface_panel(mode)(&theme);
            assert_eq!(
                panel.background,
                Some(Background::Color(parse_hex(tokens.surface)))
            );
            assert_eq!(panel.shadow.color, Color::TRANSPARENT);
            let raised = styles::surface_raised_panel(mode)(&theme);
            assert_eq!(
                raised.background,
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            );
            assert_eq!(raised.border.color, parse_hex(tokens.divider_strong));
            let _panel: iced::widget::Container<'static, AppMessage> =
                surface_panel(mode, text("content"));
            let _raised: iced::widget::Container<'static, AppMessage> =
                surface_raised_panel(mode, text("nested"));
        }
    }

    #[test]
    fn active_nav_item_inverts_to_monochrome_never_red() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let active = nav_item_appearance(mode, true)(&theme, ButtonStatus::Active);
            assert_eq!(
                active.background,
                Some(Background::Color(parse_hex(tokens.text_primary)))
            );
            assert_eq!(active.text_color, parse_hex(tokens.background));
            assert_ne!(
                active.background,
                Some(Background::Color(parse_hex(tokens.error)))
            );

            let inactive = nav_item_appearance(mode, false)(&theme, ButtonStatus::Active);
            assert_eq!(inactive.background, None);
            assert_eq!(inactive.border.width, 0.0);
            let hovered = nav_item_appearance(mode, false)(&theme, ButtonStatus::Hovered);
            assert_eq!(
                hovered.background,
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            );
        }
    }

    #[test]
    fn nav_item_and_data_row_construct_in_both_modes() {
        for mode in MODES {
            let _nav: iced::widget::Button<'static, AppMessage> =
                sidebar_nav_item(mode, "Dashboard", true, Some(AppMessage::ToggleTheme));
            let _nav_off: iced::widget::Button<'static, AppMessage> =
                sidebar_nav_item(mode, "Settings", false, None);
            let _row: Element<'static, AppMessage> = data_row(
                mode,
                vec![
                    text("Name").into(),
                    text("2 tasks").into(),
                    divider_subtle(mode).into(),
                ],
            );
        }
    }
}
