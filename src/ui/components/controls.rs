//! Interactive controls: buttons, icon buttons with tooltips, chips,
//! toggle switches, and labeled inputs.
//!
//! All styling flows through [`crate::ui::theme::styles`] — no hex literals,
//! no shadows. Primary/selected/active controls invert to monochrome; the
//! red `error` token appears only on destructive controls.

use crate::app::{AppMessage, IconPack, SidebarMode, ThemeMode};
use crate::ui::icons::{UiIcon, icon_bytes};
use crate::ui::theme::fonts::{MONO_FONT, MONO_FONT_MEDIUM, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::styles::{self, chip_style, input_style, selected_chip_style};
use crate::ui::theme::{motion, parse_hex, radius, spacing, tokens_for, typography};

use super::surfaces::keycap;

use iced::widget::button::Status as ButtonStatus;
use iced::widget::toggler::Status as TogglerStatus;
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Row, Space, button, column, container, mouse_area, row, stack, text, text_input,
    toggler, tooltip,
};
use iced::widget::{svg, svg::Handle as SvgHandle};
use iced::{Alignment, Background, Color, Element, Length, Padding, Theme};

use std::borrow::Cow;

/// Which of the five token button roles a control uses.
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
    /// Essential Yellow execution fill: label `essential_yellow_ink`.
    Execute,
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
            Self::Execute => styles::execute_button(mode)(theme, status),
        }
    }
}

/// Fixed square footprint for [`icon_button`] — 32x32, glyph centered.
pub const ICON_BUTTON_SIZE: f32 = 32.0;

/// Canonical height of standard action and icon-label buttons.
pub const ACTION_BUTTON_HEIGHT: f32 = 36.0;

/// Canonical height of compact header/toolbar buttons, chips, and segmented items.
pub const COMPACT_BUTTON_HEIGHT: f32 = 28.0;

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
        container(
            text(label)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(ACTION_BUTTON_HEIGHT))
    .padding([0.0, spacing::MD])
    .style(variant.style_fn(mode));
    match on_press {
        Some(message) => button.on_press(message),
        None => button,
    }
}

/// Full-width variant of [`action_button`] whose label centers horizontally
/// and vertically across the stretched width (e.g. `FillPortion` buttons).
pub fn action_button_fill<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    variant: ButtonVariant,
    label: impl Into<Cow<'a, str>>,
    on_press: Option<Message>,
) -> iced::widget::Button<'a, Message> {
    let label: Cow<'a, str> = label.into();
    let button = iced::widget::button(
        container(
            text(label)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(ACTION_BUTTON_HEIGHT))
    .padding([0.0, spacing::MD])
    .style(variant.style_fn(mode));
    match on_press {
        Some(message) => button.on_press(message),
        None => button,
    }
}

/// Compact `28px` action button matching `chip` and `toggle_group` heights.
pub fn compact_action_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    variant: ButtonVariant,
    label: impl Into<Cow<'a, str>>,
    on_press: Option<Message>,
) -> iced::widget::Button<'a, Message> {
    let label: Cow<'a, str> = label.into();
    let button = iced::widget::button(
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
    .style(variant.style_fn(mode));
    match on_press {
        Some(message) => button.on_press(message),
        None => button,
    }
}

/// Renders an embedded icon from [`crate::ui::icons`] tinted to `color`.
pub fn svg_icon<'a, Message: 'a>(
    pack: IconPack,
    icon: UiIcon,
    selected: bool,
    size: f32,
    color: Color,
) -> Element<'a, Message> {
    svg(SvgHandle::from_memory(icon_bytes(pack, icon, selected)))
        .width(size)
        .height(size)
        .style(styles::svg_icon_style(color))
        .into()
}

/// Resolves the resting icon ink matching a [`ButtonVariant`]'s label color.
pub(crate) fn variant_icon_ink(mode: ThemeMode, variant: ButtonVariant) -> Color {
    let tokens = tokens_for(mode);
    match variant {
        ButtonVariant::Primary => parse_hex(tokens.background),
        ButtonVariant::Execute => parse_hex(tokens.essential_yellow_ink),
        ButtonVariant::Destructive => parse_hex(tokens.accent_ink),
        ButtonVariant::Secondary | ButtonVariant::Ghost => parse_hex(tokens.text_primary),
    }
}

/// A compact square button hosting a pack-aware [`UiIcon`] SVG. `Secondary`
/// and `Ghost` variants shift the icon ink on hover via
/// [`styles::svg_icon_style_interactive`]; `on_press: None` disables the
/// button and halves the icon alpha.
pub fn svg_icon_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    icon: UiIcon,
    selected: bool,
    size: f32,
    variant: ButtonVariant,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let disabled = on_press.is_none();
    let alpha = if disabled { 0.5 } else { 1.0 };
    let scale = |c: Color| Color {
        a: c.a * alpha,
        ..c
    };
    let icon_el: Element<'a, Message> = match variant {
        ButtonVariant::Secondary | ButtonVariant::Ghost => {
            let idle = scale(parse_hex(if selected {
                tokens.text_primary
            } else {
                tokens.text_secondary
            }));
            let hover = scale(parse_hex(tokens.text_primary));
            svg(SvgHandle::from_memory(icon_bytes(pack, icon, selected)))
                .width(size)
                .height(size)
                .style(styles::svg_icon_style_interactive(idle, hover))
                .into()
        }
        _ => svg_icon(
            pack,
            icon,
            selected,
            size,
            scale(variant_icon_ink(mode, variant)),
        ),
    };
    let box_size = (size + 12.0).max(ICON_BUTTON_SIZE);
    let btn = iced::widget::button(
        container(icon_el)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(box_size)
    .height(box_size)
    .padding(0)
    .style(variant.style_fn(mode));
    match on_press {
        Some(message) => btn.on_press(message).into(),
        None => btn.into(),
    }
}

/// A token-styled button pairing a leading pack-aware [`UiIcon`] SVG with a
/// centered label; `on_press: None` renders it disabled at half alpha.
pub fn icon_label_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    icon: UiIcon,
    label: impl Into<Cow<'a, str>>,
    variant: ButtonVariant,
    on_press: Option<Message>,
) -> iced::widget::Button<'a, Message> {
    let base_ink = variant_icon_ink(mode, variant);
    let ink = if on_press.is_none() {
        Color {
            a: base_ink.a * 0.5,
            ..base_ink
        }
    } else {
        base_ink
    };
    let content = row![
        svg_icon(pack, icon, false, 16.0, ink),
        text(label.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);
    let btn = iced::widget::button(
        container(content)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .height(Length::Fixed(ACTION_BUTTON_HEIGHT))
    .padding([0.0, spacing::MD])
    .style(variant.style_fn(mode));
    match on_press {
        Some(message) => btn.on_press(message),
        None => btn,
    }
}

/// A two-segment split action button: `[icon, label]` on the left, a 1px
/// vertical divider, and a `UiIcon::ChevronDown` menu trigger on the right,
/// all wrapped in one crisp `radius::SMALL` frame with zero double-borders or
/// shadows.
#[allow(clippy::too_many_arguments)]
pub fn split_action_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    icon: UiIcon,
    label: impl Into<Cow<'a, str>>,
    variant: ButtonVariant,
    menu_open: bool,
    on_primary: Option<Message>,
    on_toggle_menu: Option<Message>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let base_ink = variant_icon_ink(mode, variant);
    let primary_ink = if on_primary.is_none() {
        Color {
            a: base_ink.a * 0.5,
            ..base_ink
        }
    } else {
        base_ink
    };
    let chevron_ink = if on_toggle_menu.is_none() {
        Color {
            a: base_ink.a * 0.5,
            ..base_ink
        }
    } else {
        base_ink
    };
    let (frame_fill, frame_border, divider_color) = match variant {
        ButtonVariant::Execute => {
            let fill = parse_hex(tokens.essential_yellow);
            let ink = parse_hex(tokens.essential_yellow_ink);
            (Some(fill), fill, Color { a: 0.25, ..ink })
        }
        ButtonVariant::Primary => {
            let fill = parse_hex(tokens.text_primary);
            let ink = parse_hex(tokens.background);
            (Some(fill), fill, Color { a: 0.25, ..ink })
        }
        ButtonVariant::Destructive => {
            let fill = parse_hex(tokens.error);
            let ink = parse_hex(tokens.accent_ink);
            (Some(fill), fill, Color { a: 0.25, ..ink })
        }
        ButtonVariant::Secondary => {
            let border = if menu_open {
                parse_hex(tokens.text_primary)
            } else {
                parse_hex(tokens.divider_strong)
            };
            (None, border, parse_hex(tokens.divider_strong))
        }
        ButtonVariant::Ghost => (None, Color::TRANSPARENT, parse_hex(tokens.divider_subtle)),
    };
    let inner_height = (ACTION_BUTTON_HEIGHT - 2.0).max(0.0);
    let base_style = variant.style_fn(mode);
    let primary_content = row![
        svg_icon(pack, icon, false, 16.0, primary_ink),
        text(label.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);
    let primary_btn = iced::widget::button(
        container(primary_content)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .height(Length::Fixed(inner_height))
    .padding([0.0, spacing::MD])
    .style(styles::split_button_segment_style(base_style, true));
    let primary_btn = match on_primary {
        Some(message) => primary_btn.on_press(message),
        None => primary_btn,
    };

    let divider = container(Space::new().width(1.0).height(Length::Fill))
        .width(Length::Fixed(1.0))
        .height(Length::Fixed(inner_height))
        .style(styles::split_button_divider_style(divider_color));

    let chevron_btn = iced::widget::button(
        container(svg_icon(
            pack,
            UiIcon::ChevronDown,
            menu_open,
            14.0,
            chevron_ink,
        ))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fixed(28.0))
    .height(Length::Fixed(inner_height))
    .padding(0)
    .style(styles::split_button_segment_style(base_style, false));
    let chevron_btn = match on_toggle_menu {
        Some(message) => chevron_btn.on_press(message),
        None => chevron_btn,
    };

    container(row![primary_btn, divider, chevron_btn].align_y(Alignment::Center))
        .height(Length::Fixed(ACTION_BUTTON_HEIGHT))
        .padding(1)
        .style(styles::split_button_frame_style(frame_fill, frame_border))
        .into()
}

/// Full-width variant of [`icon_label_button`] whose icon + label row centers
/// horizontally and vertically across the stretched width (e.g. sidebar
/// `Quick capture` or fixed-width modal jobs).
pub fn icon_label_button_fill<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    icon: UiIcon,
    label: impl Into<Cow<'a, str>>,
    variant: ButtonVariant,
    on_press: Option<Message>,
) -> iced::widget::Button<'a, Message> {
    let base_ink = variant_icon_ink(mode, variant);
    let ink = if on_press.is_none() {
        Color {
            a: base_ink.a * 0.5,
            ..base_ink
        }
    } else {
        base_ink
    };
    let content = row![
        svg_icon(pack, icon, false, 16.0, ink),
        text(label.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);
    let btn = iced::widget::button(
        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(ACTION_BUTTON_HEIGHT))
    .padding([0.0, spacing::MD])
    .style(variant.style_fn(mode));
    match on_press {
        Some(message) => btn.on_press(message),
        None => btn,
    }
}

/// Inner `surface_inset` rounded-12px model selector box matching Mobile
/// Settings: bold title, mono caption subtitle, optional pill badge, and a
/// trailing `UiIcon::ChevronRight`. `on_press: None` renders it inert.
pub fn model_selector_box<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    title: impl Into<Cow<'a, str>>,
    subtitle: impl Into<Cow<'a, str>>,
    badge: Option<&'a str>,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let labels = column![
        text(title.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_primary)),
        text(subtitle.into())
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_secondary)),
    ]
    .spacing(2.0)
    .width(Length::Fill);

    let mut content = Row::new()
        .push(labels)
        .spacing(spacing::SM)
        .align_y(Alignment::Center);
    if let Some(badge_label) = badge {
        content = content.push(chip(mode, badge_label, false));
    }
    content = content.push(svg_icon(
        pack,
        UiIcon::ChevronRight,
        false,
        16.0,
        parse_hex(tokens.text_muted),
    ));

    let btn = button(content)
        .width(Length::Fill)
        .padding([spacing::SM, spacing::SMD])
        .style(styles::model_selector_box_style(mode));
    match on_press {
        Some(message) => btn.on_press(message).into(),
        None => btn.into(),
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
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center);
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
            .size(typography::SMALL)
            .align_y(Alignment::Center),
    )
    .padding([spacing::XS, spacing::SM])
    .style(styles::adw_tooltip_style(mode));
    tooltip(button, tip, Position::Bottom).into()
}

/// Attach the standard bottom hover tooltip to an already-built button —
/// the accessibility-label escape hatch for icon-only or media-only controls
/// [`icon_button`] does not cover (e.g. the inspector's image-preview
/// lightbox trigger). Same tip chrome as [`icon_button`]: `SMALL` semibold
/// text on the raised surface panel.
pub fn button_with_tooltip<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    button: Element<'a, Message>,
    tooltip_label: &'a str,
) -> Element<'a, Message> {
    let tip = container(
        text(tooltip_label)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .align_y(Alignment::Center),
    )
    .padding([spacing::XS, spacing::SM])
    .style(styles::adw_tooltip_style(mode));
    tooltip(button, tip, Position::Bottom).into()
}

/// The container style for a chip pill; `selected` inverts to monochrome.
pub fn chip_appearance(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let base = chip_style(mode);
    let selected_style = selected_chip_style(mode);
    move |theme| {
        if selected {
            selected_style(theme)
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
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .height(Length::Fixed(COMPACT_BUTTON_HEIGHT))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .padding([0.0, spacing::SMD])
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
        .size(ANIMATED_TOGGLE_TRACK_HEIGHT)
        .on_toggle(on_toggle)
        .style(toggle_appearance(mode))
}

/// Unlabeled pill switch sharing exact `40.0 × 22.0` dimensions, knob size,
/// padding, and colors with [`animated_toggle_switch`] and
/// [`animated_toggle_switch_inert`].
pub fn pill_toggle_switch<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    is_on: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    animated_toggle_switch(mode, is_on, if is_on { 1.0 } else { 0.0 }, on_toggle)
}

/// Square footprint of the [`expand_collapse_button`] disclosure target: the
/// desktop equivalent of Mobile's 48dp chevron box, tightened to the icon
/// metric this shell uses elsewhere.
pub const EXPAND_COLLAPSE_SIZE: f32 = 32.0;

/// Pack-aware disclosure chevron for collapsible cards: `ChevronDown` when
/// `expanded` is true, `ChevronRight` when collapsed.
pub fn expand_collapse_glyph_pack<'a, Message: 'a>(
    mode: ThemeMode,
    pack: IconPack,
    expanded: bool,
) -> Element<'a, Message> {
    let ink = parse_hex(tokens_for(mode).text_secondary);
    let icon = if expanded {
        UiIcon::ChevronDown
    } else {
        UiIcon::ChevronRight
    };
    container(svg_icon(pack, icon, false, 16.0, ink))
        .width(EXPAND_COLLAPSE_SIZE)
        .height(EXPAND_COLLAPSE_SIZE)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

/// Disclosure chevron for collapsible cards (`IconPack::Classic` default
/// wrapper around [`expand_collapse_glyph_pack`]).
pub fn expand_collapse_glyph<'a, Message: 'a>(
    mode: ThemeMode,
    expanded: bool,
) -> Element<'a, Message> {
    expand_collapse_glyph_pack(mode, IconPack::Classic, expanded)
}

/// Pack-aware ghost disclosure button for a collapsible card header, with the
/// standard bottom tooltip naming the action.
pub fn expand_collapse_button_pack<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    expanded: bool,
    tooltip_label: &'a str,
    on_press: Message,
) -> Element<'a, Message> {
    let button = button(
        container(expand_collapse_glyph_pack(mode, pack, expanded))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(EXPAND_COLLAPSE_SIZE)
    .height(EXPAND_COLLAPSE_SIZE)
    .padding(0)
    .style(styles::ghost_button(mode))
    .on_press(on_press);
    button_with_tooltip(mode, button.into(), tooltip_label)
}

/// Ghost disclosure button for a collapsible card header (`IconPack::Classic`
/// default wrapper around [`expand_collapse_button_pack`]).
pub fn expand_collapse_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    expanded: bool,
    tooltip_label: &'a str,
    on_press: Message,
) -> Element<'a, Message> {
    expand_collapse_button_pack(mode, IconPack::Classic, expanded, tooltip_label, on_press)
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

/// Optional widget knobs accepted by [`labeled_input_advanced`]. Every field
/// defaults to exactly what [`labeled_input`] renders, so existing callers
/// keep an identical widget tree.
pub struct InputExtras<'a, Message> {
    /// Helper/error copy rendered under the field.
    pub hint: Option<InputHint<'a>>,
    /// `true` switches the field to the Geist Mono family for identifiers or
    /// codes.
    pub mono: bool,
    /// `true` renders the field masked (secret input, e.g. an API key);
    /// `false` keeps the plain visible text field.
    pub password: bool,
    /// Stable [`iced::widget::Id`] — Iced keys focus and caret state by Id, so
    /// `operation::focus` can target the field across overlay rebuilds.
    pub id: Option<iced::widget::Id>,
    /// Message fired when Enter is pressed inside the field.
    pub on_submit: Option<Message>,
}

impl<'a, Message> InputExtras<'a, Message> {
    /// Exactly what the plain [`labeled_input`] form renders: no hint, UI
    /// font, no Id, no Enter-submit.
    pub fn plain() -> Self {
        Self {
            hint: None,
            mono: false,
            password: false,
            id: None,
            on_submit: None,
        }
    }

    /// The [`labeled_input`] surface (hint + mono knobs), no Id/submit.
    pub fn text(hint: Option<InputHint<'a>>, mono: bool) -> Self {
        Self {
            hint,
            mono,
            password: false,
            id: None,
            on_submit: None,
        }
    }
}

/// A labeled text input: label above, field in the middle, an optional
/// helper/error line below.
///
/// `mono` switches the field to the Geist Mono family for identifiers or
/// codes; the focus ring uses the `focus_ring` token via [`input_style`].
/// This is the plain, fully backward-compatible form — for stable widget Ids
/// or Enter-to-submit behavior use [`labeled_input_advanced`].
pub fn labeled_input<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    placeholder: impl Into<Cow<'a, str>>,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
    hint: Option<InputHint<'a>>,
    mono: bool,
) -> Element<'a, Message> {
    labeled_input_advanced(
        mode,
        label,
        placeholder,
        value,
        on_input,
        InputExtras::text(hint, mono),
    )
}

/// The full-control form of [`labeled_input`]: identical visuals plus the
/// optional [`InputExtras`] widget hooks (`id` for stable focus targets,
/// `on_submit` for Enter-to-submit, `password` for a masked secret field).
/// With [`InputExtras::plain`] extras it reproduces [`labeled_input`] exactly,
/// so every existing caller keeps the same widget tree.
pub fn labeled_input_advanced<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    placeholder: impl Into<Cow<'a, str>>,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
    extras: InputExtras<'a, Message>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let InputExtras {
        hint,
        mono,
        password,
        id,
        on_submit,
    } = extras;
    let placeholder: Cow<'a, str> = placeholder.into();
    let mut field = text_input(placeholder.as_ref(), value)
        .on_input(on_input)
        .font(if mono { MONO_FONT_MEDIUM } else { UI_FONT })
        .size(typography::BODY)
        .padding(spacing::SMD)
        .style(input_style(mode));
    if password {
        field = field.secure(true);
    }
    if let Some(id) = id {
        field = field.id(id);
    }
    if let Some(message) = on_submit {
        field = field.on_submit(message);
    }
    let field: Element<'a, Message> = field.into();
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

/// A quiet, low-key text button for auxiliary actions (`Clear` in the
/// Spotlight bar): small `text_muted` label, tight padding, and the token
/// [`styles::quiet_button`] chrome — never a fill at rest. `None` press
/// renders it disabled at half ink.
pub fn quiet_text_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    on_press: Option<Message>,
) -> iced::widget::Button<'a, Message> {
    let button = iced::widget::button(
        container(
            text(label.into())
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
    .padding([0.0, spacing::SM])
    .style(styles::quiet_button(mode));
    match on_press {
        Some(message) => button.on_press(message),
        None => button,
    }
}

/// Fixed square footprint for [`search_icon_button`] — matches the sidebar
/// `+ Quick capture` action row height (36x36).
pub const SEARCH_ACTION_SIZE: f32 = 36.0;

/// Fixed square footprint for the compact close button inside
/// [`modal_close_control`] — tighter than the generic 32x32 [`icon_button`]
/// so the glyph hugs the `ESC` keycap in modal headers.
pub const COMPACT_CLOSE_SIZE: f32 = 28.0;

/// Fixed square footprint for [`search_icon`] — the icon's own bounding box
/// inside [`search_icon_button`].
pub const SEARCH_ICON_BOX_SIZE: f32 = 16.0;

/// Pack-aware magnifying-glass icon rendered inside [`SEARCH_ICON_BOX_SIZE`].
pub fn search_icon_pack<'a, Message: 'a>(
    pack: IconPack,
    selected: bool,
    ink: Color,
) -> Element<'a, Message> {
    svg_icon(pack, UiIcon::Search, selected, SEARCH_ICON_BOX_SIZE, ink)
}

/// Magnifying-glass icon (`IconPack::Classic` wrapper around
/// [`search_icon_pack`]).
pub fn search_icon<'a, Message: 'a>(ink: Color) -> Element<'a, Message> {
    search_icon_pack(IconPack::Classic, false, ink)
}

/// Pure-Iced 16x16 checkbox with an animated [`UiIcon::Check`] SVG mark.
pub fn checkbox_glyph(mode: ThemeMode, checked: bool) -> Element<'static, AppMessage> {
    checkbox_glyph_animated(mode, if checked { 1.0 } else { 0.0 })
}

/// A clickable pill button styled with [`styles::pill_button_style`] — real
/// hover/pressed feedback and `highlight_fill` / `highlight_ink` when selected.
pub fn clickable_chip<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    button(
        container(
            text(label.into())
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
    .style(styles::pill_button_style(mode, selected))
    .on_press(on_press)
    .into()
}

/// Scale of a filter pill's superscript count against its label
/// (mobile `EssenciaPill`: the count rides exponent-style at 70% of the
/// pill's font size, raised to a superscript baseline, no parentheses).
pub const PILL_COUNT_SCALE: f32 = 0.7;

/// Compact clickable filter pill with a raised count after the label —
/// styled with [`styles::pill_button_style`] for real hover/pressed states
/// and `highlight_fill` / `highlight_ink` when selected.
pub fn clickable_pill_with_count<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<Cow<'a, str>>,
    count: usize,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    button(
        container(
            Row::with_children(vec![
                text(label.into())
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL)
                    .align_y(Alignment::Center)
                    .into(),
                // Superscript: the smaller count rides the row's top edge,
                // which is the label's cap line.
                text(count.to_string())
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL * PILL_COUNT_SCALE)
                    .into(),
            ])
            .align_y(Alignment::Start)
            .spacing(spacing::XS),
        )
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(30.0))
    .padding([0.0, spacing::MD])
    .style(styles::pill_button_style(mode, selected))
    .on_press(on_press)
    .into()
}

/// Pack-aware companion Search icon button beside `Quick capture`: a 36x36
/// square hosting [`search_icon_pack`], outlined when idle and raised-filled
/// while the search modal is open, with a hover `Search` tooltip beneath it.
pub fn search_icon_button_pack(
    mode: ThemeMode,
    pack: IconPack,
    active: bool,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let ink = parse_hex(if active {
        tokens.text_primary
    } else {
        tokens.text_secondary
    });
    let icon_box = container(search_icon_pack(pack, active, ink))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);
    let btn = button(icon_box)
        .width(SEARCH_ACTION_SIZE)
        .height(SEARCH_ACTION_SIZE)
        .padding(0)
        .style(styles::search_action_button_style(mode, active))
        .on_press(AppMessage::ToggleSearch);
    let tip = container(
        text("Search")
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .align_y(Alignment::Center),
    )
    .padding([spacing::XS, spacing::SM])
    .style(styles::adw_tooltip_style(mode));
    tooltip(btn, tip, Position::Bottom).into()
}

/// Companion Search icon button (`IconPack::Classic` wrapper around
/// [`search_icon_button_pack`]).
pub fn search_icon_button(mode: ThemeMode, active: bool) -> Element<'static, AppMessage> {
    search_icon_button_pack(mode, IconPack::Classic, active)
}

/// Pack-aware compact ghost close icon button hugging the `ESC` keycap: a
/// tight 28x28 square hosting [`UiIcon::Close`] with a hover `Close` tooltip.
pub fn compact_close_icon_button(mode: ThemeMode, pack: IconPack) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let glyph = container(svg_icon(
        pack,
        UiIcon::Close,
        false,
        14.0,
        parse_hex(tokens.text_secondary),
    ))
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center);
    let btn = button(glyph)
        .width(COMPACT_CLOSE_SIZE)
        .height(COMPACT_CLOSE_SIZE)
        .padding(0)
        .style(styles::ghost_button(mode))
        .on_press(AppMessage::CloseOverlay);
    let tip = container(
        text("Close")
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .align_y(Alignment::Center),
    )
    .padding([spacing::XS, spacing::SM])
    .style(styles::adw_tooltip_style(mode));
    tooltip(btn, tip, Position::Bottom).into()
}

/// Pack-aware modal header dismissal group: `ESC` keycap + compact ghost
/// [`UiIcon::Close`] icon sitting tightly together with an `XS` gap.
pub fn modal_close_control_pack(mode: ThemeMode, pack: IconPack) -> Row<'static, AppMessage> {
    Row::with_children(vec![
        keycap(mode, "ESC"),
        compact_close_icon_button(mode, pack),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::XS)
}

/// Modal header dismissal group (`IconPack::Classic` wrapper).
pub fn modal_close_control(mode: ThemeMode) -> Row<'static, AppMessage> {
    modal_close_control_pack(mode, IconPack::Classic)
}

/// Fixed square footprint for the sidebar/pin icon buttons — matches the
/// sidebar `+ Quick capture` action row height (36x36).
pub const SIDEBAR_ICON_BUTTON_SIZE: f32 = 36.0;

/// Footprint of the pure-Iced sidebar-panel icon (16x16).
pub const SIDEBAR_ICON_SIZE: f32 = 16.0;

/// Track width of the spring-animated toggle pill.
pub const ANIMATED_TOGGLE_TRACK_WIDTH: f32 = 40.0;

/// Track height of the spring-animated toggle pill.
pub const ANIMATED_TOGGLE_TRACK_HEIGHT: f32 = 22.0;

/// Knob diameter of the spring-animated toggle pill.
pub const ANIMATED_TOGGLE_KNOB_SIZE: f32 = 16.0;

/// Inner padding of the toggle track; the knob travels
/// `WIDTH - KNOB - 2 * PADDING` pixels along the spring progress.
const ANIMATED_TOGGLE_TRACK_PADDING: f32 = 3.0;

/// Crisp 16x16 geometric sidebar-panel icon (rounded frame outline + filled
/// left column) built purely from standard Iced containers so it renders
/// identically on every platform — no Unicode glyph is involved.
pub fn sidebar_panel_icon<'a, Message: 'a>(mode: ThemeMode) -> Element<'a, Message> {
    let ink = parse_hex(tokens_for(mode).text_secondary);
    let frame = container(
        container(Space::new())
            .width(14.0)
            .height(12.0)
            .style(styles::sidebar_icon_frame_style(ink)),
    )
    .padding(Padding {
        top: 2.0,
        right: 0.0,
        bottom: 0.0,
        left: 1.0,
    });
    let bar = container(
        container(Space::new())
            .width(4.0)
            .height(8.0)
            .style(styles::sidebar_icon_bar_style(ink)),
    )
    .padding(Padding {
        top: 4.0,
        right: 0.0,
        bottom: 0.0,
        left: 2.5,
    });
    container(stack![frame, bar])
        .width(SIDEBAR_ICON_SIZE)
        .height(SIDEBAR_ICON_SIZE)
        .into()
}

/// Crisp 16x16 rectangular Dock/Undock icon: a sharp-edged sidebar frame
/// (1px outline, radius `NONE`) with a left pane that is solid-filled when
/// `docked` and an outlined 1px hairline when undocked — built purely from
/// standard Iced containers, no Unicode glyph is involved.
pub fn sidebar_dock_icon<'a, Message: 'a>(mode: ThemeMode, docked: bool) -> Element<'a, Message> {
    let ink = parse_hex(tokens_for(mode).text_secondary);
    let frame = container(
        container(Space::new())
            .width(14.0)
            .height(12.0)
            .style(styles::dock_icon_frame_style(ink)),
    )
    .padding(Padding {
        top: 2.0,
        right: 0.0,
        bottom: 0.0,
        left: 1.0,
    });
    let pane = container(
        container(Space::new())
            .width(4.0)
            .height(8.0)
            .style(styles::dock_icon_pane_style(ink, docked)),
    )
    .padding(Padding {
        top: 4.0,
        right: 0.0,
        bottom: 0.0,
        left: 2.5,
    });
    container(stack![frame, pane])
        .width(SIDEBAR_ICON_SIZE)
        .height(SIDEBAR_ICON_SIZE)
        .into()
}

/// Shared ghost-chrome icon button used by the sidebar/pin buttons: a fixed
/// 36x36 square centring a geometric glyph with a hover tooltip beneath it.
fn sidebar_ghost_button(
    mode: ThemeMode,
    glyph: Element<'static, AppMessage>,
    tooltip_label: &'static str,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    let icon_box = container(glyph)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);
    let btn = button(icon_box)
        .width(SIDEBAR_ICON_BUTTON_SIZE)
        .height(SIDEBAR_ICON_BUTTON_SIZE)
        .padding(0)
        .style(styles::ghost_button(mode));
    let btn = match on_press {
        Some(message) => btn.on_press(message),
        None => btn,
    };
    let tip = container(
        text(tooltip_label)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .align_y(Alignment::Center),
    )
    .padding([spacing::XS, spacing::SM])
    .style(styles::adw_tooltip_style(mode));
    tooltip(btn, tip, Position::Bottom).into()
}

/// Ghost sidebar-panel icon button (`Ctrl+B` target): 36x36 square hosting
/// [`sidebar_panel_icon`], `None` press renders it disabled; hover tooltip
/// reads `Toggle sidebar`.
pub fn sidebar_icon_button(
    mode: ThemeMode,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    sidebar_ghost_button(mode, sidebar_panel_icon(mode), "Toggle sidebar", on_press)
}

/// The single Dock/Undock layout button: 36x36 ghost square hosting
/// [`sidebar_dock_icon`] and dispatching [`AppMessage::ToggleSidebar`]. The
/// hover tooltip names the action the press performs: `Undock sidebar` while
/// Docked, `Dock sidebar` while Undocked (Hidden or hover-revealed Overlay).
/// The docked state is derived from [`SidebarMode`] — only `Docked` renders
/// the filled left pane.
pub fn sidebar_dock_button(
    mode: ThemeMode,
    sidebar_mode: SidebarMode,
) -> Element<'static, AppMessage> {
    let docked = sidebar_mode == SidebarMode::Docked;
    sidebar_ghost_button(
        mode,
        sidebar_dock_icon(mode, docked),
        if docked {
            "Undock sidebar"
        } else {
            "Dock sidebar"
        },
        Some(AppMessage::ToggleSidebar),
    )
}

/// Side length of the geometric glyph box used by [`edit_icon_button`] and
/// [`trash_icon_button`] — the same 16px box as [`sidebar_panel_icon`].
pub const NEUTRAL_GLYPH_BOX_SIZE: f32 = SIDEBAR_ICON_SIZE;

/// Pack-aware pencil icon rendered inside [`NEUTRAL_GLYPH_BOX_SIZE`].
pub fn edit_icon_pack<'a, Message: 'a>(pack: IconPack, ink: Color) -> Element<'a, Message> {
    svg_icon(pack, UiIcon::Edit, false, NEUTRAL_GLYPH_BOX_SIZE, ink)
}

/// Pack-aware trash-bin icon rendered inside [`NEUTRAL_GLYPH_BOX_SIZE`].
pub fn trash_icon_pack<'a, Message: 'a>(pack: IconPack, ink: Color) -> Element<'a, Message> {
    svg_icon(pack, UiIcon::Delete, false, NEUTRAL_GLYPH_BOX_SIZE, ink)
}

/// Pencil icon (`IconPack::Classic` wrapper around [`edit_icon_pack`]).
#[cfg(test)]
pub fn edit_icon<'a, Message: 'a>(ink: Color) -> Element<'a, Message> {
    edit_icon_pack(IconPack::Classic, ink)
}

/// Trash-bin icon (`IconPack::Classic` wrapper around [`trash_icon_pack`]).
#[cfg(test)]
pub fn trash_icon<'a, Message: 'a>(ink: Color) -> Element<'a, Message> {
    trash_icon_pack(IconPack::Classic, ink)
}

/// Pack-aware neutral Ghost pencil button (inspector `Edit`).
pub fn edit_icon_button_pack(
    mode: ThemeMode,
    pack: IconPack,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    sidebar_ghost_button(
        mode,
        edit_icon_pack(pack, parse_hex(tokens.text_secondary)),
        "Edit capture",
        on_press,
    )
}

/// Neutral Ghost pencil button (`IconPack::Classic` wrapper).
pub fn edit_icon_button(
    mode: ThemeMode,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    edit_icon_button_pack(mode, IconPack::Classic, on_press)
}

/// Pack-aware neutral Ghost trash button (inspector soft delete).
pub fn trash_icon_button_pack(
    mode: ThemeMode,
    pack: IconPack,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    sidebar_ghost_button(
        mode,
        trash_icon_pack(pack, parse_hex(tokens.text_secondary)),
        "Move to Trash",
        on_press,
    )
}

/// Neutral Ghost trash button (`IconPack::Classic` wrapper).
pub fn trash_icon_button(
    mode: ThemeMode,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    trash_icon_button_pack(mode, IconPack::Classic, on_press)
}

/// Pack-aware spring-progress checkbox rendering [`UiIcon::Check`] SVG tinted
/// proportionally to clamped `progress`.
pub fn checkbox_glyph_animated_pack(
    mode: ThemeMode,
    pack: IconPack,
    progress: f32,
) -> Element<'static, AppMessage> {
    let p = styles::progress_clamped(progress);
    let inner: Element<'static, AppMessage> = if p > 0.0 {
        let base_ink = parse_hex(tokens_for(mode).text_primary);
        let ink = Color {
            a: base_ink.a * p,
            ..base_ink
        };
        svg_icon(pack, UiIcon::Check, false, 12.0, ink)
    } else {
        Space::new().into()
    };
    container(inner)
        .width(16.0)
        .height(16.0)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(styles::checkbox_box_animated_style(mode, progress))
        .into()
}

/// Spring-progress checkbox (`IconPack::Classic` wrapper around
/// [`checkbox_glyph_animated_pack`]).
pub fn checkbox_glyph_animated(mode: ThemeMode, progress: f32) -> Element<'static, AppMessage> {
    checkbox_glyph_animated_pack(mode, IconPack::Classic, progress)
}

/// The monochrome spring-sliding pill toggle: a token-styled track whose fill
/// interpolates along the `background -> text_primary` axis and a knob that
/// slides horizontally by `progress * track-travel` (clamped, so overshoot or
/// undershoot never pushes the knob past the track or yields negative
/// padding). Clicking dispatches `on_toggle(!is_on)`. `progress = 0.0/1.0`
/// reproduces the off/on endpoints of [`toggle_appearance`] in monochrome.
pub fn animated_toggle_switch<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    is_on: bool,
    progress: f32,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    let p = styles::progress_clamped(progress);
    let travel = ANIMATED_TOGGLE_TRACK_WIDTH
        - ANIMATED_TOGGLE_KNOB_SIZE
        - 2.0 * ANIMATED_TOGGLE_TRACK_PADDING;
    let knob = container(
        container(Space::new())
            .width(ANIMATED_TOGGLE_KNOB_SIZE)
            .height(ANIMATED_TOGGLE_KNOB_SIZE)
            .style(styles::animated_toggle_knob_style(mode, p)),
    )
    .padding(Padding {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: travel * p,
    });
    let track = container(knob)
        .width(ANIMATED_TOGGLE_TRACK_WIDTH)
        .height(ANIMATED_TOGGLE_TRACK_HEIGHT)
        .align_y(Alignment::Center)
        .padding(ANIMATED_TOGGLE_TRACK_PADDING)
        .style(styles::animated_toggle_track_style(mode, p));
    mouse_area(track).on_press(on_toggle(!is_on)).into()
}

/// The inert (disabled) variant of [`animated_toggle_switch`]: identical
/// visuals at the shared 0.5 disabled alpha, with no press handler. Used for
/// nested preferences that are only actionable in a parent mode (e.g.
/// Extra Dark (OLED) while Light mode is active).
pub fn animated_toggle_switch_inert<Message: 'static>(
    mode: ThemeMode,
    _is_on: bool,
    progress: f32,
) -> Element<'static, Message> {
    let p = styles::progress_clamped(progress);
    let travel = ANIMATED_TOGGLE_TRACK_WIDTH
        - ANIMATED_TOGGLE_KNOB_SIZE
        - 2.0 * ANIMATED_TOGGLE_TRACK_PADDING;
    let knob = container(
        container(Space::new())
            .width(ANIMATED_TOGGLE_KNOB_SIZE)
            .height(ANIMATED_TOGGLE_KNOB_SIZE)
            .style(styles::animated_toggle_knob_dimmed_style(mode, p)),
    )
    .padding(Padding {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: travel * p,
    });
    container(knob)
        .width(ANIMATED_TOGGLE_TRACK_WIDTH)
        .height(ANIMATED_TOGGLE_TRACK_HEIGHT)
        .align_y(Alignment::Center)
        .padding(ANIMATED_TOGGLE_TRACK_PADDING)
        .style(styles::animated_toggle_track_dimmed_style(mode, p))
        .into()
}

#[cfg(test)]
#[path = "controls_tests.rs"]
mod tests;
