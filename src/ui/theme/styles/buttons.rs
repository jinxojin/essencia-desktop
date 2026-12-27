//! Button styles derived from design tokens.

use iced::widget::button::{self, Status as ButtonStatus};
use iced::{Background, Border, Color, Theme};

use crate::app::ThemeMode;
use crate::ui::theme::{
    card_border, grey_strong, highlight_fill, highlight_ink, motion, parse_hex, radius,
    surface_inset, tokens_for,
};

use super::{
    card_button_style_with_radius, mix_colors, no_shadow, processing_card_button_style_with_radius,
    status_emphasis, token_border, with_alpha,
};

/// Primary button: monochrome inversion — fill `text_primary`, label
/// `background`, `text_primary` hairline. Never red: `accent` is a signal
/// color only (docs/COMPONENTS.md). Hover fades to 0.8; press deepens the
/// fill toward `background`; disabled renders at 0.5 alpha with no hover.
pub fn primary_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let base = parse_hex(tokens.text_primary);
    let label = parse_hex(tokens.background);
    move |_, status| {
        let (fill, text_color) = match status {
            ButtonStatus::Active => (base, label),
            ButtonStatus::Hovered => (
                with_alpha(base, motion::HOVER_OPACITY),
                with_alpha(label, motion::HOVER_OPACITY),
            ),
            ButtonStatus::Pressed => (mix_colors(base, label, 0.16), label),
            ButtonStatus::Disabled => (
                parse_hex(tokens.surface_raised),
                parse_hex(tokens.text_muted),
            ),
        };
        button::Style {
            background: Some(Background::Color(fill)),
            text_color,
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
/// Hover reveals `surface_raised`; press shifts deeper toward
/// `divider_strong` and tightens the hairline to `grey_strong`.
pub fn secondary_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let raised = parse_hex(tokens.surface_raised);
    let strong = parse_hex(tokens.divider_strong);
    let pressed_bg = mix_colors(raised, strong, 0.55);
    let pressed_border = grey_strong(mode);
    move |_, status| {
        let background = match status {
            ButtonStatus::Active | ButtonStatus::Disabled => None,
            ButtonStatus::Hovered => Some(Background::Color(raised)),
            ButtonStatus::Pressed => Some(Background::Color(pressed_bg)),
        };
        let disabled_factor = if matches!(status, ButtonStatus::Disabled) {
            0.5
        } else {
            1.0
        };
        let mut border = token_border(tokens.divider_strong, 1.0, radius::SMALL);
        if matches!(status, ButtonStatus::Pressed) {
            border.color = pressed_border;
        } else {
            border.color = with_alpha(border.color, disabled_factor);
        }
        button::Style {
            background,
            text_color: with_alpha(parse_hex(tokens.text_primary), disabled_factor),
            border,
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Ghost button: borderless text-only control; hover reveals `surface_raised`,
/// press shifts deeper toward `divider_strong` and promotes ink to
/// `text_primary`.
pub fn ghost_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let raised = parse_hex(tokens.surface_raised);
    let strong = parse_hex(tokens.divider_strong);
    let pressed_bg = mix_colors(raised, strong, 0.55);
    let primary_ink = parse_hex(tokens.text_primary);
    move |_, status| {
        let (background, text_color) = match status {
            ButtonStatus::Active => (None, parse_hex(tokens.text_secondary)),
            ButtonStatus::Disabled => (None, with_alpha(parse_hex(tokens.text_secondary), 0.5)),
            ButtonStatus::Hovered => (
                Some(Background::Color(raised)),
                parse_hex(tokens.text_secondary),
            ),
            ButtonStatus::Pressed => (Some(Background::Color(pressed_bg)), primary_ink),
        };
        button::Style {
            background,
            text_color,
            border: token_border(tokens.divider_subtle, 0.0, radius::SMALL),
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Quiet button: the understated tertiary action — borderless, no fill while
/// idle, `text_muted` ink (dimmed through the shared emphasis curve), a faint
/// `surface_raised` wash on hover, and a deeper `divider_strong` shift on
/// press. Reserved for auxiliary controls like the Spotlight `Clear` so they
/// never compete with Ghost or Secondary actions. Radius `SMALL`, no shadow.
pub fn quiet_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let ink = parse_hex(tokens.text_muted);
    let raised = parse_hex(tokens.surface_raised);
    let pressed_bg = mix_colors(raised, parse_hex(tokens.divider_strong), 0.55);
    move |_, status| {
        let background = match status {
            ButtonStatus::Active | ButtonStatus::Disabled => None,
            ButtonStatus::Hovered => Some(Background::Color(raised)),
            ButtonStatus::Pressed => Some(Background::Color(pressed_bg)),
        };
        button::Style {
            background,
            text_color: with_alpha(ink, status_emphasis(status)),
            border: token_border(tokens.divider_subtle, 0.0, radius::SMALL),
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Destructive button: the `error` signal fill with `accent_ink` text.
/// Reserved for confirmations with consequences, never decoration.
/// Hover fades to 0.8; press darkens the fill; disabled renders at 0.5 alpha.
pub fn destructive_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let base = parse_hex(tokens.error);
    let label = parse_hex(tokens.accent_ink);
    move |_, status| {
        let (fill, text_color) = match status {
            ButtonStatus::Active => (base, label),
            ButtonStatus::Hovered => (
                with_alpha(base, motion::HOVER_OPACITY),
                with_alpha(label, motion::HOVER_OPACITY),
            ),
            ButtonStatus::Pressed => (mix_colors(base, Color::BLACK, 0.18), label),
            ButtonStatus::Disabled => (
                parse_hex(tokens.surface_raised),
                parse_hex(tokens.text_muted),
            ),
        };
        button::Style {
            background: Some(Background::Color(fill)),
            text_color,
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

/// Execute button: the Essential Yellow action fill with `essential_yellow_ink`
/// (#111111) text and a matching 1px border at the same emphasized fill color.
/// Hover emphasis 0.8, press deepens toward `essential_yellow_ink`, disabled
/// 0.5 alpha, radius `SMALL`, zero shadow — the shared control rule applied
/// to the single accent fill in the palette.
pub fn execute_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let base = parse_hex(tokens.essential_yellow);
    let label = parse_hex(tokens.essential_yellow_ink);
    move |_, status| {
        let (fill, text_color) = match status {
            ButtonStatus::Active => (base, label),
            ButtonStatus::Hovered => (
                with_alpha(base, motion::HOVER_OPACITY),
                with_alpha(label, motion::HOVER_OPACITY),
            ),
            ButtonStatus::Pressed => (mix_colors(base, label, 0.14), label),
            ButtonStatus::Disabled => (
                parse_hex(tokens.surface_raised),
                parse_hex(tokens.text_muted),
            ),
        };
        button::Style {
            background: Some(Background::Color(fill)),
            text_color,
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

/// Hover-capable filter pill / chip button (Mobile parity): uses
/// [`highlight_fill`] / [`highlight_ink`] when selected, and crisp
/// [`card_border`] + hover tint when unselected.
pub fn pill_button_style(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let sel_fill = highlight_fill(mode);
    let sel_ink = highlight_ink(mode);
    let idle_fill = parse_hex(tokens.surface);
    let hover_fill = surface_inset(mode);
    let pressed_fill = mix_colors(hover_fill, parse_hex(tokens.divider_strong), 0.35);
    let idle_border = card_border(mode);
    let strong_border = parse_hex(tokens.divider_strong);
    let idle_ink = parse_hex(tokens.text_secondary);
    let active_ink = parse_hex(tokens.text_primary);
    move |_, status| {
        if selected {
            let (fill, text_color) = match status {
                ButtonStatus::Active => (sel_fill, sel_ink),
                ButtonStatus::Hovered => (
                    with_alpha(sel_fill, motion::HOVER_OPACITY),
                    with_alpha(sel_ink, motion::HOVER_OPACITY),
                ),
                ButtonStatus::Pressed => (mix_colors(sel_fill, sel_ink, 0.12), sel_ink),
                ButtonStatus::Disabled => (with_alpha(sel_fill, 0.5), with_alpha(sel_ink, 0.5)),
            };
            button::Style {
                background: Some(Background::Color(fill)),
                text_color,
                border: Border {
                    color: fill,
                    width: 1.0,
                    radius: radius::PILL.into(),
                },
                shadow: no_shadow(),
                snap: false,
            }
        } else {
            let (fill, border_color, text_color) = match status {
                ButtonStatus::Active => (idle_fill, idle_border, idle_ink),
                ButtonStatus::Hovered => (hover_fill, strong_border, active_ink),
                ButtonStatus::Pressed => (pressed_fill, grey_strong(mode), active_ink),
                ButtonStatus::Disabled => (
                    with_alpha(idle_fill, 0.5),
                    with_alpha(idle_border, 0.5),
                    with_alpha(idle_ink, 0.5),
                ),
            };
            button::Style {
                background: Some(Background::Color(fill)),
                text_color,
                border: Border {
                    color: border_color,
                    width: 1.0,
                    radius: radius::PILL.into(),
                },
                shadow: no_shadow(),
                snap: false,
            }
        }
    }
}

/// Sidebar navigation pill: filled [`highlight_fill`] / [`highlight_ink`]
/// when active, clean borderless hover tint when inactive (no heavy outline
/// box). Radius `PILL`, zero shadow.
pub fn sidebar_nav_pill_style(
    mode: ThemeMode,
    active: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let sel_fill = highlight_fill(mode);
    let sel_ink = highlight_ink(mode);
    let hover_fill = surface_inset(mode);
    let pressed_fill = mix_colors(hover_fill, parse_hex(tokens.divider_strong), 0.45);
    let idle_ink = parse_hex(tokens.text_secondary);
    let primary_ink = parse_hex(tokens.text_primary);
    move |_, status| {
        if active {
            let (fill, text_color) = match status {
                ButtonStatus::Active => (sel_fill, sel_ink),
                ButtonStatus::Hovered => (with_alpha(sel_fill, motion::HOVER_OPACITY), sel_ink),
                ButtonStatus::Pressed => (mix_colors(sel_fill, sel_ink, 0.12), sel_ink),
                ButtonStatus::Disabled => (with_alpha(sel_fill, 0.5), with_alpha(sel_ink, 0.5)),
            };
            button::Style {
                background: Some(Background::Color(fill)),
                text_color,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: radius::PILL.into(),
                },
                shadow: no_shadow(),
                snap: false,
            }
        } else {
            let (background, text_color) = match status {
                ButtonStatus::Active => (None, idle_ink),
                ButtonStatus::Hovered => (Some(Background::Color(hover_fill)), primary_ink),
                ButtonStatus::Pressed => (Some(Background::Color(pressed_fill)), primary_ink),
                ButtonStatus::Disabled => (None, with_alpha(idle_ink, 0.5)),
            };
            button::Style {
                background,
                text_color,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: radius::PILL.into(),
                },
                shadow: no_shadow(),
                snap: false,
            }
        }
    }
}

/// A fully transparent button chrome — used when the visual chrome lives in
/// an inner container (clickable chips) instead of the button itself.
pub fn transparent_button_style()
-> impl Fn(&Theme, iced::widget::button::Status) -> iced::widget::button::Style + Copy + 'static {
    move |_, _| iced::widget::button::Style {
        background: None,
        text_color: Color::TRANSPARENT,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: radius::NONE.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The sidebar Search action button: idle it sits on `surface` with a
/// `divider_strong` hairline and `text_secondary` ink; hover/press lift the
/// fill to `surface_raised`. While the search modal is open it keeps a solid
/// `surface_raised` fill with a `text_muted` border and `text_primary` ink.
/// Text dims via the shared emphasis curve; radius `SMALL`, no shadow.
pub fn search_action_button_style(
    mode: ThemeMode,
    active: bool,
) -> impl Fn(&Theme, iced::widget::button::Status) -> iced::widget::button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let raised = parse_hex(tokens.surface_raised);
    let surface = parse_hex(tokens.surface);
    let (active_border, active_ink) =
        (parse_hex(tokens.text_muted), parse_hex(tokens.text_primary));
    let idle_border = parse_hex(tokens.divider_strong);
    let idle_ink = parse_hex(tokens.text_secondary);
    move |_, status| {
        let emphasis = status_emphasis(status);
        let (bg, border_color, ink) = if active {
            (raised, active_border, active_ink)
        } else {
            let bg =
                match status {
                    iced::widget::button::Status::Hovered
                    | iced::widget::button::Status::Pressed => raised,
                    iced::widget::button::Status::Active
                    | iced::widget::button::Status::Disabled => surface,
                };
            (bg, idle_border, idle_ink)
        };
        iced::widget::button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color {
                a: ink.a * emphasis,
                ..ink
            },
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius::SMALL.into(),
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Card button style with an Essential Yellow border tint while Local AI is
/// processing the capture (mirroring mobile `DesktopCaptureCard` ADR-0066).
pub fn processing_card_button_style(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    processing_card_button_style_with_radius(mode, selected, radius::MEDIUM)
}

/// Token button style for capture cards: `surface` fill (raised tier when
/// selected), [`card_border`] hairline (`#333333` on Extra Dark, brightening
/// to `divider_strong` on hover and when selected), radius `MEDIUM`, no shadow.
pub fn card_button_style(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    card_button_style_with_radius(mode, selected, radius::MEDIUM)
}

/// Token button style for list rows (owned quick-access list): raised fill
/// when selected (dimmed on hover/press via the shared emphasis curve), a
/// `text_muted` hairline at 1px only when selected, radius `SMALL`,
/// no shadow.
pub fn list_row_button_style(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, iced::widget::button::Status) -> iced::widget::button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let fill = parse_hex(tokens.surface_raised);
    let border = parse_hex(tokens.text_muted);
    let ink = parse_hex(tokens.text_primary);
    move |_, status| {
        let background = if selected {
            Some(Background::Color(fill))
        } else if matches!(
            status,
            iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed
        ) {
            Some(Background::Color(with_alpha(fill, status_emphasis(status))))
        } else {
            None
        };
        iced::widget::button::Style {
            background,
            text_color: ink,
            border: Border {
                color: border,
                width: if selected { 1.0 } else { 0.0 },
                radius: radius::SMALL.into(),
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// High-contrast ghost button painted on top of a solid `tokens.error` banner.
pub fn on_error_ghost_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let ink = parse_hex(tokens_for(mode).accent_ink);
    let hover_bg = with_alpha(ink, 0.14);
    let pressed_bg = with_alpha(ink, 0.24);
    move |_, status| {
        let (background, text_color) = match status {
            ButtonStatus::Active => (None, ink),
            ButtonStatus::Hovered => (Some(Background::Color(hover_bg)), ink),
            ButtonStatus::Pressed => (Some(Background::Color(pressed_bg)), ink),
            ButtonStatus::Disabled => (None, with_alpha(ink, 0.5)),
        };
        button::Style {
            background,
            text_color,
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
