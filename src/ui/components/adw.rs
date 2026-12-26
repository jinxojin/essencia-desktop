//! GNOME HIG / Libadwaita structural primitive kit rendered natively in
//! Iced 0.14 using Essencia's canonical design tokens.
//!
//! Keeps every screen locked to one consistent geometry:
//! * [`header_bar`] — fixed `52px` top bar with bottom `1px` hairline
//! * [`clamp_scroll`] — full-width scrollable centering a max-width column
//! * [`boxed_list`] — `12px`-radius card with edge-to-edge `1px` dividers
//! * [`preferences_group`] / [`preferences_group_custom`] — group heading outside above card
//! * [`action_row`] / [`action_row_button`] — uniform `[12, 16]` row anatomy
//! * [`switch_row`] — single canonical `40×22` animated pill switch row
//! * [`toggle_group`] / [`segmented_row`] — zero-jump recessed segment picker
//! * [`expander_row`] — inline recessed child rows inside the same boxed list
//! * [`property_row`] — muted caption label over body/mono value
//! * [`status_page`] — clamped empty state with Pica dot-matrix mascot
//! * [`nav_row`] — unified `38px` sidebar & settings-rail navigation row

use std::borrow::Cow;

use iced::widget::scrollable::Direction as ScrollDirection;
use iced::widget::svg::Handle as SvgHandle;
use iced::widget::text::Wrapping;
use iced::widget::{Column, Row, button, column, container, scrollable, svg, text};
use iced::{Alignment, Element, Length, Padding};

use crate::app::{IconPack, ThemeMode};
use crate::ui::components::controls::{
    COMPACT_BUTTON_HEIGHT, animated_toggle_switch, animated_toggle_switch_inert, svg_icon,
};
use crate::ui::components::surfaces::divider_subtle;
use crate::ui::icons::{PicaPose, UiIcon, mascot_bytes};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
pub use crate::ui::theme::styles::RowCorners;
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

/// Maps a row's position inside a `boxed_list` to its concentric [`RowCorners`].
pub fn row_corners(index: usize, len: usize) -> RowCorners {
    if len <= 1 {
        RowCorners::Both
    } else if index == 0 {
        RowCorners::Top
    } else if index + 1 == len {
        RowCorners::Bottom
    } else {
        RowCorners::None
    }
}

/// Fixed height of every workspace, rail, and inspector header bar.
pub const HEADER_BAR_HEIGHT: f32 = 52.0;
/// Vertical padding inside boxed-list rows.
pub const ROW_PAD_Y: f32 = spacing::SMD;
/// Horizontal padding inside boxed-list rows.
pub const ROW_PAD_X: f32 = spacing::MD;
/// Fixed height of unified sidebar and Settings-rail navigation rows.
pub const NAV_ROW_HEIGHT: f32 = 38.0;
/// Maximum width of centered [`status_page`] empty states.
pub const STATUS_MAX_WIDTH: f32 = 420.0;
/// Compact Pica mascot dimensions inside [`status_page`].
pub const STATUS_MASCOT_WIDTH: f32 = 104.0;
pub const STATUS_MASCOT_HEIGHT: f32 = 96.0;

fn header_bar_inner<'a, Message: 'a>(
    mode: ThemeMode,
    title: Cow<'a, str>,
    leading: Option<Element<'a, Message>>,
    trailing: Option<Element<'a, Message>>,
    pad_x: f32,
    style_fn: impl Fn(&iced::Theme) -> container::Style + 'a,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let mut row = Row::new()
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill);
    if let Some(lead) = leading {
        row = row.push(lead);
    }
    row = row.push(
        text(title)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::MD)
            .color(parse_hex(tokens.text_display))
            .width(Length::Fill)
            .wrapping(Wrapping::None)
            .align_y(Alignment::Center),
    );
    if let Some(trail) = trailing {
        row = row.push(trail);
    }
    let bar = container(row)
        .width(Length::Fill)
        .height(Length::Fixed(HEADER_BAR_HEIGHT))
        .padding([0.0, pad_x])
        .align_y(Alignment::Center)
        .clip(true)
        .style(style_fn);
    column![bar, divider_subtle(mode)].spacing(0.0).into()
}

/// Fixed `52px` top header bar styled flat against `background` with a
/// full-width `1px` `divider_subtle` rule underneath.
pub fn header_bar<'a, Message: 'a>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    leading: Option<Element<'a, Message>>,
    trailing: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    header_bar_inner(
        mode,
        title.into(),
        leading,
        trailing,
        spacing::LG,
        styles::header_bar_style(mode),
    )
}

/// Fixed `52px` top header bar styled flat against `sidebar_surface` for
/// tonal split panes (Settings category rail and Detail Inspector).
pub fn pane_header_bar<'a, Message: 'a>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    leading: Option<Element<'a, Message>>,
    trailing: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    header_bar_inner(
        mode,
        title.into(),
        leading,
        trailing,
        spacing::MD,
        styles::adw_pane_header_bar_style(mode),
    )
}

/// Full-width vertical scrollable centering a `max_width`-capped content
/// column with uniform desktop padding (`AdwClamp`).
pub fn clamp_scroll<'a, Message: 'a>(
    mode: ThemeMode,
    max_width: f32,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    scrollable(
        container(container(content).width(Length::Fill).max_width(max_width))
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .padding(Padding {
                top: spacing::LG,
                right: spacing::LG,
                bottom: spacing::XL,
                left: spacing::LG,
            }),
    )
    .direction(ScrollDirection::Vertical(styles::thin_scrollbar()))
    .style(styles::scrollable_style(mode))
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// Libadwaita boxed list: `1px` inner padding (keeps child fills strictly
/// inside the `1px` border), `12px` radius, `1px` `card_border`, with
/// full-width `divider_subtle` interleaved strictly between consecutive rows.
pub fn boxed_list<'a, Message: 'a>(
    mode: ThemeMode,
    rows: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut items: Vec<Element<'a, Message>> = Vec::with_capacity(rows.len().saturating_mul(2));
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            items.push(divider_subtle(mode).into());
        }
        items.push(row);
    }
    container(
        Column::with_children(items)
            .spacing(0.0)
            .width(Length::Fill),
    )
    .padding(1.0)
    .width(Length::Fill)
    .clip(true)
    .style(styles::boxed_list_style(mode))
    .into()
}

fn group_header<'a, Message: 'a>(
    mode: ThemeMode,
    title: Cow<'a, str>,
    description: Option<Cow<'a, str>>,
    header_trailing: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let mut top = Row::new()
        .push(
            text(title)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
        )
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill);
    if let Some(trail) = header_trailing {
        top = top.push(trail);
    }
    let mut col = column![top].spacing(spacing::XS).width(Length::Fill);
    if let Some(desc) = description {
        col = col.push(
            text(desc)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    }
    container(col)
        .padding([0.0, spacing::XS])
        .width(Length::Fill)
        .into()
}

/// Group title (+ optional description and trailing control) placed outside
/// above a [`boxed_list`].
pub fn preferences_group<'a, Message: 'a>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    description: Option<Cow<'a, str>>,
    header_trailing: Option<Element<'a, Message>>,
    rows: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    column![
        group_header(mode, title.into(), description, header_trailing),
        boxed_list(mode, rows),
    ]
    .spacing(spacing::SM)
    .width(Length::Fill)
    .into()
}

/// Same outside-above group header as [`preferences_group`], paired with a
/// single padded `boxed_list_style` card for non-row bodies (About hero, QR
/// card, stats grid, inline forms).
pub fn preferences_group_custom<'a, Message: 'a>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    description: Option<Cow<'a, str>>,
    header_trailing: Option<Element<'a, Message>>,
    body: Element<'a, Message>,
) -> Element<'a, Message> {
    let card = container(body)
        .padding(spacing::MD)
        .width(Length::Fill)
        .style(styles::boxed_list_style(mode));
    column![
        group_header(mode, title.into(), description, header_trailing),
        card,
    ]
    .spacing(spacing::SM)
    .width(Length::Fill)
    .into()
}

/// Uniform `[12, 16]` boxed-list row anatomy: optional prefix, title +
/// optional subtitle (`Fill`), optional suffix.
pub fn action_row<'a, Message: 'a>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    subtitle: Option<Cow<'a, str>>,
    prefix: Option<Element<'a, Message>>,
    suffix: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let mut text_col = column![
        text(title.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
    ]
    .spacing(2.0)
    .width(Length::Fill);
    if let Some(sub) = subtitle {
        text_col = text_col.push(
            text(sub)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    }
    let mut row = Row::new()
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .width(Length::Fill);
    if let Some(pref) = prefix {
        row = row.push(pref);
    }
    row = row.push(text_col);
    if let Some(suff) = suffix {
        row = row.push(suff);
    }
    container(row)
        .padding([ROW_PAD_Y, ROW_PAD_X])
        .width(Length::Fill)
        .into()
}

/// Full-row clickable `AdwActionRow` using [`styles::adw_row_button_style_with_corners`].
#[allow(clippy::too_many_arguments)]
pub fn action_row_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    subtitle: Option<Cow<'a, str>>,
    prefix: Option<Element<'a, Message>>,
    suffix: Option<Element<'a, Message>>,
    selected: bool,
    corners: RowCorners,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    button(action_row(mode, title, subtitle, prefix, suffix))
        .padding(0.0)
        .width(Length::Fill)
        .style(styles::adw_row_button_style_with_corners(
            mode, selected, corners,
        ))
        .on_press_maybe(on_press)
        .into()
}

/// Canonical `40×22` animated pill switch row (`enabled = false` renders the
/// inert switch and dims title/subtitle at 0.5 alpha).
pub fn switch_row<'a, Message: Clone + 'static>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    subtitle: Option<Cow<'a, str>>,
    is_on: bool,
    progress: Option<f32>,
    enabled: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let p = progress.unwrap_or(if is_on { 1.0 } else { 0.0 });
    let switch: Element<'a, Message> = if enabled {
        animated_toggle_switch(mode, is_on, p, on_toggle)
    } else {
        animated_toggle_switch_inert(mode, is_on, p)
    };
    let title_color = if enabled {
        parse_hex(tokens.text_primary)
    } else {
        styles::with_alpha(parse_hex(tokens.text_primary), 0.5)
    };
    let sub_color = if enabled {
        parse_hex(tokens.text_secondary)
    } else {
        styles::with_alpha(parse_hex(tokens.text_secondary), 0.5)
    };
    let mut text_col = column![
        text(title.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(title_color)
            .width(Length::Fill)
    ]
    .spacing(2.0)
    .width(Length::Fill);
    if let Some(sub) = subtitle {
        text_col = text_col.push(
            text(sub)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(sub_color)
                .width(Length::Fill),
        );
    }
    container(
        Row::with_children(vec![text_col.into(), switch])
            .spacing(spacing::MD)
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .padding([ROW_PAD_Y, ROW_PAD_X])
    .width(Length::Fill)
    .into()
}

/// Recessed `AdwToggleGroup` segment selector where active and inactive items
/// share identical padding and fixed height so toggling never shifts width.
pub fn toggle_group<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    options: Vec<(&'static str, bool, Option<Message>)>,
) -> Element<'a, Message> {
    let items: Vec<Element<'a, Message>> = options
        .into_iter()
        .map(|(label, selected, on_press)| {
            button(
                container(
                    text(label)
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::SMALL)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                )
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(COMPACT_BUTTON_HEIGHT))
            .padding([0.0, spacing::SMD])
            .style(styles::adw_toggle_group_item_style(mode, selected))
            .on_press_maybe(on_press)
            .into()
        })
        .collect();
    container(
        Row::with_children(items)
            .spacing(2.0)
            .align_y(Alignment::Center),
    )
    .padding(2.0)
    .style(styles::adw_toggle_group_track_style(mode))
    .into()
}

/// Convenience wrapper pairing [`action_row`] with a trailing [`toggle_group`].
pub fn segmented_row<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    subtitle: Option<Cow<'a, str>>,
    options: Vec<(&'static str, bool, Option<Message>)>,
) -> Element<'a, Message> {
    action_row(
        mode,
        title,
        subtitle,
        None,
        Some(toggle_group(mode, options)),
    )
}

/// `AdwExpanderRow`: clickable header row with optional mono meta + pack-aware
/// chevron; when `expanded`, reveals recessed `nested_rows` separated by
/// edge-to-edge `divider_subtle` rules inside the same boxed list.
#[allow(clippy::too_many_arguments)]
pub fn expander_row<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    title: impl Into<Cow<'a, str>>,
    subtitle: Option<Cow<'a, str>>,
    trailing_meta: Option<Cow<'a, str>>,
    expanded: bool,
    corners: RowCorners,
    on_toggle: Message,
    nested_rows: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let mut suffix_items: Vec<Element<'a, Message>> = Vec::new();
    if let Some(meta) = trailing_meta {
        suffix_items.push(
            text(meta)
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .align_y(Alignment::Center)
                .into(),
        );
    }
    suffix_items.push(svg_icon(
        pack,
        if expanded {
            UiIcon::ChevronDown
        } else {
            UiIcon::ChevronRight
        },
        false,
        16.0,
        parse_hex(tokens.text_muted),
    ));
    let suffix = Row::with_children(suffix_items)
        .spacing(spacing::SM)
        .align_y(Alignment::Center);
    let is_expanded = expanded && !nested_rows.is_empty();
    let header_corners = if is_expanded {
        match corners {
            RowCorners::Top | RowCorners::Both => RowCorners::Top,
            RowCorners::Bottom | RowCorners::None => RowCorners::None,
        }
    } else {
        corners
    };
    let header = action_row_button(
        mode,
        title,
        subtitle,
        None,
        Some(suffix.into()),
        false,
        header_corners,
        Some(on_toggle),
    );
    if !is_expanded {
        return header;
    }
    let bottom_corners = match corners {
        RowCorners::Bottom | RowCorners::Both => RowCorners::Bottom,
        RowCorners::Top | RowCorners::None => RowCorners::None,
    };
    let mut child_items: Vec<Element<'a, Message>> =
        Vec::with_capacity(nested_rows.len().saturating_mul(2));
    for (idx, row) in nested_rows.into_iter().enumerate() {
        if idx > 0 {
            child_items.push(divider_subtle(mode).into());
        }
        child_items.push(row);
    }
    let nested = container(
        Column::with_children(child_items)
            .spacing(0.0)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .style(styles::adw_expander_nested_style_with_corners(
        mode,
        bottom_corners,
    ));
    column![header, divider_subtle(mode), nested]
        .spacing(0.0)
        .width(Length::Fill)
        .into()
}

fn property_row_inner<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: Cow<'a, str>,
    value: Cow<'a, str>,
    mono: bool,
    suffix: Option<Element<'a, Message>>,
) -> iced::widget::Container<'a, Message> {
    let tokens = tokens_for(mode);
    let value_widget = if mono {
        text(value)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_primary))
            .wrapping(Wrapping::Glyph)
            .width(Length::Fill)
    } else {
        text(value)
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
    };
    let text_col = column![
        text(label)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill),
        value_widget,
    ]
    .spacing(2.0)
    .width(Length::Fill);
    let mut row = Row::new()
        .push(text_col)
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill);
    if let Some(suff) = suffix {
        row = row.push(suff);
    }
    container(row)
        .padding([ROW_PAD_Y, ROW_PAD_X])
        .width(Length::Fill)
}

/// Clickable Libadwaita `.property` row with concentric [`RowCorners`].
pub fn property_row_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    value: impl Into<Cow<'a, str>>,
    mono: bool,
    suffix: Option<Element<'a, Message>>,
    corners: RowCorners,
    on_press: Message,
) -> Element<'a, Message> {
    button(property_row_inner(
        mode,
        label.into(),
        value.into(),
        mono,
        suffix,
    ))
    .padding(0.0)
    .width(Length::Fill)
    .style(styles::adw_row_button_style_with_corners(
        mode, false, corners,
    ))
    .on_press(on_press)
    .into()
}

/// Libadwaita `.property` row: muted caption label above body or mono value,
/// optional trailing suffix control, clickable when `on_press` is `Some`.
pub fn property_row<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    value: impl Into<Cow<'a, str>>,
    mono: bool,
    suffix: Option<Element<'a, Message>>,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let inner = property_row_inner(mode, label.into(), value.into(), mono, suffix);
    if let Some(msg) = on_press {
        button(inner)
            .padding(0.0)
            .width(Length::Fill)
            .style(styles::adw_row_button_style_with_corners(
                mode,
                false,
                RowCorners::None,
            ))
            .on_press(msg)
            .into()
    } else {
        inner.into()
    }
}

/// Clamped empty state (`STATUS_MAX_WIDTH = 420px`) with Pica mascot,
/// `typography::MD` display title, centered description, and optional CTA.
pub fn status_page<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pose: PicaPose,
    mascot_frame: u8,
    title: impl Into<Cow<'a, str>>,
    description: impl Into<Cow<'a, str>>,
    primary_action: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let bytes = mascot_bytes(pose, mascot_frame, mode == ThemeMode::Light);
    let mascot = container(
        svg(SvgHandle::from_memory(bytes))
            .width(STATUS_MASCOT_WIDTH)
            .height(STATUS_MASCOT_HEIGHT),
    )
    .width(STATUS_MASCOT_WIDTH)
    .height(STATUS_MASCOT_HEIGHT)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .style(styles::mascot_container_style(mode));
    let mut stack = column![
        mascot,
        text(title.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::MD)
            .color(parse_hex(tokens.text_display))
            .align_x(Alignment::Center),
        text(description.into())
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .align_x(Alignment::Center),
    ]
    .spacing(spacing::SM)
    .align_x(Alignment::Center)
    .max_width(STATUS_MAX_WIDTH);
    if let Some(cta) = primary_action {
        stack = stack.push(container(cta).padding(Padding::ZERO.top(spacing::SM)));
    }
    container(stack)
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .padding([spacing::XL, spacing::MD])
        .into()
}

/// Unified `38px` navigation row shared by the main sidebar and Settings
/// category rail (`ADW_NAV_RADIUS = 8px`).
pub fn nav_row<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    icon: UiIcon,
    label: impl Into<Cow<'a, str>>,
    active: bool,
    badge: Option<Element<'a, Message>>,
    on_press: Option<Message>,
) -> iced::widget::Button<'a, Message> {
    let tokens = tokens_for(mode);
    let ink = if active {
        parse_hex(tokens.text_display)
    } else {
        parse_hex(tokens.text_secondary)
    };
    let label_font = if active { UI_FONT_SEMIBOLD } else { UI_FONT };
    let mut row = Row::new()
        .push(svg_icon(pack, icon, active, 17.0, ink))
        .push(
            text(label.into())
                .font(label_font)
                .size(typography::BODY)
                .width(Length::Fill)
                .align_y(Alignment::Center),
        )
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .height(Length::Fill);
    if let Some(badge_el) = badge {
        row = row.push(badge_el);
    }
    button(row)
        .width(Length::Fill)
        .height(Length::Fixed(NAV_ROW_HEIGHT))
        .padding([0.0, spacing::SMD])
        .style(styles::adw_nav_row_style(mode, active))
        .on_press_maybe(on_press)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adw_primitives_construct_in_all_modes() {
        assert_eq!(row_corners(0, 1), RowCorners::Both);
        assert_eq!(row_corners(0, 3), RowCorners::Top);
        assert_eq!(row_corners(1, 3), RowCorners::None);
        assert_eq!(row_corners(2, 3), RowCorners::Bottom);
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            for pack in [IconPack::Classic, IconPack::DotMatrix] {
                let _ = header_bar(mode, "Title", None::<Element<'_, ()>>, None);
                let _ = pane_header_bar(mode, "Pane", None::<Element<'_, ()>>, None);
                let _: Element<'_, ()> = clamp_scroll(mode, 660.0, text("body"));
                let _ = preferences_group(
                    mode,
                    "Group",
                    Some("Description".into()),
                    None,
                    vec![
                        action_row(mode, "Action", Some("Sub".into()), None, None),
                        action_row_button(
                            mode,
                            "Click",
                            None,
                            None,
                            None,
                            true,
                            RowCorners::Top,
                            Some(()),
                        ),
                        switch_row(mode, "Switch", Some("On".into()), true, None, true, |_| ()),
                        switch_row(mode, "Inert", None, false, Some(0.0), false, |_| ()),
                        segmented_row(
                            mode,
                            "Mode",
                            None,
                            vec![("One", true, None), ("Two", false, Some(()))],
                        ),
                        expander_row(
                            mode,
                            pack,
                            "Expand",
                            Some("Nested".into()),
                            Some("2 items".into()),
                            true,
                            RowCorners::Bottom,
                            (),
                            vec![property_row_button(
                                mode,
                                "Key",
                                "value",
                                true,
                                None,
                                RowCorners::Bottom,
                                (),
                            )],
                        ),
                    ],
                );
                let _: Element<'_, ()> =
                    preferences_group_custom(mode, "Custom", None, None, text("content").into());
                let _ =
                    status_page::<()>(mode, PicaPose::Library, 0, "Empty", "Nothing here", None);
                let _ = nav_row(mode, pack, UiIcon::ForYou, "For you", true, None, Some(()));
                let _ = nav_row(
                    mode,
                    pack,
                    UiIcon::Delete,
                    "Trash",
                    false,
                    Some(text("2").into()),
                    Some(()),
                );
            }
        }
    }
}
