//! Shell, modal, scrim, toast, drawer, and geometric icon frame styles.

use iced::widget::container;
use iced::{Color, Theme};

use crate::app::{ThemeMode, ToastTone};
use crate::ui::theme::{card_border, parse_hex, radius, surface_elevated, tokens_for};

use super::{INNER_CARD_RADIUS, flat_container, progress_clamped, with_alpha};

/// Modal scrim color and target alpha matching Mobile parity: pure black at
/// 0.48 on Light (keeps yellow from turning muddy olive), 0.68 on Dark, and
/// 0.78 on Extra Dark OLED.
fn scrim_base_and_alpha(mode: ThemeMode) -> (Color, f32) {
    match mode {
        ThemeMode::Light => (Color::BLACK, 0.48),
        ThemeMode::Dark => (Color::BLACK, 0.68),
        ThemeMode::ExtraDark => (Color::BLACK, 0.78),
    }
}

/// Floating toast container styled by [`ToastTone`]: [`surface_elevated`]
/// fill, semantic hairline (`card_border` for Info, `success`/`warning`/
/// `error` tokens for status tones), `12px` radius, zero shadow.
pub fn toast_container_style(
    mode: ThemeMode,
    tone: ToastTone,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = surface_elevated(mode);
    let border = match tone {
        ToastTone::Info => card_border(mode),
        ToastTone::Success => parse_hex(tokens.success),
        ToastTone::Warning => parse_hex(tokens.warning),
        ToastTone::Error => parse_hex(tokens.error),
    };
    let ink = parse_hex(tokens.text_primary);
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, INNER_CARD_RADIUS)
}

/// The full-window shell panel behind every view: `background` fill, a
/// `divider_subtle` hairline (currently zero-width, kept token-derived for
/// future 1px hairlines), no radius, and text inheriting `text_primary`.
pub fn shell_panel_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let (bg, ink, divider) = (
        parse_hex(tokens.background),
        parse_hex(tokens.text_primary),
        parse_hex(tokens.divider_subtle),
    );
    move |_| flat_container(Some(ink), Some(bg), divider, 0.0, radius::NONE)
}

/// The modal dialog card itself (not the backdrop): [`surface_elevated`]
/// fill (`#FFFFFF` Light, `#242424` Dark, `#171717` Extra Dark) and a
/// [`card_border`] hairline (visible `#333333` on Extra Dark), radius
/// `MEDIUM`.
pub fn modal_card_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let card_bg = surface_elevated(mode);
    let border = card_border(mode);
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_primary)),
            Some(card_bg),
            border,
            1.0,
            radius::MEDIUM,
        )
    }
}

/// The scrim behind a centered modal: pure black at `0.48` alpha on Light
/// (keeps Essential Yellow clean instead of muddy olive), `0.68` on Dark,
/// and `0.78` on Extra Dark OLED.
pub fn modal_scrim_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let (base, alpha) = scrim_base_and_alpha(mode);
    let scrim = with_alpha(base, alpha);
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_primary)),
            Some(scrim),
            parse_hex(tokens.divider_subtle),
            0.0,
            radius::NONE,
        )
    }
}

/// Token container style for a media frame (screenshot originals, thumbnails,
/// preview wells): `surface` fill, `divider_strong` hairline, radius
/// `MEDIUM`, no shadow.
pub fn media_frame_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let (bg, border) = (parse_hex(tokens.surface), parse_hex(tokens.divider_strong));
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_primary)),
            Some(bg),
            border,
            1.0,
            radius::MEDIUM,
        )
    }
}

/// The scrim behind a spring-animated overlay, dimming proportionally to
/// spring progress: identical colors to [`modal_scrim_style`] at `progress =
/// 1.0`, fully transparent at `0.0`, with progress clamped so overshoot or
/// undershoot keeps alpha inside `0.0..=1.0`. No shadow, radius `NONE`.
pub fn modal_scrim_alpha_style(
    mode: ThemeMode,
    progress: f32,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let (base, base_alpha) = scrim_base_and_alpha(mode);
    let alpha = base_alpha * progress_clamped(progress);
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_primary)),
            Some(with_alpha(base, alpha)),
            parse_hex(tokens.divider_subtle),
            0.0,
            radius::NONE,
        )
    }
}

/// The floating overlay drawer panel (sidebar overlay, animated drawers):
/// a `surface` fill — kept deliberately below the `surface_raised` tier so
/// hovered nav items inside the drawer still lift visibly against it — a
/// `divider_strong` hairline, radius `MEDIUM`, no shadow.
#[cfg(test)]
pub fn overlay_drawer_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let (bg, border, ink) = (
        parse_hex(tokens.surface),
        parse_hex(tokens.divider_strong),
        parse_hex(tokens.text_primary),
    );
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, radius::MEDIUM)
}

/// The outer frame of the geometric sidebar-panel icon: a transparent
/// rounded rectangle outline in the given ink. Built from a plain container
/// so no Unicode glyph is involved.
pub fn sidebar_icon_frame_style(
    ink: Color,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    move |_| flat_container(Some(ink), None, ink, 1.5, radius::SMALL)
}

/// The filled left column of the geometric sidebar-panel icon: a solid ink
/// bar with radius `SMALL`, no border beyond its own fill edge.
pub fn sidebar_icon_bar_style(
    ink: Color,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    move |_| flat_container(Some(ink), Some(ink), ink, 0.0, radius::SMALL)
}

/// Crisp rectangular frame of the Dock/Undock icon: a 1px ink outline with
/// radius `NONE`, no fill, no shadow.
pub fn dock_icon_frame_style(
    ink: Color,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    move |_| flat_container(Some(ink), None, ink, 1.0, radius::NONE)
}

/// The left pane of the Dock/Undock icon (radius `NONE`, no shadow):
/// `filled = true` renders the solid ink pane of the Docked state,
/// `filled = false` the outlined 1px hairline pane of the Undocked state.
pub fn dock_icon_pane_style(
    ink: Color,
    filled: bool,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    move |_| {
        flat_container(
            Some(ink),
            filled.then_some(ink),
            ink,
            if filled { 0.0 } else { 1.0 },
            radius::NONE,
        )
    }
}
