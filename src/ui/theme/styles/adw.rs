//! GNOME HIG / Libadwaita desktop geometry styles.

use iced::widget::button::{self, Status as ButtonStatus};
use iced::widget::container;
use iced::{Background, Border, Color, Theme};

use crate::app::ThemeMode;
use crate::ui::theme::{
    card_border, highlight_fill, highlight_ink, motion, parse_hex, radius, sidebar_surface,
    surface_elevated, surface_inset, tokens_for,
};

use super::{
    ADW_CARD_RADIUS, ADW_NAV_RADIUS, ADW_TOGGLE_RADIUS, RowCorners, card_button_style_with_radius,
    flat_container, mix_colors, no_shadow, processing_card_button_style_with_radius, row_radius,
    status_emphasis, with_alpha,
};

/// Docked sidebar and inspector split-pane surface: derived
/// [`sidebar_surface`] fill, zero border, zero radius, zero shadow.
pub fn sidebar_pane_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = sidebar_surface(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_| flat_container(Some(ink), Some(bg), Color::TRANSPARENT, 0.0, radius::NONE)
}

/// Top workspace/rail header bar: flat `background` fill, zero border, zero
/// radius (callers render a full-width `1px` `divider_subtle` below it).
pub fn header_bar_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = parse_hex(tokens.background);
    let ink = parse_hex(tokens.text_primary);
    move |_| flat_container(Some(ink), Some(bg), Color::TRANSPARENT, 0.0, radius::NONE)
}

/// Libadwaita boxed list / desktop card container: `surface` fill, `1px`
/// [`card_border`], crisp `ADW_CARD_RADIUS` (`12px`), zero shadow.
pub fn boxed_list_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = parse_hex(tokens.surface);
    let ink = parse_hex(tokens.text_primary);
    let border = card_border(mode);
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, ADW_CARD_RADIUS)
}

/// Desktop capture card button with `ADW_CARD_RADIUS` (`12px`) and
/// Essential Yellow processing hairline while Local AI runs.
pub fn adw_processing_card_button_style(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    processing_card_button_style_with_radius(mode, selected, ADW_CARD_RADIUS)
}

/// Desktop capture card button with `ADW_CARD_RADIUS` (`12px`): `surface`
/// fill (raised when selected), [`card_border`] idle, `divider_strong` on
/// hover/selected, zero shadow.
pub fn adw_card_button_style(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    card_button_style_with_radius(mode, selected, ADW_CARD_RADIUS)
}

/// Flat row hover/press button for `ActionRow` / `ExpanderRow` inside a
/// `boxed_list`: transparent when idle & unselected, [`surface_inset`] when
/// selected or hovered, deepened on press, zero border, concentric `corners`.
pub fn adw_row_button_style_with_corners(
    mode: ThemeMode,
    selected: bool,
    corners: RowCorners,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let inset = surface_inset(mode);
    let pressed = mix_colors(inset, parse_hex(tokens.divider_strong), 0.35);
    let ink = parse_hex(tokens.text_primary);
    let radius = row_radius(corners);
    move |_, status| {
        let (background, text_color) = match status {
            ButtonStatus::Active => (selected.then_some(Background::Color(inset)), ink),
            ButtonStatus::Hovered => (Some(Background::Color(inset)), ink),
            ButtonStatus::Pressed => (Some(Background::Color(pressed)), ink),
            ButtonStatus::Disabled => (
                selected.then_some(Background::Color(with_alpha(inset, 0.5))),
                with_alpha(ink, 0.5),
            ),
        };
        button::Style {
            background,
            text_color,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius,
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Flat row hover/press button for interior `ActionRow` / `ExpanderRow` items
/// inside a `boxed_list` (zero radius).
#[cfg(test)]
pub fn adw_row_button_style(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    adw_row_button_style_with_corners(mode, selected, RowCorners::None)
}

/// Clickable nested row button sitting inside `adw_expander_nested_style`
/// (`surface_inset` fill), mixing toward `divider_strong` so selection,
/// hover, and press stay clearly distinct with concentric corner rounding.
pub fn adw_nested_row_button_style(
    mode: ThemeMode,
    selected: bool,
    corners: RowCorners,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let inset = surface_inset(mode);
    let strong = parse_hex(tokens.divider_strong);
    let sel_fill = mix_colors(inset, strong, 0.22);
    let hover_fill = mix_colors(inset, strong, 0.28);
    let pressed_fill = mix_colors(inset, strong, 0.44);
    let ink = parse_hex(tokens.text_primary);
    let radius = row_radius(corners);
    move |_, status| {
        let (background, text_color) = match status {
            ButtonStatus::Active => (selected.then_some(Background::Color(sel_fill)), ink),
            ButtonStatus::Hovered => (Some(Background::Color(hover_fill)), ink),
            ButtonStatus::Pressed => (Some(Background::Color(pressed_fill)), ink),
            ButtonStatus::Disabled => (
                selected.then_some(Background::Color(with_alpha(sel_fill, 0.5))),
                with_alpha(ink, 0.5),
            ),
        };
        button::Style {
            background,
            text_color,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius,
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Subtle recessed fill for expanded child rows inside an `ExpanderRow`,
/// rounding the specified bottom/top corners concentrically with `boxed_list`.
pub fn adw_expander_nested_style_with_corners(
    mode: ThemeMode,
    corners: RowCorners,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = surface_inset(mode);
    let ink = parse_hex(tokens.text_primary);
    let radius = row_radius(corners);
    move |_| container::Style {
        text_color: Some(ink),
        background: Some(Background::Color(bg)),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius,
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// Subtle recessed fill for interior expanded child rows inside an `ExpanderRow`.
#[cfg(test)]
pub(super) fn adw_expander_nested_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    adw_expander_nested_style_with_corners(mode, RowCorners::None)
}

/// Header bar matching `sidebar_surface` split panes (Settings rail and Inspector).
pub fn adw_pane_header_bar_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = sidebar_surface(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_| flat_container(Some(ink), Some(bg), Color::TRANSPARENT, 0.0, radius::NONE)
}

/// Inset sub-panel inside a `boxed_list` or expander (`8px` radius).
pub fn adw_inset_panel_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = surface_inset(mode);
    let border = card_border(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, ADW_TOGGLE_RADIUS)
}

/// Elevated floating panel (`12px` radius) for context menus, floating
/// banners, and the standalone popup window.
pub fn adw_floating_panel_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = surface_elevated(mode);
    let border = card_border(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, ADW_CARD_RADIUS)
}

/// Compact tooltip container (`6px` radius).
pub fn adw_tooltip_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = surface_elevated(mode);
    let border = card_border(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, radius::SMALL)
}

/// Hover-revealed overlay drawer matching the docked sidebar surface with a
/// flat left window edge and `12px` right corners.
pub fn adw_overlay_drawer_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = sidebar_surface(mode);
    let border = card_border(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_| container::Style {
        text_color: Some(ink),
        background: Some(Background::Color(bg)),
        border: Border {
            color: border,
            width: 1.0,
            radius: iced::border::right(ADW_CARD_RADIUS),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// Media frame (`8px` radius) designed to nest concentrically inside `12px` cards.
pub fn adw_media_frame_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = parse_hex(tokens.surface);
    let border = card_border(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, ADW_TOGGLE_RADIUS)
}

/// Inline confirmation banner (`8px` radius) nested inside `12px` boxed lists.
pub fn adw_confirmation_banner_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = surface_elevated(mode);
    let border = parse_hex(tokens.error);
    let ink = parse_hex(tokens.text_primary);
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, ADW_TOGGLE_RADIUS)
}

/// Recessed track container for `AdwToggleGroup`: [`surface_inset`] fill,
/// `1px` [`card_border`], `ADW_TOGGLE_RADIUS` (`8px`).
pub fn adw_toggle_group_track_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = surface_inset(mode);
    let border = card_border(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, ADW_TOGGLE_RADIUS)
}

/// Segment button inside `AdwToggleGroup`: active uses [`highlight_fill`] /
/// [`highlight_ink`] with `radius::SMALL` (`6px`); inactive is transparent at
/// rest with subtle hover fill.
pub fn adw_toggle_group_item_style(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let sel_fill = highlight_fill(mode);
    let sel_ink = highlight_ink(mode);
    let inset = surface_inset(mode);
    let strong = parse_hex(tokens.divider_strong);
    let hover_fill = mix_colors(inset, strong, 0.25);
    let pressed_fill = mix_colors(inset, strong, 0.4);
    let idle_ink = parse_hex(tokens.text_secondary);
    let primary_ink = parse_hex(tokens.text_primary);
    move |_, status| {
        if selected {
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
                    radius: radius::SMALL.into(),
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
                    radius: radius::SMALL.into(),
                },
                shadow: no_shadow(),
                snap: false,
            }
        }
    }
}

/// Stadium capsule track for the inspector's segmented Overview | Ask
/// switch: recessed [`surface_inset`] fill, `1px` `divider_subtle` hairline,
/// full pill radius — one rounded band hugging its segment pills.
pub fn segmented_capsule_track_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = surface_inset(mode);
    let border = parse_hex(tokens.divider_subtle);
    move |_| flat_container(None, Some(bg), border, 1.0, radius::PILL)
}

/// Segment pill inside [`segmented_capsule_track_style`]: active fills
/// [`highlight_fill`] / [`highlight_ink`]; inactive stays a transparent ghost
/// with the shared subtle hover/press fills. Pill radius both ways.
pub fn segmented_capsule_item_style(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let sel_fill = highlight_fill(mode);
    let sel_ink = highlight_ink(mode);
    let inset = surface_inset(mode);
    let strong = parse_hex(tokens.divider_strong);
    let hover_fill = mix_colors(inset, strong, 0.25);
    let pressed_fill = mix_colors(inset, strong, 0.4);
    let idle_ink = parse_hex(tokens.text_secondary);
    let primary_ink = parse_hex(tokens.text_primary);
    move |_, status| {
        if selected {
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

/// Unified GNOME-style navigation row for both the main sidebar and Settings
/// category rail (`ADW_NAV_RADIUS = 8px`).
pub fn adw_nav_row_style(
    mode: ThemeMode,
    active: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let active_fill = match mode {
        ThemeMode::Light => parse_hex(tokens.surface),
        ThemeMode::Dark | ThemeMode::ExtraDark => parse_hex(tokens.surface_raised),
    };
    let active_border = match mode {
        ThemeMode::Light => card_border(mode),
        ThemeMode::Dark | ThemeMode::ExtraDark => parse_hex(tokens.divider_strong),
    };
    let display_ink = parse_hex(tokens.text_display);
    let primary_ink = parse_hex(tokens.text_primary);
    let idle_ink = parse_hex(tokens.text_secondary);
    let side_bg = sidebar_surface(mode);
    let hover_fill = mix_colors(side_bg, primary_ink, 0.06);
    let pressed_fill = mix_colors(side_bg, primary_ink, 0.11);
    move |_, status| {
        if active {
            let emphasis = status_emphasis(status);
            button::Style {
                background: Some(Background::Color(with_alpha(active_fill, emphasis))),
                text_color: display_ink,
                border: Border {
                    color: active_border,
                    width: 1.0,
                    radius: ADW_NAV_RADIUS.into(),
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
                    radius: ADW_NAV_RADIUS.into(),
                },
                shadow: no_shadow(),
                snap: false,
            }
        }
    }
}
