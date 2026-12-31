//! Structural surfaces: dividers, panels, sidebar navigation, and data rows.
//!
//! Flat surfaces only: hairline borders, token backgrounds, zero shadows.
//! The only gradient is the Pass 1.7 scroll-overflow edge fade mask, painted
//! with page-background tokens by `styles::edge_fade_style`.

use crate::app::{AppMessage, IconPack, ThemeMode};
use crate::ui::components::controls::{COMPACT_CLOSE_SIZE, svg_icon};
use crate::ui::icons::UiIcon;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::styles::{self, no_shadow, status_emphasis};
use crate::ui::theme::{highlight_ink, parse_hex, radius, spacing, tokens_for, typography};

use iced::widget::button::Status as ButtonStatus;
use iced::widget::{
    Row, Space, button, column, container, mouse_area, opaque, pin, rule, stack, text,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Theme};

use std::borrow::Cow;

/// Pure scroll-edge rule shared by the For You and Library filter rails
/// (Pass 1.7): a horizontal track overflows only when its content is wider
/// than the viewport by more than a pixel; the left/right edge fades appear
/// only when the viewport sits away from that edge. Kept as a pure helper so
/// the viewport math is testable without constructing an iced `Viewport`.
pub fn filter_rail_scroll_edges(
    bounds_width: f32,
    content_width: f32,
    relative_x: f32,
) -> (bool, bool) {
    let overflows = content_width > bounds_width + 1.0;
    (
        overflows && relative_x > 0.01,
        overflows && relative_x < 0.99,
    )
}

/// Scrollable filter rail with mobile-parity theme-aware edge fades. Layers
/// `fade_left`/`fade_right` 24px strips over the rail only when the track has
/// content hidden in that direction; zero overlays are added when neither side
/// overflows, keeping the base rail interactive and unmodified.
pub fn horizontal_edge_faded_rail<'a, Message: 'a>(
    mode: ThemeMode,
    rail: impl Into<Element<'a, Message>>,
    fade_left: bool,
    fade_right: bool,
) -> Element<'a, Message> {
    let rail = rail.into();
    match (fade_left, fade_right) {
        (false, false) => rail,
        (true, false) => stack![rail, edge_fade_layer(mode, true)].into(),
        (false, true) => stack![rail, edge_fade_layer(mode, false)].into(),
        (true, true) => stack![
            rail,
            edge_fade_layer(mode, true),
            edge_fade_layer(mode, false)
        ]
        .into(),
    }
}

fn edge_fade_layer<'a, Message: 'a>(mode: ThemeMode, left: bool) -> Element<'a, Message> {
    edge_fade_strip(styles::edge_fade_style(mode, left), left)
}

/// Sidebar-surface variant of [`horizontal_edge_faded_rail`] for rails that
/// sit on the Detail Inspector's split pane: the fade strips paint
/// `sidebar_surface` (via `styles::sidebar_edge_fade_style`) instead of
/// `tokens.background`, so the mask melts into the pane it covers instead
/// of reading as a hard wall. Same overflow rule and zero-overlay contract.
pub fn horizontal_edge_faded_sidebar_rail<'a, Message: 'a>(
    mode: ThemeMode,
    rail: impl Into<Element<'a, Message>>,
    fade_left: bool,
    fade_right: bool,
) -> Element<'a, Message> {
    let rail = rail.into();
    match (fade_left, fade_right) {
        (false, false) => rail,
        (true, false) => stack![rail, edge_fade_sidebar_layer(mode, true)].into(),
        (false, true) => stack![rail, edge_fade_sidebar_layer(mode, false)].into(),
        (true, true) => stack![
            rail,
            edge_fade_sidebar_layer(mode, true),
            edge_fade_sidebar_layer(mode, false)
        ]
        .into(),
    }
}

fn edge_fade_sidebar_layer<'a, Message: 'a>(mode: ThemeMode, left: bool) -> Element<'a, Message> {
    edge_fade_strip(styles::sidebar_edge_fade_style(mode, left), left)
}

/// Shared strip builder for both edge-fade families: a 24px container
/// filled with the given gradient style, pinned to the left or right edge
/// of a fill-width row.
fn edge_fade_strip<'a, Message: 'a>(
    style: impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static,
    left: bool,
) -> Element<'a, Message> {
    let strip = container(Space::new())
        .width(Length::Fixed(styles::EDGE_FADE_WIDTH))
        .height(Length::Fill)
        .style(style);
    container(strip)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(if left {
            Alignment::Start
        } else {
            Alignment::End
        })
        .into()
}

/// Hairline separator in `divider_subtle`.
pub fn divider_subtle<'a>(mode: ThemeMode) -> iced::widget::Rule<'a> {
    rule::horizontal(1).style(styles::divider_subtle_style(mode))
}

/// Structural separator in `divider_strong` — a 1px hairline (the design
/// system ships no 2px rules).
pub fn divider_strong<'a>(mode: ThemeMode) -> iced::widget::Rule<'a> {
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
            let text_base = parse_hex(tokens.text_primary);
            iced::widget::button::Style {
                background: Some(Background::Color(parse_hex(tokens.surface_raised))),
                text_color: Color {
                    a: text_base.a * emphasis,
                    ..text_base
                },
                border: Border {
                    color: parse_hex(tokens.text_muted),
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

/// A sidebar navigation entry; the active item uses a calm raised fill with
/// a 1px neutral border (slightly darker in Light, slightly brighter in
/// Dark) instead of harsh monochrome inversion.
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

/// A sidebar navigation entry with an optional count badge placed INSIDE the
/// nav button box: the label sits left, a `Fill` spacer pushes the badge to
/// the right edge of the same button row, so the badge never escapes the
/// item's own hit/hover box. Identical chrome to [`sidebar_nav_item`].
#[cfg(test)]
pub fn sidebar_nav_item_with_badge<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    active: bool,
    on_press: Option<Message>,
    badge: Option<Element<'a, Message>>,
) -> iced::widget::Button<'a, Message> {
    let mut children: Vec<Element<'a, Message>> = vec![
        text(label.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .into(),
        container(Space::new()).width(Length::Fill).into(),
    ];
    if let Some(badge) = badge {
        children.push(badge);
    }
    let item = button(
        iced::widget::Row::with_children(children)
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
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

/// Consistent top workspace header: display-weight sentence-case title on the
/// left, `Fill` spacer, optional trailing controls on the right.
pub fn page_header<'a, Message: 'a>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    trailing: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let mut header = Row::new()
        .push(
            text(title.into())
                .font(UI_FONT_SEMIBOLD)
                .size(typography::XL)
                .color(parse_hex(tokens.text_display)),
        )
        .push(container(Space::new()).width(Length::Fill))
        .spacing(spacing::MD)
        .align_y(Alignment::Center);
    if let Some(trailing_el) = trailing {
        header = header.push(trailing_el);
    }
    header.width(Length::Fill).into()
}

/// Consistent section card header: semibold title on the left, optional
/// trailing control on the right.
pub fn card_header<'a, Message: 'a>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    trailing: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let mut header = Row::new()
        .push(
            text(title.into())
                .font(UI_FONT_SEMIBOLD)
                .size(typography::MD)
                .color(parse_hex(tokens.text_primary)),
        )
        .push(container(Space::new()).width(Length::Fill))
        .spacing(spacing::SM)
        .align_y(Alignment::Center);
    if let Some(trailing_el) = trailing {
        header = header.push(trailing_el);
    }
    header.width(Length::Fill).into()
}

/// Full-width flat card pairing a [`card_header`] (or custom header element)
/// above its body with consistent `spacing::MD` rhythm.
pub fn section_card<'a, Message: 'a>(
    mode: ThemeMode,
    header: Element<'a, Message>,
    body: Element<'a, Message>,
) -> Element<'a, Message> {
    surface_panel(mode, column![header, body].spacing(spacing::MD))
        .width(Length::Fill)
        .into()
}

/// Mobile-parity sidebar navigation pill with an active/inactive [`UiIcon`]
/// pair inside [`styles::sidebar_nav_pill_style`].
pub fn sidebar_nav_pill_item<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    icon: UiIcon,
    label: impl Into<Cow<'a, str>>,
    active: bool,
    on_press: Option<Message>,
) -> iced::widget::Button<'a, Message> {
    sidebar_nav_pill_item_with_badge(mode, pack, icon, label, active, on_press, None)
}

/// Mobile-parity sidebar navigation pill with an active/inactive [`UiIcon`]
/// pair and an optional trailing count badge inside the same hit target.
pub fn sidebar_nav_pill_item_with_badge<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    icon: UiIcon,
    label: impl Into<Cow<'a, str>>,
    active: bool,
    on_press: Option<Message>,
    badge: Option<Element<'a, Message>>,
) -> iced::widget::Button<'a, Message> {
    let tokens = tokens_for(mode);
    let icon_ink = if active {
        highlight_ink(mode)
    } else {
        parse_hex(tokens.text_secondary)
    };
    let mut children: Vec<Element<'a, Message>> = vec![
        svg_icon(pack, icon, active, 18.0, icon_ink),
        text(label.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .into(),
        container(Space::new()).width(Length::Fill).into(),
    ];
    if let Some(badge) = badge {
        children.push(badge);
    }
    let item = button(
        Row::with_children(children)
            .spacing(spacing::SMD)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([spacing::SM, spacing::SMD])
    .style(styles::sidebar_nav_pill_style(mode, active));
    match on_press {
        Some(message) => item.on_press(message),
        None => item,
    }
}

/// Generic keyboard keycap badge (`ESC`, `⌘K`…) usable for any `Message` type.
pub fn keycap_label<'a, Message: 'a>(mode: ThemeMode, label: &'static str) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    container(
        text(label)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .height(Length::Fixed(24.0))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .padding([0.0, spacing::SM])
    .style(styles::keycap_style(mode))
    .into()
}

/// Keyboard keycap badge (`ESC`, `⌘K`…): mono caption on a `surface` fill
/// with a `divider_strong` hairline, radius `SMALL`, no shadow.
pub fn keycap(mode: ThemeMode, label: &'static str) -> Element<'static, AppMessage> {
    keycap_label(mode, label)
}

/// Consistent modal header: sentence-case title, `Fill` spacer, `ESC` keycap,
/// and compact ghost [`UiIcon::Close`] button.
pub fn modal_header<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    title: impl Into<Cow<'a, str>>,
    on_close: Message,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let close_btn = button(
        container(svg_icon(
            pack,
            UiIcon::Close,
            false,
            14.0,
            parse_hex(tokens.text_secondary),
        ))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(COMPACT_CLOSE_SIZE)
    .height(COMPACT_CLOSE_SIZE)
    .padding(0)
    .style(styles::ghost_button(mode))
    .on_press(on_close);
    Row::with_children(vec![
        text(title.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::LG)
            .color(parse_hex(tokens.text_display))
            .into(),
        container(Space::new()).width(Length::Fill).into(),
        keycap_label(mode, "ESC"),
        close_btn.into(),
    ])
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

/// Wide selectable card (`width: Fill`, `MD` padding) driven by
/// [`styles::processing_card_button_style`] while Local AI is enriching the
/// capture, or [`styles::card_button_style`] at rest; disabled when `on_press`
/// is `None`.
pub fn card_button_with_processing(
    mode: ThemeMode,
    selected: bool,
    processing: bool,
    content: impl Into<Element<'static, AppMessage>>,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    if processing {
        let btn = button(content)
            .width(Length::Fill)
            .padding(spacing::MD)
            .style(styles::processing_card_button_style(mode, selected));
        match on_press {
            Some(message) => btn.on_press(message).into(),
            None => btn.into(),
        }
    } else {
        let btn = button(content)
            .width(Length::Fill)
            .padding(spacing::MD)
            .style(styles::card_button_style(mode, selected));
        match on_press {
            Some(message) => btn.on_press(message).into(),
            None => btn.into(),
        }
    }
}

/// Wide selectable card (`width: Fill`, `LG` padding) driven by
/// [`styles::card_button_style`]; disabled (inert) when `on_press` is `None`.
pub fn card_button(
    mode: ThemeMode,
    selected: bool,
    content: impl Into<Element<'static, AppMessage>>,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    let btn = button(content)
        .width(Length::Fill)
        .padding(spacing::LG)
        .style(styles::card_button_style(mode, selected));
    match on_press {
        Some(message) => btn.on_press(message).into(),
        None => btn.into(),
    }
}

/// Narrow list row (owned quick-access list) driven by
/// [`styles::list_row_button_style`]; disabled (inert) when `on_press` is
/// `None`.
pub fn list_row_button(
    mode: ThemeMode,
    selected: bool,
    content: impl Into<Element<'static, AppMessage>>,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    let btn = button(content)
        .width(Length::Fill)
        .padding([spacing::SMD, spacing::MD])
        .style(styles::list_row_button_style(mode, selected));
    match on_press {
        Some(message) => btn.on_press(message).into(),
        None => btn.into(),
    }
}

/// Media preview/thumbnail frame: `surface` fill, `divider_strong` hairline,
/// radius `MEDIUM`, no shadow — content sizing stays with the caller.
pub fn media_frame<'a, Message>(
    mode: ThemeMode,
    content: impl Into<Element<'a, Message>>,
) -> iced::widget::Container<'a, Message> {
    container(content).style(styles::media_frame_style(mode))
}

/// Concentric `8px`-radius media frame (`1px` inset padding + rectangular clip)
/// designed to nest cleanly inside `12px` cards without overwriting its border.
pub fn adw_media_frame<'a, Message>(
    mode: ThemeMode,
    content: impl Into<Element<'a, Message>>,
) -> iced::widget::Container<'a, Message> {
    container(content)
        .padding(1.0)
        .clip(true)
        .style(styles::adw_media_frame_style(mode))
}

/// Vertical anchoring strategy for [`modal_overlay`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalAnchor {
    /// Classic centered dialog: the card sits in the middle of the viewport
    /// on both axes and grows symmetrically when its content changes.
    Center,
    /// Spotlight-style dead-middle anchor: the card's **top edge** is pinned
    /// exactly at the viewport mid-line (top scrim `FillPortion(9)`, bottom
    /// scrim `FillPortion(11)` with `Alignment::Start`), so the card expands
    /// strictly downward as content grows and the frame never jumps while
    /// typing.
    SpotlightMiddle,
}

/// Spotlight-style modal overlay: dims the base view with a scrim
/// ([`styles::modal_scrim_style`]) while a [`styles::modal_card_style`] card
/// hosts `dialog_content`, anchored per `anchor`. `opaque()` wraps only the
/// card, so clicking the scrim anywhere outside or below the card —
/// including the full-height backdrop column — dispatches
/// [`AppMessage::CloseOverlay`] (keyboard `Esc` is handled at the app layer).
/// This is the settled-form delegation of [`modal_overlay_animated`] at
/// spring progress `1.0`.
pub fn modal_overlay<'a>(
    mode: ThemeMode,
    base: Element<'a, AppMessage>,
    dialog_content: Element<'a, AppMessage>,
    anchor: ModalAnchor,
    max_width: f32,
    card_padding: Padding,
) -> Element<'a, AppMessage> {
    modal_overlay_animated(
        mode,
        base,
        dialog_content,
        anchor,
        max_width,
        card_padding,
        1.0,
    )
}

/// Spring-progress-aware modal overlay: identical structure to
/// [`modal_overlay`], but the scrim dims proportionally to `progress` via
/// [`styles::modal_scrim_alpha_style`] (clamped, so overshoot above `1.0` or
/// undershoot below `0.0` never yields alpha outside `0.0..=1.0`). At
/// `progress = 1.0` it is visually identical to [`modal_overlay`].
pub fn modal_overlay_animated<'a>(
    mode: ThemeMode,
    base: Element<'a, AppMessage>,
    dialog_content: Element<'a, AppMessage>,
    anchor: ModalAnchor,
    max_width: f32,
    card_padding: Padding,
    progress: f32,
) -> Element<'a, AppMessage> {
    let dialog_card = container(dialog_content)
        .max_width(max_width)
        .width(Length::Fill)
        .padding(card_padding)
        .style(styles::modal_card_style(mode));

    let drop_offset = ((1.0 - progress) * 14.0).max(0.0);
    let scrim = match anchor {
        ModalAnchor::Center => container(opaque(dialog_card))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .padding(Padding {
                top: spacing::LG + drop_offset,
                right: spacing::LG,
                bottom: spacing::LG,
                left: spacing::LG,
            })
            .style(styles::modal_scrim_alpha_style(mode, progress)),
        ModalAnchor::SpotlightMiddle => {
            // Top spacer takes 1/4–1/3 of the viewport height so the
            // Spotlight card sits cleanly in the upper third and expands
            // strictly downward as results grow.
            let bottom_region = container(opaque(dialog_card))
                .width(Length::Fill)
                .height(Length::FillPortion(2))
                .align_x(Alignment::Center)
                .align_y(Alignment::Start)
                .padding(Padding {
                    top: drop_offset,
                    right: spacing::LG,
                    bottom: spacing::LG,
                    left: spacing::LG,
                });
            container(
                column![Space::new().height(Length::FillPortion(1)), bottom_region,]
                    .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .style(styles::modal_scrim_alpha_style(mode, progress))
        }
    };
    let scrim = mouse_area(scrim).on_press(AppMessage::CloseOverlay);
    stack![base, scrim].into()
}

/// Width of the floating sidebar overlay drawer ([`sidebar_overlay_drawer`])
/// — matches the docked sidebar width (`views::SIDEBAR_WIDTH = 260.0`).
pub const SIDEBAR_DRAWER_WIDTH: f32 = 260.0;

/// Spring-progress-aware floating sidebar drawer used by left-edge cursor
/// hover-reveal: NO dark scrim is layered, so the canvas stays bright and
/// fully interactive while the drawer peeks. The drawer is a left-pinned
/// [`styles::overlay_drawer_style`] panel — a clean floating 260px panel with
/// a crisp 1px border — that PHYSICALLY slides in from off-screen left: the
/// outer slot is `container(...).width(Fixed(visible_width)).clip(true)` and
/// the panel rides inside [`pin`] at `x = (visible_width - full_width).min(0)`.
/// `pin` lays its child out with loose constraints over exactly `full_width`
/// of available space (available = slot width − negative offset = full width),
/// so the drawer lays out at its exact fixed 260px on every frame and zero
/// inner text ever reflows or squishes while sliding. `visible_width` is
/// clamped into `0.0..=full_width`, so entrance overshoot never widens the
/// slot past the panel. The `opaque()` drawer blocks clicks landing on itself
/// while every click outside it still reaches the canvas. The shell's hover
/// logic slides the drawer away when the cursor leaves it, so no click-to-hide
/// scrim is needed. At `progress <= 0.0` the drawer is not built at all and
/// the base receives every click.
pub fn sidebar_overlay_drawer<'a>(
    mode: ThemeMode,
    base: Element<'a, AppMessage>,
    drawer_content: Element<'a, AppMessage>,
    progress: f32,
) -> Element<'a, AppMessage> {
    let drawer_width = (SIDEBAR_DRAWER_WIDTH * styles::progress_non_negative(progress))
        .clamp(0.0, SIDEBAR_DRAWER_WIDTH);
    if drawer_width <= 0.5 {
        return stack![base].into();
    }
    let drawer_inner = container(drawer_content)
        .width(Length::Fixed(SIDEBAR_DRAWER_WIDTH))
        .height(Length::Fill)
        .padding(0.0)
        .style(styles::adw_overlay_drawer_style(mode));
    let slide_x = (drawer_width - SIDEBAR_DRAWER_WIDTH).min(0.0);
    let drawer = container(
        pin(opaque(drawer_inner))
            .width(Length::Fixed(drawer_width))
            .height(Length::Fill)
            .x(slide_x),
    )
    .width(Length::Fixed(drawer_width))
    .height(Length::Fill)
    .clip(true);
    let drawer_layer = container(drawer)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Start)
        .align_y(Alignment::Start);
    stack![base, drawer_layer].into()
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
    fn active_nav_item_uses_calm_raised_fill_with_neutral_border() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let active = nav_item_appearance(mode, true)(&theme, ButtonStatus::Active);
            assert_eq!(
                active.background,
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            );
            assert_eq!(active.text_color, parse_hex(tokens.text_primary));
            assert_eq!(active.border.color, parse_hex(tokens.text_muted));
            assert_eq!(active.border.width, 1.0);
            assert_eq!(active.shadow.color, Color::TRANSPARENT);
            assert_ne!(
                active.background,
                Some(Background::Color(parse_hex(tokens.text_primary)))
            );
            assert_ne!(
                active.background,
                Some(Background::Color(parse_hex(tokens.error)))
            );

            let hovered = nav_item_appearance(mode, true)(&theme, ButtonStatus::Hovered);
            assert_eq!(hovered.text_color.a, active.text_color.a * 0.8);

            let inactive = nav_item_appearance(mode, false)(&theme, ButtonStatus::Active);
            assert_eq!(inactive.background, None);
            assert_eq!(inactive.border.width, 0.0);
            let hovered_inactive = nav_item_appearance(mode, false)(&theme, ButtonStatus::Hovered);
            assert_eq!(
                hovered_inactive.background,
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

    #[test]
    fn nav_item_badge_lives_inside_the_button_row() {
        for mode in MODES {
            // Badge inside the same press target as the label (right-aligned
            // row child), not a sibling outside the nav box.
            let badge: Element<'static, AppMessage> =
                text("3").font(MONO_FONT).size(typography::CAPTION).into();
            let _with_badge: iced::widget::Button<'static, AppMessage> =
                sidebar_nav_item_with_badge(
                    mode,
                    "Trash",
                    true,
                    Some(AppMessage::ToggleTheme),
                    Some(badge),
                );
            let _quiet: iced::widget::Button<'static, AppMessage> = sidebar_nav_item_with_badge(
                mode,
                "Trash",
                false,
                Some(AppMessage::ToggleTheme),
                None,
            );
            // Same chrome as the plain nav item: active fill/border come from
            // `nav_item_appearance`, so the badge never changes the box.
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let active = nav_item_appearance(mode, true)(&theme, ButtonStatus::Active);
            assert_eq!(
                active.background,
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            );
            assert_eq!(active.shadow.color, Color::TRANSPARENT);
        }
    }

    #[test]
    fn modal_and_card_primitives_construct_in_both_modes() {
        for mode in MODES {
            let base: Element<'static, AppMessage> = text("shell").into();
            let dialog: Element<'static, AppMessage> = text("dialog").into();
            let content: Element<'static, AppMessage> = text("card").into();
            let content_off: Element<'static, AppMessage> = text("card").into();
            let row_content: Element<'static, AppMessage> = text("row").into();
            let media: Element<'static, AppMessage> = text("media").into();
            let _overlay: Element<'static, AppMessage> = modal_overlay(
                mode,
                base,
                dialog,
                ModalAnchor::Center,
                560.0,
                Padding::from(spacing::LG),
            );
            let _cap: Element<'static, AppMessage> = keycap(mode, "ESC");
            let _card: Element<'static, AppMessage> =
                card_button(mode, true, content, Some(AppMessage::ToggleTheme));
            let _card_off: Element<'static, AppMessage> =
                card_button(mode, false, content_off, None);
            let _row: Element<'static, AppMessage> =
                list_row_button(mode, false, row_content, Some(AppMessage::ToggleTheme));
            let _frame: iced::widget::Container<'static, AppMessage> = media_frame(mode, media);
        }
    }

    #[test]
    fn modal_overlay_supports_both_anchor_variants_in_both_modes() {
        for mode in MODES {
            // Center: classic symmetric dialog (Quick Capture).
            let base_center: Element<'static, AppMessage> = text("shell").into();
            let dialog_center: Element<'static, AppMessage> = text("capture").into();
            let _centered: Element<'static, AppMessage> = modal_overlay(
                mode,
                base_center,
                dialog_center,
                ModalAnchor::Center,
                560.0,
                Padding::from(spacing::LG),
            );
            // SpotlightMiddle: dead-middle frame with a constant Search
            // geometry (580.0 / [SMD, MD]) whether idle or typing.
            let base_idle: Element<'static, AppMessage> = text("shell").into();
            let base_typing: Element<'static, AppMessage> = text("shell").into();
            let dialog_idle: Element<'static, AppMessage> = text("idle bar").into();
            let dialog_typing: Element<'static, AppMessage> = text("results").into();
            let _idle: Element<'static, AppMessage> = modal_overlay(
                mode,
                base_idle,
                dialog_idle,
                ModalAnchor::SpotlightMiddle,
                580.0,
                Padding::from([spacing::SMD, spacing::MD]),
            );
            let _typing: Element<'static, AppMessage> = modal_overlay(
                mode,
                base_typing,
                dialog_typing,
                ModalAnchor::SpotlightMiddle,
                580.0,
                Padding::from([spacing::SMD, spacing::MD]),
            );
            // Variants are distinct and usable as values.
            assert_ne!(ModalAnchor::Center, ModalAnchor::SpotlightMiddle);
            assert_eq!(ModalAnchor::SpotlightMiddle, ModalAnchor::SpotlightMiddle);
        }
    }

    #[test]
    fn keycap_is_token_derived_and_shadowless() {
        for mode in MODES {
            let tokens = tokens_for(mode);
            let theme = crate::ui::theme::theme_for(mode);
            let cap = styles::keycap_style(mode)(&theme);
            assert_eq!(
                cap.background,
                Some(Background::Color(parse_hex(tokens.surface)))
            );
            assert_eq!(cap.border.color, parse_hex(tokens.divider_strong));
            assert_eq!(cap.border.radius, radius::SMALL.into());
            assert_eq!(cap.shadow, no_shadow());
        }
    }

    #[test]
    fn animated_modal_overlay_covers_both_anchors_and_all_progress() {
        for mode in MODES {
            for progress in [0.0, 0.5, 1.0, 1.05, -0.05] {
                let base: Element<'static, AppMessage> = text("shell").into();
                let dialog: Element<'static, AppMessage> = text("dialog").into();
                let _centered: Element<'static, AppMessage> = modal_overlay_animated(
                    mode,
                    base,
                    dialog,
                    ModalAnchor::Center,
                    560.0,
                    Padding::from(spacing::LG),
                    progress,
                );
                let base_mid: Element<'static, AppMessage> = text("shell").into();
                let dialog_mid: Element<'static, AppMessage> = text("results").into();
                let _middle: Element<'static, AppMessage> = modal_overlay_animated(
                    mode,
                    base_mid,
                    dialog_mid,
                    ModalAnchor::SpotlightMiddle,
                    580.0,
                    Padding::from([spacing::SMD, spacing::MD]),
                    progress,
                );
            }
            // The delegating static form still constructs for every caller.
            let base: Element<'static, AppMessage> = text("shell").into();
            let dialog: Element<'static, AppMessage> = text("dialog").into();
            let _settled: Element<'static, AppMessage> = modal_overlay(
                mode,
                base,
                dialog,
                ModalAnchor::Center,
                560.0,
                Padding::from(spacing::LG),
            );
        }
    }

    #[test]
    fn sidebar_overlay_drawer_constructs_for_all_progress_in_both_modes() {
        for mode in MODES {
            for progress in [0.0, 0.5, 1.0, 1.05, -0.05] {
                let base: Element<'static, AppMessage> = text("shell").into();
                let drawer_content: Element<'static, AppMessage> = text("nav").into();
                let _drawer: Element<'static, AppMessage> =
                    sidebar_overlay_drawer(mode, base, drawer_content, progress);
            }
            // Drawer width stays inside valid range even when the spring
            // overshoots: 1.05 * 260 is still a positive layout length, and
            // the scrim-free drawer keeps the canvas bright and interactive.
            assert_eq!(SIDEBAR_DRAWER_WIDTH, 260.0);
            let theme = theme_for(mode);
            let drawer_style = styles::overlay_drawer_style(mode)(&theme);
            assert_eq!(drawer_style.shadow, no_shadow());
            assert_eq!(drawer_style.border.width, 1.0);
        }
    }

    #[test]
    fn headers_section_card_modal_header_and_nav_pills_construct() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            for pack in [IconPack::Classic, IconPack::DotMatrix] {
                let _page: Element<'static, AppMessage> = page_header(mode, "Library", None);
                let _card_h: Element<'static, AppMessage> = card_header(mode, "Models", None);
                let _section: Element<'static, AppMessage> = section_card(
                    mode,
                    card_header(mode, "Appearance", None),
                    text("body").into(),
                );
                let _modal_h: Element<'static, AppMessage> =
                    modal_header(mode, pack, "Quick capture", AppMessage::CloseOverlay);
                let _nav_on: iced::widget::Button<'static, AppMessage> = sidebar_nav_pill_item(
                    mode,
                    pack,
                    UiIcon::ForYou,
                    "For you",
                    true,
                    Some(AppMessage::ToggleTheme),
                );
                let _nav_off: iced::widget::Button<'static, AppMessage> =
                    sidebar_nav_pill_item_with_badge(
                        mode,
                        pack,
                        UiIcon::Delete,
                        "Trash",
                        false,
                        Some(AppMessage::ToggleTheme),
                        Some(text("2").into()),
                    );
            }
        }
    }

    #[test]
    fn filter_rail_scroll_edges_only_fade_overflowing_sides() {
        // No overflow (or a sub-pixel rounding difference): no fades.
        assert_eq!(filter_rail_scroll_edges(320.0, 320.0, 0.0), (false, false));
        assert_eq!(filter_rail_scroll_edges(320.0, 321.0, 0.5), (false, false));
        // Overflowing track at the start / middle / end.
        assert_eq!(filter_rail_scroll_edges(320.0, 640.0, 0.0), (false, true));
        assert_eq!(filter_rail_scroll_edges(320.0, 640.0, 0.5), (true, true));
        assert_eq!(filter_rail_scroll_edges(320.0, 640.0, 1.0), (true, false));
        // Tiny epsilon at either end stays at one fade.
        assert_eq!(filter_rail_scroll_edges(320.0, 640.0, 0.005), (false, true));
        assert_eq!(filter_rail_scroll_edges(320.0, 640.0, 0.995), (true, false));
    }
}
