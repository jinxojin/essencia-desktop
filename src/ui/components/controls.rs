//! Interactive controls: buttons, icon buttons with tooltips, chips,
//! toggle switches, and labeled inputs.
//!
//! All styling flows through [`crate::ui::theme::styles`] — no hex literals,
//! no shadows. Primary/selected/active controls invert to monochrome; the
//! red `error` token appears only on destructive controls.

use crate::app::{AppMessage, SidebarMode, ThemeMode};
use crate::ui::theme::fonts::{MONO_FONT_MEDIUM, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::styles::{
    self, chip_style, input_style, selected_chip_style, surface_raised_panel,
};
use crate::ui::theme::{motion, parse_hex, radius, spacing, tokens_for, typography};

use super::surfaces::keycap;

use iced::widget::button::Status as ButtonStatus;
use iced::widget::toggler::Status as TogglerStatus;
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Row, Space, button, container, mouse_area, stack, text, text_input, toggler, tooltip,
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

/// Square footprint of the [`expand_collapse_button`] disclosure target: the
/// desktop equivalent of Mobile's 48dp chevron box, tightened to the icon
/// metric this shell uses elsewhere.
pub const EXPAND_COLLAPSE_SIZE: f32 = 32.0;

/// Pure-Iced plus/minus disclosure glyph for collapsible cards: a flat
/// `text_secondary` bar, crossed by a vertical bar only while `expanded` is
/// false (`+` = closed, `−` = open). Built from standard containers — no font
/// glyph (the bundled fonts carry no chevron character) and no rotation, so
/// Light, Dark, and ExtraDark render it identically.
pub fn expand_collapse_glyph<'a, Message: 'a>(
    mode: ThemeMode,
    expanded: bool,
) -> Element<'a, Message> {
    let ink = parse_hex(tokens_for(mode).text_secondary);
    let bar = |width: f32, height: f32| -> Element<'a, Message> {
        container(Space::new().width(width).height(height))
            .style(styles::segment_cell_style(ink))
            .into()
    };
    let glyph: Element<'a, Message> = if expanded {
        stack![bar(12.0, 1.5)].into()
    } else {
        stack![bar(12.0, 1.5), bar(1.5, 12.0)].into()
    };
    container(glyph)
        .width(EXPAND_COLLAPSE_SIZE)
        .height(EXPAND_COLLAPSE_SIZE)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

/// Ghost disclosure button for a collapsible card header, with the standard
/// bottom tooltip naming the action (`Show engine configuration` /
/// `Hide engine configuration`): an icon-only control needs its label where
/// hover and a screen reader can both reach it.
pub fn expand_collapse_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    expanded: bool,
    tooltip_label: &'a str,
    on_press: Message,
) -> Element<'a, Message> {
    let button = button(
        container(expand_collapse_glyph(mode, expanded))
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
            id: None,
            on_submit: None,
        }
    }

    /// The [`labeled_input`] surface (hint + mono knobs), no Id/submit.
    pub fn text(hint: Option<InputHint<'a>>, mono: bool) -> Self {
        Self {
            hint,
            mono,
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
/// `on_submit` for Enter-to-submit). With [`InputExtras::plain`] extras it
/// reproduces [`labeled_input`] exactly, so every existing caller keeps the
/// same widget tree.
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
        text(label.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .align_x(iced::Alignment::Center),
    )
    .padding([spacing::XS, spacing::SM])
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

/// Bundled crisp monochrome 24x24 stroke glyphs, embedded at compile time
/// via `include_bytes!` — zero runtime file I/O, shipped inside the binary.
/// [`styles::svg_icon_style`] re-tints them to any requested ink, so one
/// asset serves Light, Dark, and ExtraDark identically.
const SEARCH_SVG: &[u8] = include_bytes!("../../../assets/icons/search.svg");
const PENCIL_SVG: &[u8] = include_bytes!("../../../assets/icons/pencil.svg");
const TRASH_SVG: &[u8] = include_bytes!("../../../assets/icons/trash.svg");

/// Crisp magnifying-glass icon: the bundled 24x24 stroke SVG (circle lens +
/// 45-degree handle) rendered inside [`SEARCH_ICON_BOX_SIZE`] and tinted to
/// `ink` via [`styles::svg_icon_style`] — vector-sharp at every DPI,
/// replacing the old 2x2px container-dot stack.
pub fn search_icon<'a, Message: 'a>(ink: Color) -> Element<'a, Message> {
    svg(SvgHandle::from_memory(SEARCH_SVG))
        .width(SEARCH_ICON_BOX_SIZE)
        .height(SEARCH_ICON_BOX_SIZE)
        .style(styles::svg_icon_style(ink))
        .into()
}

/// Pure-Iced 16x16 geometric checkbox: unchecked is a transparent box with a
/// 1.5px `text_muted` hairline; checked fills with `surface_raised` and shows
/// a centered 8x8 inner square in `text_muted`. No font glyph is used — the
/// bundled font carries no checkmark character. This is the settled-form
/// delegation of [`checkbox_glyph_animated`] at progress `1.0` / `0.0`.
pub fn checkbox_glyph(mode: ThemeMode, checked: bool) -> Element<'static, AppMessage> {
    checkbox_glyph_animated(mode, if checked { 1.0 } else { 0.0 })
}

/// A chip pill that is itself the press target: the button chrome is fully
/// transparent so the visual pill lives in the inner container
/// ([`chip_appearance`]) and the whole pill stays clickable with zero extra
/// padding.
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
                .align_x(Alignment::Center),
        )
        .align_x(Alignment::Center)
        .padding([spacing::XS, spacing::SM])
        .style(chip_appearance(mode, selected)),
    )
    .padding(0)
    .style(styles::transparent_button_style())
    .on_press(on_press)
    .into()
}

/// Scale of a filter pill's superscript count against its label
/// (mobile `EssenciaPill`: the count rides exponent-style at 70% of the
/// pill's font size, raised to a superscript baseline, no parentheses).
pub const PILL_COUNT_SCALE: f32 = 0.7;

/// Compact clickable filter pill with a raised count after the label —
/// `Overdue 2`, the `2` smaller and superscript-aligned rather than
/// parenthesized (mobile official Tasks pill style, 2026-12-14). The whole
/// pill is the press target and the fill/inversion stays
/// [`chip_appearance`]; ink always comes from the container's text color, so
/// a selected pill inverts to monochrome exactly like [`clickable_chip`].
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
        .align_x(Alignment::Center)
        .padding([spacing::XS, spacing::MD])
        .style(chip_appearance(mode, selected)),
    )
    .padding(0)
    .style(styles::transparent_button_style())
    .on_press(on_press)
    .into()
}

/// Companion Search icon button beside `+ Quick capture`: a 36x36 square
/// hosting [`search_icon`], outlined when idle and raised-filled while the
/// search modal is open, with a hover `Search` tooltip beneath it.
pub fn search_icon_button(mode: ThemeMode, active: bool) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let ink = parse_hex(if active {
        tokens.text_primary
    } else {
        tokens.text_secondary
    });
    let icon_box = container(search_icon(ink))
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
            .size(typography::SMALL),
    )
    .padding([spacing::XS, spacing::SMD])
    .style(surface_raised_panel(mode));
    tooltip(btn, tip, Position::Bottom).into()
}

/// Compact ghost `×` icon button hugging the `ESC` keycap: a tight 28x28
/// square with the `×` glyph (U+00D7, never emoji) centered on both axes and
/// a hover `Close` tooltip beneath it.
fn compact_close_button(mode: ThemeMode) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let glyph = container(
        text("×")
            .font(UI_FONT_SEMIBOLD)
            .size(typography::MD)
            .color(parse_hex(tokens.text_secondary))
            .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center);
    let btn = button(glyph)
        .width(COMPACT_CLOSE_SIZE)
        .height(COMPACT_CLOSE_SIZE)
        .padding(0)
        .style(styles::ghost_button(mode))
        .on_press(AppMessage::CloseOverlay);
    let tip = container(text("Close").font(UI_FONT_SEMIBOLD).size(typography::SMALL))
        .padding([spacing::XS, spacing::SMD])
        .style(surface_raised_panel(mode));
    tooltip(btn, tip, Position::Bottom).into()
}

/// Modal header dismissal group: `ESC` keycap + compact ghost `×` icon
/// sitting tightly together with an `XS` gap.
pub fn modal_close_control(mode: ThemeMode) -> Row<'static, AppMessage> {
    Row::with_children(vec![keycap(mode, "ESC"), compact_close_button(mode)])
        .align_y(Alignment::Center)
        .spacing(spacing::XS)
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
            .size(typography::SMALL),
    )
    .padding([spacing::XS, spacing::SMD])
    .style(surface_raised_panel(mode));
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

/// Crisp pencil icon: the bundled 24x24 stroke SVG (sharp tip at the lower
/// left, 45-degree shaft, ferrule line, rounded joins) rendered inside
/// [`NEUTRAL_GLYPH_BOX_SIZE`] and tinted to `ink` via
/// [`styles::svg_icon_style`] — replacing the old dot-matrix shaft stack.
pub fn edit_icon<'a, Message: 'a>(ink: Color) -> Element<'a, Message> {
    svg(SvgHandle::from_memory(PENCIL_SVG))
        .width(NEUTRAL_GLYPH_BOX_SIZE)
        .height(NEUTRAL_GLYPH_BOX_SIZE)
        .style(styles::svg_icon_style(ink))
        .into()
}

/// Crisp trash-bin icon: the bundled 24x24 stroke SVG (lid bar, lid knob,
/// slightly tapered bin outline, two inner ribs) rendered inside
/// [`NEUTRAL_GLYPH_BOX_SIZE`] and tinted to `ink` via
/// [`styles::svg_icon_style`] — replacing the old bar/body container stack.
pub fn trash_icon<'a, Message: 'a>(ink: Color) -> Element<'a, Message> {
    svg(SvgHandle::from_memory(TRASH_SVG))
        .width(NEUTRAL_GLYPH_BOX_SIZE)
        .height(NEUTRAL_GLYPH_BOX_SIZE)
        .style(styles::svg_icon_style(ink))
        .into()
}

/// Neutral Ghost pencil button (inspector `Edit`): 36x36 square hosting
/// [`edit_icon`] in `text_secondary` ink — never the red `Destructive` fill —
/// with a hover `Edit capture` tooltip beneath it.
pub fn edit_icon_button(
    mode: ThemeMode,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    sidebar_ghost_button(
        mode,
        edit_icon(parse_hex(tokens.text_secondary)),
        "Edit capture",
        on_press,
    )
}

/// Neutral Ghost trash button (inspector soft delete): 36x36 square hosting
/// [`trash_icon`] in `text_secondary` ink — `Move to Trash` is a reversible
/// action, so it is deliberately never red — with a hover `Move to Trash`
/// tooltip beneath it.
pub fn trash_icon_button(
    mode: ThemeMode,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    sidebar_ghost_button(
        mode,
        trash_icon(parse_hex(tokens.text_secondary)),
        "Move to Trash",
        on_press,
    )
}

/// Spring-progress-aware geometric checkbox: the `surface_raised` fill and
/// the inner ink square fade in proportionally to clamped progress while the
/// inner square grows from zero size. Overshoot above `1.0` stays clamped for
/// alpha and undershoot below `0.0` collapses to the empty unchecked box, so
/// no negative layout length or out-of-range alpha can occur.
/// `progress = 0.0/1.0` reproduces [`checkbox_glyph`] exactly.
pub fn checkbox_glyph_animated(mode: ThemeMode, progress: f32) -> Element<'static, AppMessage> {
    let inner_size = 8.0 * styles::progress_non_negative(progress);
    let inner: Element<'static, AppMessage> = if inner_size > 0.0 {
        container(Space::new())
            .width(inner_size)
            .height(inner_size)
            .style(styles::checkbox_inner_animated_style(
                mode,
                styles::progress_clamped(progress),
            ))
            .into()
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
mod tests {
    use super::*;
    use crate::app::{AiMessage, AppMessage};
    use crate::ui::theme::styles::no_shadow;
    use crate::ui::theme::theme_for;

    const VARIANTS: [ButtonVariant; 5] = [
        ButtonVariant::Primary,
        ButtonVariant::Secondary,
        ButtonVariant::Ghost,
        ButtonVariant::Destructive,
        ButtonVariant::Execute,
    ];
    const MODES: [ThemeMode; 3] = [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark];

    #[test]
    fn execute_variant_dispatches_to_the_essential_yellow_style() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let active = ButtonVariant::Execute.style_fn(mode)(&theme, ButtonStatus::Active);
            assert_eq!(
                active.background,
                Some(Background::Color(parse_hex(tokens.essential_yellow)))
            );
            assert_eq!(active.text_color, parse_hex(tokens.essential_yellow_ink));
            assert_eq!(active.shadow, no_shadow());
            // Execution is never the red signal fill.
            assert_ne!(
                active.background,
                Some(Background::Color(parse_hex(tokens.error)))
            );
        }
    }

    #[test]
    fn bundled_svg_icons_embed_at_compile_time_with_stable_distinct_handles() {
        // Icon boxes keep the 16px grid footprint.
        assert_eq!(SEARCH_ICON_BOX_SIZE, 16.0);
        assert_eq!(NEUTRAL_GLYPH_BOX_SIZE, 16.0);
        // `include_bytes!` embedding: handles are content-hashed, stable per
        // asset, and distinct across the three glyphs.
        let search = SvgHandle::from_memory(SEARCH_SVG);
        let pencil = SvgHandle::from_memory(PENCIL_SVG);
        let trash = SvgHandle::from_memory(TRASH_SVG);
        assert_eq!(
            search,
            SvgHandle::from_memory(SEARCH_SVG),
            "handle ids are content-stable"
        );
        assert_ne!(search.id(), pencil.id());
        assert_ne!(pencil.id(), trash.id());
        assert_ne!(search.id(), trash.id());
        for mode in MODES {
            let ink = parse_hex(tokens_for(mode).text_secondary);
            let _icon: Element<'static, AppMessage> = search_icon(ink);
            let _button: Element<'static, AppMessage> = search_icon_button(mode, false);
        }
    }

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
    fn pill_with_count_reuses_the_chip_appearance_and_stays_clickable() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            // The count pill borrows the chip's fill exactly: unselected is
            // the raised surface, selected inverts to monochrome — never red.
            let selected = chip_appearance(mode, true)(&theme);
            assert_eq!(
                selected.background,
                Some(Background::Color(parse_hex(tokens.text_primary)))
            );
            assert_ne!(
                selected.background,
                Some(Background::Color(parse_hex(tokens.error)))
            );
            let _pill: Element<'static, AppMessage> =
                clickable_pill_with_count(mode, "Overdue", 2, true, AppMessage::ToggleTheme);
            let _idle: Element<'static, AppMessage> =
                clickable_pill_with_count(mode, "Past", 0, false, AppMessage::ToggleTheme);
            // Exponent-style count: strictly smaller than the label, never
            // equal to a token size on its own.
            const {
                assert!(PILL_COUNT_SCALE > 0.0 && PILL_COUNT_SCALE < 1.0);
                assert!(typography::SMALL * PILL_COUNT_SCALE < typography::SMALL);
            }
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

    #[test]
    fn glyph_free_primitives_construct_in_both_modes() {
        for mode in MODES {
            let _checked: Element<'static, AppMessage> = checkbox_glyph(mode, true);
            let _unchecked: Element<'static, AppMessage> = checkbox_glyph(mode, false);
            let _icon: Element<'static, AppMessage> =
                search_icon(parse_hex(tokens_for(mode).text_secondary));
            let _chip: Element<'static, AppMessage> =
                clickable_chip(mode, "All (7)", true, AppMessage::ToggleTheme);
            let _chip_off: Element<'static, AppMessage> =
                clickable_chip(mode, "Notes (3)", false, AppMessage::ToggleTheme);
            let _search_idle: Element<'static, AppMessage> = search_icon_button(mode, false);
            let _search_active: Element<'static, AppMessage> = search_icon_button(mode, true);
            let _close: Row<'static, AppMessage> = modal_close_control(mode);
        }
        assert_eq!(SEARCH_ACTION_SIZE, 36.0);
        assert_eq!(COMPACT_CLOSE_SIZE, 28.0);
    }

    #[test]
    fn sidebar_dock_and_panel_icon_primitives_construct_in_both_modes() {
        for mode in MODES {
            let _panel: Element<'static, AppMessage> = sidebar_panel_icon(mode);
            let _dock_on: Element<'static, AppMessage> = sidebar_dock_icon(mode, true);
            let _dock_off: Element<'static, AppMessage> = sidebar_dock_icon(mode, false);
            let _dock_btn: Element<'static, AppMessage> =
                sidebar_dock_button(mode, SidebarMode::Docked);
            let _undock_btn: Element<'static, AppMessage> =
                sidebar_dock_button(mode, SidebarMode::Hidden);
            let _overlay_btn: Element<'static, AppMessage> =
                sidebar_dock_button(mode, SidebarMode::Overlay);
            let _toggle_btn: Element<'static, AppMessage> =
                sidebar_icon_button(mode, Some(AppMessage::ToggleSidebar));
            let _inert: Element<'static, AppMessage> = sidebar_icon_button(mode, None);
        }
        assert_eq!(SIDEBAR_ICON_BUTTON_SIZE, 36.0);
        assert_eq!(SIDEBAR_ICON_SIZE, 16.0);
    }

    #[test]
    fn animated_checkbox_constructs_for_every_progress_and_delegates() {
        for mode in MODES {
            for progress in [-0.05, 0.0, 0.5, 1.0, 1.05] {
                let _glyph: Element<'static, AppMessage> = checkbox_glyph_animated(mode, progress);
            }
            // Delegation keeps the static settled forms rendering correctly.
            let _on: Element<'static, AppMessage> = checkbox_glyph(mode, true);
            let _off: Element<'static, AppMessage> = checkbox_glyph(mode, false);
        }
    }

    #[test]
    fn animated_toggle_switch_constructs_with_clamped_progress() {
        for mode in MODES {
            for progress in [-0.05, 0.0, 0.5, 1.0, 1.05] {
                let _switch: Element<'static, AppMessage> =
                    animated_toggle_switch(mode, true, progress, |_on: bool| {
                        AppMessage::ToggleTheme
                    });
                let _off_switch: Element<'static, AppMessage> =
                    animated_toggle_switch(mode, false, progress, |_on: bool| {
                        AppMessage::ToggleTheme
                    });
            }
        }
        assert_eq!(ANIMATED_TOGGLE_TRACK_WIDTH, 40.0);
        assert_eq!(ANIMATED_TOGGLE_TRACK_HEIGHT, 22.0);
        assert_eq!(ANIMATED_TOGGLE_KNOB_SIZE, 16.0);
    }

    #[test]
    fn neutral_edit_and_trash_icons_never_take_the_error_red() {
        for mode in MODES {
            let theme = crate::ui::theme::theme_for(mode);
            let tokens = tokens_for(mode);
            let ink = parse_hex(tokens.text_secondary);
            let _pencil: Element<'static, AppMessage> = edit_icon(ink);
            let _bin: Element<'static, AppMessage> = trash_icon(ink);
            assert_ne!(ink, parse_hex(tokens.error), "icon ink is neutral");
            // Both buttons ride the neutral Ghost chrome (no fill, transparent
            // border) — the soft delete must never take the red fill.
            let ghost = styles::ghost_button(mode)(&theme, ButtonStatus::Active);
            assert_ne!(
                ghost.text_color,
                parse_hex(tokens.error),
                "ghost ink is never the red error token"
            );
            let _edit: Element<'static, AppMessage> =
                edit_icon_button(mode, Some(AppMessage::ToggleTheme));
            let _edit_off: Element<'static, AppMessage> = edit_icon_button(mode, None);
            let _trash: Element<'static, AppMessage> =
                trash_icon_button(mode, Some(AppMessage::ToggleTheme));
            let _trash_off: Element<'static, AppMessage> = trash_icon_button(mode, None);
        }
    }

    #[test]
    fn expand_collapse_button_constructs_in_both_states_and_every_theme() {
        for mode in MODES {
            for expanded in [false, true] {
                let _glyph: Element<'static, AppMessage> = expand_collapse_glyph(mode, expanded);
                let _button: Element<'static, AppMessage> = expand_collapse_button(
                    mode,
                    expanded,
                    "Show engine configuration",
                    AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded),
                );
            }
        }
        assert_eq!(EXPAND_COLLAPSE_SIZE, 32.0);
    }
}
