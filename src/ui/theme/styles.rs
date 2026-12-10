//! Layer 2 — reusable Iced 0.14 widget styles.
//!
//! Every color, radius and border here derives from the design tokens via
//! [`super::tokens_for`]; there are no hex literals, drop shadows, gradients,
//! or glassmorphism anywhere in this module (design/TOKENS.toml `motion`
//! forbids them). Hover feedback follows the token rule: opacity 0.8 or a
//! switch to `surface_raised`.

use iced::widget::button::Status as ButtonStatus;
use iced::widget::overlay::menu::Style as MenuStyle;
use iced::widget::pick_list::{Status as PickListStatus, Style as PickListStyle};
use iced::widget::rule::FillMode;
use iced::widget::scrollable::{AutoScroll, Rail, Scrollbar, Scroller, Status as ScrollStatus};
use iced::widget::slider::{
    Handle as SliderHandle, HandleShape, Rail as SliderRail, Status as SliderStatus,
    Style as SliderStyle,
};
use iced::widget::text_input::Status as InputStatus;
use iced::widget::{button, container, rule, scrollable, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector};

use crate::app::ThemeMode;

use super::fonts::{DISPLAY_FONT, EDITORIAL_FONT, MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use super::{motion, parse_hex, radius, tokens_for};

/// Status emphasis per the control rule: full for active, hover fades to
/// 0.8 (`motion`), disabled renders at 0.5 alpha with no hover emphasis.
pub(crate) fn status_emphasis(status: ButtonStatus) -> f32 {
    match status {
        ButtonStatus::Active => 1.0,
        ButtonStatus::Hovered | ButtonStatus::Pressed => motion::HOVER_OPACITY,
        ButtonStatus::Disabled => 0.5,
    }
}

/// The zero-shadow baseline: fully transparent, no offset, no blur.
pub(crate) fn no_shadow() -> Shadow {
    Shadow {
        color: Color::TRANSPARENT,
        offset: Vector::new(0.0, 0.0),
        blur_radius: 0.0,
    }
}

/// Scales a color's alpha channel by `factor` (hover `0.8`, disabled `0.5`).
pub(crate) fn with_alpha(color: Color, factor: f32) -> Color {
    Color {
        a: color.a * factor,
        ..color
    }
}

/// Flat border with a token color, no shadow (shadows are forbidden).
pub(crate) fn token_border(color_hex: &'static str, width: f32, radius_px: f32) -> Border {
    Border {
        color: parse_hex(color_hex),
        width,
        radius: radius_px.into(),
    }
}

/// Base panel: `surface` background, subtle hairline, `medium` radius.
pub fn surface_panel(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| container::Style {
        text_color: Some(parse_hex(tokens.text_primary)),
        background: Some(Background::Color(parse_hex(tokens.surface))),
        border: token_border(tokens.divider_subtle, 1.0, radius::MEDIUM),
        shadow: no_shadow(),
        snap: false,
    }
}

/// Raised panel: `surface_raised` background, strong hairline, `medium`
/// radius. Used for nested cards and active/selected surfaces.
pub fn surface_raised_panel(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| container::Style {
        text_color: Some(parse_hex(tokens.text_primary)),
        background: Some(Background::Color(parse_hex(tokens.surface_raised))),
        border: token_border(tokens.divider_strong, 1.0, radius::MEDIUM),
        shadow: no_shadow(),
        snap: false,
    }
}

/// Primary button: monochrome inversion — fill `text_primary`, label
/// `background`, `text_primary` hairline. Never red: `accent` is a signal
/// color only (docs/COMPONENTS.md). Hover fades to 0.8; disabled renders at
/// 0.5 alpha with no hover emphasis.
pub fn primary_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let base = parse_hex(tokens.text_primary);
    let label = parse_hex(tokens.background);
    move |_, status| {
        let emphasis = status_emphasis(status);
        let fill = with_alpha(base, emphasis);
        button::Style {
            background: Some(Background::Color(fill)),
            text_color: with_alpha(label, emphasis),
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
pub fn secondary_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        let background = match status {
            ButtonStatus::Active | ButtonStatus::Disabled => None,
            ButtonStatus::Hovered | ButtonStatus::Pressed => {
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            }
        };
        let disabled_factor = if matches!(status, ButtonStatus::Disabled) {
            0.5
        } else {
            1.0
        };
        let mut border = token_border(tokens.divider_strong, 1.0, radius::SMALL);
        border.color = with_alpha(border.color, disabled_factor);
        button::Style {
            background,
            text_color: with_alpha(parse_hex(tokens.text_primary), disabled_factor),
            border,
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Ghost button: borderless text-only control; hover reveals `surface_raised`.
pub fn ghost_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        let background = match status {
            ButtonStatus::Active | ButtonStatus::Disabled => None,
            ButtonStatus::Hovered | ButtonStatus::Pressed => {
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            }
        };
        let disabled_factor = if matches!(status, ButtonStatus::Disabled) {
            0.5
        } else {
            1.0
        };
        button::Style {
            background,
            text_color: with_alpha(parse_hex(tokens.text_secondary), disabled_factor),
            border: token_border(tokens.divider_subtle, 0.0, radius::SMALL),
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Quiet button: the understated tertiary action — borderless, no fill while
/// idle, `text_muted` ink (dimmed through the shared emphasis curve), and a
/// faint `surface_raised` wash only on hover/press. Reserved for auxiliary
/// controls like the Spotlight `Clear` so they never compete with Ghost or
/// Secondary actions. Radius `SMALL`, no shadow.
pub fn quiet_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let ink = parse_hex(tokens.text_muted);
    move |_, status| {
        let background = match status {
            ButtonStatus::Active | ButtonStatus::Disabled => None,
            ButtonStatus::Hovered | ButtonStatus::Pressed => {
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            }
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
/// Disabled renders at 0.5 alpha, per the shared control rule.
pub fn destructive_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        let emphasis = status_emphasis(status);
        let base = with_alpha(parse_hex(tokens.error), emphasis);
        button::Style {
            background: Some(Background::Color(base)),
            text_color: with_alpha(parse_hex(tokens.accent_ink), emphasis),
            border: Border {
                color: base,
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
/// Hover emphasis 0.8, disabled 0.5 alpha, radius `SMALL`, zero shadow — the
/// shared control rule applied to the single accent fill in the palette.
pub fn execute_button(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let base = parse_hex(tokens.essential_yellow);
    let label = parse_hex(tokens.essential_yellow_ink);
    move |_, status| {
        let emphasis = status_emphasis(status);
        let fill = with_alpha(base, emphasis);
        button::Style {
            background: Some(Background::Color(fill)),
            text_color: with_alpha(label, emphasis),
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

/// AI-processing pill badge: the tinted `essential_yellow_surface` fill, a
/// 1px `essential_yellow_text` hairline, `essential_yellow_text` label color,
/// radius `PILL`, zero shadow.
pub fn ai_badge_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| container::Style {
        text_color: Some(parse_hex(tokens.essential_yellow_text)),
        background: Some(Background::Color(parse_hex(
            tokens.essential_yellow_surface,
        ))),
        border: token_border(tokens.essential_yellow_text, 1.0, radius::PILL),
        shadow: no_shadow(),
        snap: false,
    }
}

/// The indicator dot inside [`crate::ui::components::feedback::ai_processing_badge`]:
/// a solid `essential_yellow` fill, borderless, radius `PILL` (a round dot),
/// zero shadow.
pub fn ai_dot_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let dot = parse_hex(tokens.essential_yellow);
    move |_| container::Style {
        text_color: Some(dot),
        background: Some(Background::Color(dot)),
        border: Border {
            color: dot,
            width: 0.0,
            radius: radius::PILL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The component lifecycle badge pill (`components::state::state_badge`):
/// `background` fill with `foreground` ink, a same-color 1px hairline at
/// `PILL` radius, zero shadow. Colors come from the `ComponentState` token
/// mapping at the call site — geometry only lives here.
pub fn state_badge_style(
    foreground: Color,
    background: Color,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    move |_| container::Style {
        text_color: Some(foreground),
        background: Some(Background::Color(background)),
        border: Border {
            color: background,
            width: 1.0,
            radius: radius::PILL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// Streaming model-download progress track (Milestone C3): `surface_raised`
/// fill, a 1px `divider_subtle` hairline, radius `PILL`, zero shadow. The
/// fill portion rides inside as a [`download_progress_fill_style`] child on
/// a `FillPortion` width, so no layout hacks are needed.
pub fn download_progress_track_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| container::Style {
        text_color: None,
        background: Some(Background::Color(parse_hex(tokens.surface_raised))),
        border: token_border(tokens.divider_subtle, 1.0, radius::PILL),
        shadow: no_shadow(),
        snap: false,
    }
}

/// Essential Yellow fill portion of a [`download_progress_track_style`]
/// bar: solid `essential_yellow` fill, borderless, radius `PILL`, zero shadow.
pub fn download_progress_fill_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let fill = parse_hex(tokens.essential_yellow);
    move |_| container::Style {
        text_color: Some(fill),
        background: Some(Background::Color(fill)),
        border: Border {
            color: fill,
            width: 0.0,
            radius: radius::PILL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// Inline voice memo scrub bar (Detail Inspector): the passed rail rides in
/// `essential_yellow` over a `surface_raised` track with a `divider_subtle`
/// hairline, and the circular handle matches the download-fill language —
/// `essential_yellow` fill with an `essential_yellow_ink` outline, no
/// shadows, no gradients. Drag/Hover emphasis deepens the outline only.
pub fn audio_seek_style(
    mode: ThemeMode,
) -> impl Fn(&Theme, SliderStatus) -> SliderStyle + Copy + 'static {
    let tokens = tokens_for(mode);
    let fill = parse_hex(tokens.essential_yellow);
    let ink = parse_hex(tokens.essential_yellow_ink);
    let rail_fill = parse_hex(tokens.surface_raised);
    move |_theme, status| SliderStyle {
        rail: SliderRail {
            backgrounds: (Background::Color(rail_fill), Background::Color(fill)),
            width: 4.0,
            border: Border {
                color: parse_hex(tokens.divider_subtle),
                width: 1.0,
                radius: radius::PILL.into(),
            },
        },
        handle: SliderHandle {
            shape: HandleShape::Circle { radius: 7.0 },
            background: Background::Color(fill),
            border_width: match status {
                SliderStatus::Active => 1.0,
                SliderStatus::Hovered | SliderStatus::Dragged => 2.0,
            },
            border_color: ink,
        },
    }
}

/// Chip / pill: `surface_raised` fill, subtle hairline, full-round radius.
pub fn chip_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| container::Style {
        text_color: Some(parse_hex(tokens.text_secondary)),
        background: Some(Background::Color(parse_hex(tokens.surface_raised))),
        border: token_border(tokens.divider_subtle, 1.0, radius::PILL),
        shadow: no_shadow(),
        snap: false,
    }
}

/// Segmented-meter cell: flat `color` fill, flush same-color border at zero
/// width, `none` radius, no shadow. Used by the feedback `segmented_bar`.
pub fn segment_cell_style(color: Color) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    move |_| container::Style {
        text_color: None,
        background: Some(Background::Color(color)),
        border: Border {
            color,
            width: 0.0,
            radius: radius::NONE.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// Selected chip: monochrome inversion — `text_primary` fill, `background`
/// label, 1px `text_primary` hairline, pill radius. Never red.
pub fn selected_chip_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_| container::Style {
        text_color: Some(parse_hex(tokens.background)),
        background: Some(Background::Color(ink)),
        border: token_border(tokens.text_primary, 1.0, radius::PILL),
        shadow: no_shadow(),
        snap: false,
    }
}

/// Text input: `surface` well, `text_secondary` placeholder, `divider_strong`
/// hairline, `focus_ring` while focused, `small` radius.
pub fn input_style(
    mode: ThemeMode,
) -> impl Fn(&Theme, InputStatus) -> text_input::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        let border = match status {
            InputStatus::Focused { .. } => token_border(tokens.focus_ring, 1.0, radius::SMALL),
            InputStatus::Active | InputStatus::Hovered | InputStatus::Disabled => {
                token_border(tokens.divider_strong, 1.0, radius::SMALL)
            }
        };
        text_input::Style {
            background: Background::Color(parse_hex(tokens.surface)),
            border,
            icon: parse_hex(tokens.text_secondary),
            placeholder: parse_hex(tokens.text_secondary),
            value: parse_hex(tokens.text_primary),
            selection: with_alpha(parse_hex(tokens.focus_ring), motion::HOVER_OPACITY),
        }
    }
}

/// Hairline separator in `divider_subtle`.
pub fn divider_subtle_style(mode: ThemeMode) -> impl Fn(&Theme) -> rule::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| rule::Style {
        color: parse_hex(tokens.divider_subtle),
        radius: radius::NONE.into(),
        fill_mode: FillMode::Full,
        snap: true,
    }
}

/// Structural separator in `divider_strong`.
pub fn divider_strong_style(mode: ThemeMode) -> impl Fn(&Theme) -> rule::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| rule::Style {
        color: parse_hex(tokens.divider_strong),
        radius: radius::NONE.into(),
        fill_mode: FillMode::Full,
        snap: true,
    }
}

/// Role fonts exposed beside the styles so views pair widget styles with the
/// bundled families without importing `theme::fonts` paths directly.
pub const FONT_UI: iced::font::Font = UI_FONT;
pub const FONT_UI_EMPHASIS: iced::font::Font = UI_FONT_SEMIBOLD;
pub const FONT_MONO: iced::font::Font = MONO_FONT;
pub const FONT_DISPLAY: iced::font::Font = DISPLAY_FONT;
pub const FONT_EDITORIAL: iced::font::Font = EDITORIAL_FONT;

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
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: Some(Background::Color(bg)),
        border: Border {
            color: divider,
            width: 0.0,
            radius: radius::NONE.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The modal dialog card itself (not the backdrop): `surface` on light,
/// `surface_raised` on dark, a `text_muted` hairline, radius `MEDIUM`.
pub fn modal_card_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let card_bg = parse_hex(if mode == ThemeMode::Light {
        tokens.surface
    } else {
        tokens.surface_raised
    });
    let border = parse_hex(tokens.text_muted);
    move |_| iced::widget::container::Style {
        text_color: Some(parse_hex(tokens.text_primary)),
        background: Some(Background::Color(card_bg)),
        border: Border {
            color: border,
            width: 1.0,
            radius: radius::MEDIUM.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The scrim behind a centered modal. Light mode dims with `text_display` at
/// 0.36 alpha; dark mode dims with `background` at 0.72 alpha so the shell
/// stays legible beneath the card.
pub fn modal_scrim_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let scrim = if mode == ThemeMode::Light {
        with_alpha(parse_hex(tokens.text_display), 0.36)
    } else {
        with_alpha(parse_hex(tokens.background), 0.72)
    };
    move |_| iced::widget::container::Style {
        text_color: Some(parse_hex(tokens.text_primary)),
        background: Some(Background::Color(scrim)),
        border: Border {
            color: parse_hex(tokens.divider_subtle),
            width: 0.0,
            radius: radius::NONE.into(),
        },
        shadow: no_shadow(),
        snap: false,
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
    move |_| iced::widget::container::Style {
        text_color: Some(parse_hex(tokens.text_primary)),
        background: Some(Background::Color(bg)),
        border: Border {
            color: border,
            width: 1.0,
            radius: radius::MEDIUM.into(),
        },
        shadow: no_shadow(),
        snap: false,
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

/// The lens ring of the geometric search icon: a 10.5x10.5 circle outline in
/// the given ink color. Built from plain containers so it renders identically
/// regardless of which font file is loaded (no Unicode glyph involved).
pub fn search_ring_style(
    ink: Color,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: None,
        border: Border {
            color: ink,
            width: 1.75,
            radius: radius::PILL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// A single handle pixel of the geometric search icon: a 2x2 filled square
/// dot at full opacity in the given ink color. The radius is `SMALL`, which
/// iced clamps to 1px at this footprint — a softly rounded dot.
pub fn search_handle_style(
    ink: Color,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: Some(Background::Color(ink)),
        border: Border {
            color: ink,
            width: 0.0,
            radius: radius::SMALL.into(),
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

/// The keyboard keycap badge (`ESC`, `⌘K`…): `surface` fill, `divider_strong`
/// hairline, radius `SMALL`, `text_muted` label.
pub fn keycap_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let (bg, border, ink) = (
        parse_hex(tokens.surface),
        parse_hex(tokens.divider_strong),
        parse_hex(tokens.text_muted),
    );
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: Some(Background::Color(bg)),
        border: Border {
            color: border,
            width: 1.0,
            radius: radius::SMALL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The borderless Spotlight text input inside modal headers: fully
/// transparent background, border, and focus ring (the surrounding card
/// provides the chrome), muted search icon, `text_secondary` placeholder.
pub fn borderless_input_style(
    mode: ThemeMode,
) -> impl Fn(&Theme, iced::widget::text_input::Status) -> iced::widget::text_input::Style + Copy + 'static
{
    let tokens = tokens_for(mode);
    let (value, placeholder, icon, selection) = (
        parse_hex(tokens.text_primary),
        parse_hex(tokens.text_secondary),
        parse_hex(tokens.text_muted),
        parse_hex(tokens.text_primary),
    );
    let no_border = Border {
        color: Color::TRANSPARENT,
        width: 0.0,
        radius: radius::NONE.into(),
    };
    move |_, _| iced::widget::text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: no_border,
        value,
        placeholder,
        selection,
        icon,
    }
}

/// Token button style for capture cards: `surface` fill (raised tier when
/// selected), `divider_subtle` hairline (brightening to `divider_strong` on
/// hover and when selected), radius `MEDIUM`, no shadow.
pub fn card_button_style(
    mode: ThemeMode,
    selected: bool,
) -> impl Fn(&Theme, iced::widget::button::Status) -> iced::widget::button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let fill = parse_hex(if selected {
        tokens.surface_raised
    } else {
        tokens.surface
    });
    let idle_border = parse_hex(tokens.divider_subtle);
    let strong_border = parse_hex(tokens.divider_strong);
    let ink = parse_hex(tokens.text_primary);
    move |_, status| {
        let emphasis = status_emphasis(status);
        iced::widget::button::Style {
            background: Some(Background::Color(with_alpha(fill, emphasis))),
            text_color: ink,
            border: Border {
                color: if selected || matches!(status, iced::widget::button::Status::Hovered) {
                    strong_border
                } else {
                    idle_border
                },
                width: 1.0,
                radius: radius::MEDIUM.into(),
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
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

/// The 16x16 checkbox outline: transparent (or `surface_raised` when
/// checked), `text_muted` hairline, radius `SMALL`, no shadow.
pub fn checkbox_box_style(
    mode: ThemeMode,
    checked: bool,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let border = parse_hex(tokens.text_muted);
    let fill = parse_hex(tokens.surface_raised);
    move |_| iced::widget::container::Style {
        text_color: Some(border),
        background: checked.then_some(Background::Color(fill)),
        border: Border {
            color: border,
            width: 1.5,
            radius: radius::SMALL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The centered 8x8 inner square of a checked checkbox: solid `text_muted`
/// fill, no border (its color only satisfies the iced non-transparent-color
/// invariant), radius `SMALL`, no shadow.
pub fn checkbox_inner_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let ink = parse_hex(tokens_for(mode).text_muted);
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: Some(Background::Color(ink)),
        border: Border {
            color: ink,
            width: 0.0,
            radius: radius::SMALL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// Clamp spring progress into `[0.0, 1.0]` for alpha/opacity derivations, so
/// a playful overshoot above `1.0` or undershoot below `0.0` never produces
/// alpha outside the valid `0.0..=1.0` range.
pub fn progress_clamped(progress: f32) -> f32 {
    progress.clamp(0.0, 1.0)
}

/// Clamp spring progress from below at `0.0` for layout lengths, so a spring
/// dipping below zero mid-retract never yields a negative width/height.
pub fn progress_non_negative(progress: f32) -> f32 {
    progress.max(0.0)
}

/// Linear interpolation between two token-derived colors at `t` (clamped to
/// `0.0..=1.0`). Both endpoints always come from the palette — never hex.
pub fn mix_colors(from: Color, to: Color, t: f32) -> Color {
    let t = progress_clamped(t);
    if t <= 0.0 {
        return from;
    }
    if t >= 1.0 {
        return to;
    }
    Color {
        r: from.r + (to.r - from.r) * t,
        g: from.g + (to.g - from.g) * t,
        b: from.b + (to.b - from.b) * t,
        a: from.a + (to.a - from.a) * t,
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
    let (base, base_alpha) = if mode == ThemeMode::Light {
        (parse_hex(tokens.text_display), 0.36)
    } else {
        (parse_hex(tokens.background), 0.72)
    };
    let alpha = base_alpha * progress_clamped(progress);
    move |_| iced::widget::container::Style {
        text_color: Some(parse_hex(tokens.text_primary)),
        background: Some(Background::Color(with_alpha(base, alpha))),
        border: Border {
            color: parse_hex(tokens.divider_subtle),
            width: 0.0,
            radius: radius::NONE.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The floating overlay drawer panel (sidebar overlay, animated drawers):
/// a `surface` fill — kept deliberately below the `surface_raised` tier so
/// hovered nav items inside the drawer still lift visibly against it — a
/// `divider_strong` hairline, radius `MEDIUM`, no shadow.
pub fn overlay_drawer_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let (bg, border, ink) = (
        parse_hex(tokens.surface),
        parse_hex(tokens.divider_strong),
        parse_hex(tokens.text_primary),
    );
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: Some(Background::Color(bg)),
        border: Border {
            color: border,
            width: 1.0,
            radius: radius::MEDIUM.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The outer frame of the geometric sidebar-panel icon: a transparent
/// rounded rectangle outline in the given ink. Built from a plain container
/// so no Unicode glyph is involved.
pub fn sidebar_icon_frame_style(
    ink: Color,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: None,
        border: Border {
            color: ink,
            width: 1.5,
            radius: radius::SMALL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The filled left column of the geometric sidebar-panel icon: a solid ink
/// bar with radius `SMALL`, no border beyond its own fill edge.
pub fn sidebar_icon_bar_style(
    ink: Color,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: Some(Background::Color(ink)),
        border: Border {
            color: ink,
            width: 0.0,
            radius: radius::SMALL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// Crisp rectangular frame of the Dock/Undock icon: a 1px ink outline with
/// radius `NONE`, no fill, no shadow.
pub fn dock_icon_frame_style(
    ink: Color,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: None,
        border: Border {
            color: ink,
            width: 1.0,
            radius: radius::NONE.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The left pane of the Dock/Undock icon (radius `NONE`, no shadow):
/// `filled = true` renders the solid ink pane of the Docked state,
/// `filled = false` the outlined 1px hairline pane of the Undocked state.
pub fn dock_icon_pane_style(
    ink: Color,
    filled: bool,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: filled.then_some(Background::Color(ink)),
        border: Border {
            color: ink,
            width: if filled { 0.0 } else { 1.0 },
            radius: radius::NONE.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The checkbox outline during a spring check animation: the `surface_raised`
/// fill fades in proportionally to (clamped) progress while the `text_muted`
/// hairline stays constant. At `progress = 1.0` it is exactly
/// [`checkbox_box_style`] with `checked = true`; at `0.0` (or any negative
/// dip) it is exactly the unchecked style. Radius `SMALL`, no shadow.
pub fn checkbox_box_animated_style(
    mode: ThemeMode,
    progress: f32,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let p = progress_clamped(progress);
    let border = parse_hex(tokens.text_muted);
    let fill = with_alpha(parse_hex(tokens.surface_raised), p);
    move |_| iced::widget::container::Style {
        text_color: Some(border),
        background: (p > 0.0).then_some(Background::Color(fill)),
        border: Border {
            color: border,
            width: 1.5,
            radius: radius::SMALL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The inner check square during a spring check animation: solid
/// `text_muted` ink whose alpha rises with clamped progress. At `1.0` it is
/// exactly [`checkbox_inner_style`]; at `0.0` the ink is fully transparent
/// (the non-transparent-color invariant still satisfied by the border).
/// Radius `SMALL`, no shadow.
pub fn checkbox_inner_animated_style(
    mode: ThemeMode,
    progress: f32,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let ink = parse_hex(tokens_for(mode).text_muted);
    let fill = with_alpha(ink, progress_clamped(progress));
    move |_| iced::widget::container::Style {
        text_color: Some(ink),
        background: Some(Background::Color(fill)),
        border: Border {
            color: ink,
            width: 0.0,
            radius: radius::SMALL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The pill track of the spring-animated monochrome toggle: color and border
/// interpolate along the `background -> text_primary` monochrome axis with
/// clamped progress, so `progress = 0.0` reproduces the off-state toggler
/// well (outline on `background`) and `1.0` reproduces the inverted on-state
/// fill exactly. Overshoot stays clamped inside the palette. Radius `PILL`,
/// no shadow.
pub fn animated_toggle_track_style(
    mode: ThemeMode,
    progress: f32,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let p = progress_clamped(progress);
    let off_fill = parse_hex(tokens.background);
    let on_fill = parse_hex(tokens.text_primary);
    let fill = mix_colors(off_fill, on_fill, p);
    let border = mix_colors(parse_hex(tokens.divider_strong), on_fill, p);
    move |_| iced::widget::container::Style {
        text_color: Some(parse_hex(tokens.text_primary)),
        background: Some(Background::Color(fill)),
        border: Border {
            color: border,
            width: 1.0,
            radius: radius::PILL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// The knob of the spring-animated monochrome toggle: interpolates along the
/// inverted `text_primary -> background` axis so the knob stays legible on
/// the track at every progress value. Overshoot stays clamped inside the
/// palette. Radius `PILL`, no shadow.
pub fn animated_toggle_knob_style(
    mode: ThemeMode,
    progress: f32,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let p = progress_clamped(progress);
    let off_knob = parse_hex(tokens.text_primary);
    let on_knob = parse_hex(tokens.background);
    let fill = mix_colors(off_knob, on_knob, p);
    move |_| iced::widget::container::Style {
        text_color: Some(parse_hex(tokens.text_primary)),
        background: Some(Background::Color(fill)),
        border: Border {
            color: fill,
            width: 0.0,
            radius: radius::PILL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

/// Shared disabled alpha for inert controls (the disabled-control rule:
/// 0.5 alpha, no hover emphasis).
const DISABLED_ALPHA: f32 = 0.5;

/// Dims an already-built container style to the shared disabled alpha.
fn dimmed_container_style(style: iced::widget::container::Style) -> iced::widget::container::Style {
    let iced::widget::container::Style {
        text_color,
        background,
        border,
        shadow,
        snap,
    } = style;
    iced::widget::container::Style {
        text_color: text_color.map(|color| with_alpha(color, DISABLED_ALPHA)),
        background: background.map(|background| match background {
            Background::Color(color) => Background::Color(with_alpha(color, DISABLED_ALPHA)),
            other => other,
        }),
        border: Border {
            color: with_alpha(border.color, DISABLED_ALPHA),
            ..border
        },
        shadow,
        snap,
    }
}

/// The inert variant of [`animated_toggle_track_style`]: identical colors at
/// the shared 0.5 disabled alpha.
pub fn animated_toggle_track_dimmed_style(
    mode: ThemeMode,
    progress: f32,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let base = animated_toggle_track_style(mode, progress);
    move |theme| dimmed_container_style(base(theme))
}

/// The inert variant of [`animated_toggle_knob_style`]: identical colors at
/// the shared 0.5 disabled alpha.
pub fn animated_toggle_knob_dimmed_style(
    mode: ThemeMode,
    progress: f32,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let base = animated_toggle_knob_style(mode, progress);
    move |theme| dimmed_container_style(base(theme))
}

/// Sleek 6px monochrome scrollbar geometry shared across workspace views,
/// the Detail Inspector, and the Spotlight results list.
pub fn thin_scrollbar() -> Scrollbar {
    Scrollbar::new().width(6.0).scroller_width(6.0).margin(2.0)
}

/// Token-derived monochrome scrollbar style: transparent rail so no dark bar
/// clashes with `surface_raised` panels (such as the Detail Inspector), and a
/// pill thumb whose contrast reads cleanly on `background`, `surface`, and
/// `surface_raised` alike. Active uses muted ink (`text_muted` at 0.7 alpha),
/// hovered lifts to `text_secondary`, and dragged inverts to `text_primary` —
/// never decorative red accent, zero shadows.
pub fn scrollable_style(
    mode: ThemeMode,
) -> impl Fn(&Theme, ScrollStatus) -> scrollable::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let active_thumb = with_alpha(parse_hex(tokens.text_muted), 0.7);
    let hovered_thumb = parse_hex(tokens.text_secondary);
    let dragged_thumb = parse_hex(tokens.text_primary);
    let auto_scroll_bg = with_alpha(parse_hex(tokens.surface), 0.9);
    let auto_scroll_ink = parse_hex(tokens.text_primary);

    move |_, status| {
        let rail_for = |thumb: Color| Rail {
            background: None,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: radius::PILL.into(),
            },
            scroller: Scroller {
                background: Background::Color(thumb),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: radius::PILL.into(),
                },
            },
        };

        let (v_thumb, h_thumb) = match status {
            ScrollStatus::Active { .. } => (active_thumb, active_thumb),
            ScrollStatus::Hovered {
                is_vertical_scrollbar_hovered,
                is_horizontal_scrollbar_hovered,
                ..
            } => (
                if is_vertical_scrollbar_hovered {
                    hovered_thumb
                } else {
                    active_thumb
                },
                if is_horizontal_scrollbar_hovered {
                    hovered_thumb
                } else {
                    active_thumb
                },
            ),
            ScrollStatus::Dragged {
                is_vertical_scrollbar_dragged,
                is_horizontal_scrollbar_dragged,
                ..
            } => (
                if is_vertical_scrollbar_dragged {
                    dragged_thumb
                } else {
                    active_thumb
                },
                if is_horizontal_scrollbar_dragged {
                    dragged_thumb
                } else {
                    active_thumb
                },
            ),
        };

        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: rail_for(v_thumb),
            horizontal_rail: rail_for(h_thumb),
            gap: None,
            auto_scroll: AutoScroll {
                background: Background::Color(auto_scroll_bg),
                border: Border {
                    color: auto_scroll_ink,
                    width: 1.0,
                    radius: radius::PILL.into(),
                },
                shadow: no_shadow(),
                icon: auto_scroll_ink,
            },
        }
    }
}

/// Theme-inferred wrapper over [`scrollable_style`] for helpers such as
/// `scroll_body` that do not carry an explicit [`ThemeMode`] parameter.
pub fn scrollable_style_from_theme(theme: &Theme, status: ScrollStatus) -> scrollable::Style {
    let mode = if theme.extended_palette().is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    scrollable_style(mode)(theme, status)
}

/// Pick list field chrome: `surface` fill, 1px `divider_strong` hairline
/// (`small` radius), `text_primary` value / `text_muted` placeholder /
/// `text_secondary` handle. Hovered or open lifts the hairline to
/// `text_muted`. Token-derived, zero shadows (the field style carries none).
pub fn pick_list_style(
    mode: ThemeMode,
) -> impl Fn(&Theme, PickListStatus) -> PickListStyle + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_, status| {
        let border_hex = match status {
            PickListStatus::Active => tokens.divider_strong,
            PickListStatus::Hovered | PickListStatus::Opened { .. } => tokens.text_muted,
        };
        PickListStyle {
            text_color: parse_hex(tokens.text_primary),
            placeholder_color: parse_hex(tokens.text_muted),
            handle_color: parse_hex(tokens.text_secondary),
            background: Background::Color(parse_hex(tokens.surface)),
            border: token_border(border_hex, 1.0, radius::SMALL),
        }
    }
}

/// Dropdown menu of a [`pick_list_style`] field: flat `surface` panel with a
/// 1px `divider_strong` hairline, `text_secondary` option copy, and the
/// selected option marked by a `surface_raised` fill with `text_primary`
/// ink — never the red accent, and zero shadows per the design system.
pub fn pick_list_menu_style(mode: ThemeMode) -> impl Fn(&Theme) -> MenuStyle + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| MenuStyle {
        background: Background::Color(parse_hex(tokens.surface)),
        border: token_border(tokens.divider_strong, 1.0, radius::SMALL),
        text_color: parse_hex(tokens.text_secondary),
        selected_text_color: parse_hex(tokens.text_primary),
        selected_background: Background::Color(parse_hex(tokens.surface_raised)),
        shadow: no_shadow(),
    }
}

/// 1.5px-outlined open container used as the Trash icon's bin body: no
/// background, ink hairline, `small` radius, zero shadows.
pub fn icon_bin_body_style(ink: Color) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    move |_| container::Style {
        text_color: Some(ink),
        background: None,
        border: Border {
            color: ink,
            width: 1.5,
            radius: radius::SMALL.into(),
        },
        shadow: no_shadow(),
        snap: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::theme_for;
    use crate::ui::theme::{DARK_TOKENS, LIGHT_TOKENS};

    fn hex(token: &'static str) -> Color {
        parse_hex(token)
    }

    #[test]
    fn panel_styles_derive_100_percent_from_tokens() {
        let light = theme_for(ThemeMode::Light);
        let panel = surface_panel(ThemeMode::Light)(&light);
        assert_eq!(panel.background, Some(Background::Color(hex("#FFFFFF"))));
        assert_eq!(panel.text_color, Some(hex("#1C1C1C")));
        assert_eq!(panel.border.color, hex("#E2E2E2"));
        assert_eq!(panel.border.width, 1.0);

        let raised = surface_raised_panel(ThemeMode::Dark)(&theme_for(ThemeMode::Dark));
        assert_eq!(raised.background, Some(Background::Color(hex("#242424"))));
        assert_eq!(raised.border.color, hex("#3D3D3D"));
    }

    #[test]
    fn button_styles_are_token_derived_and_shadowless() {
        let light = theme_for(ThemeMode::Light);
        let primary = primary_button(ThemeMode::Light)(&light, ButtonStatus::Active);
        // Monochrome inversion: fill `text_primary`, label `background`,
        // `text_primary` border — never the red `accent` token.
        assert_eq!(primary.background, Some(Background::Color(hex("#1C1C1C"))));
        assert_eq!(primary.text_color, hex("#F2F2F2"));
        assert_eq!(primary.border.color, hex("#1C1C1C"));
        assert_ne!(primary.background, Some(Background::Color(hex("#D71921"))));
        assert_ne!(primary.text_color, hex("#D71921"));

        let dark = theme_for(ThemeMode::Dark);
        let dark_primary = primary_button(ThemeMode::Dark)(&dark, ButtonStatus::Active);
        assert_eq!(
            dark_primary.background,
            Some(Background::Color(hex("#EDEDED")))
        );
        assert_eq!(dark_primary.text_color, hex("#111111"));

        let hovered = primary_button(ThemeMode::Light)(&light, ButtonStatus::Hovered);
        let base = hex("#1C1C1C");
        assert_eq!(
            hovered.background,
            Some(Background::Color(with_alpha(base, motion::HOVER_OPACITY)))
        );
        let Background::Color(hover) = hovered.background.unwrap() else {
            panic!("primary hover style must have a solid background");
        };
        assert!((hover.a - base.a * 0.8).abs() < 1e-6);

        let destructive =
            destructive_button(ThemeMode::Dark)(&theme_for(ThemeMode::Dark), ButtonStatus::Active);
        assert_eq!(
            destructive.background,
            Some(Background::Color(hex("#FF4438")))
        );

        for style in [
            primary,
            secondary_button(ThemeMode::Light)(&light, ButtonStatus::Active),
            ghost_button(ThemeMode::Light)(&light, ButtonStatus::Active),
            destructive,
        ] {
            assert_eq!(style.shadow.color, Color::TRANSPARENT);
            assert_eq!(style.shadow.blur_radius, 0.0);
        }
    }

    #[test]
    fn quiet_button_is_muted_borderless_and_shadowless() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let idle = quiet_button(mode)(&theme, ButtonStatus::Active);
            assert_eq!(idle.background, None);
            assert_eq!(idle.text_color, hex(tokens.text_muted));
            assert_eq!(idle.border.width, 0.0);
            assert_eq!(idle.border.radius, radius::SMALL.into());
            assert_eq!(idle.shadow, no_shadow());
            assert_ne!(idle.background, Some(Background::Color(hex(tokens.error))));

            let hovered = quiet_button(mode)(&theme, ButtonStatus::Hovered);
            assert_eq!(
                hovered.background,
                Some(Background::Color(hex(tokens.surface_raised)))
            );
            let hover_ink = hovered.text_color;
            assert_eq!(
                Color {
                    a: 1.0,
                    ..hover_ink
                },
                hex(tokens.text_muted)
            );
            assert!((hover_ink.a - hex(tokens.text_muted).a * motion::HOVER_OPACITY).abs() < 1e-6);

            let disabled = quiet_button(mode)(&theme, ButtonStatus::Disabled);
            assert!((disabled.text_color.a - 0.5).abs() < 1e-6);
            assert_eq!(disabled.background, None);
        }
    }

    #[test]
    fn disabled_fill_buttons_render_at_half_opacity_without_hover() {
        let light = theme_for(ThemeMode::Light);
        let disabled = primary_button(ThemeMode::Light)(&light, ButtonStatus::Disabled);
        let Background::Color(bg) = disabled.background.unwrap() else {
            panic!("disabled primary style must have a solid background");
        };
        assert!((bg.a - 0.5).abs() < 1e-6);
        assert!((disabled.text_color.a - 0.5).abs() < 1e-6);
        assert!((disabled.border.color.a - 0.5).abs() < 1e-6);
        // Same rgb as the active base, only dimmed — no hover emphasis.
        assert_eq!(Color { a: 1.0, ..bg }, hex("#1C1C1C"));

        let destructive_disabled =
            destructive_button(ThemeMode::Light)(&light, ButtonStatus::Disabled);
        assert!((destructive_disabled.text_color.a - 0.5).abs() < 1e-6);
        let Background::Color(destructive_bg) = destructive_disabled.background.unwrap() else {
            panic!("disabled destructive style must have a solid background");
        };
        assert!((destructive_bg.a - 0.5).abs() < 1e-6);
    }

    #[test]
    fn chip_and_input_styles_follow_tokens() {
        let light = theme_for(ThemeMode::Light);
        let chip = chip_style(ThemeMode::Light)(&light);
        assert_eq!(chip.background, Some(Background::Color(hex("#EAEAEA"))));

        let idle = input_style(ThemeMode::Light)(&light, InputStatus::Active);
        assert_eq!(idle.border.color, hex("#CCCCCC"));
        // The well sits on `surface`, not the page `background`; the
        // placeholder uses `text_secondary` so it stays legible in Dark.
        let tokens = tokens_for(ThemeMode::Light);
        assert_eq!(idle.background, Background::Color(hex(tokens.surface)));
        assert_eq!(idle.placeholder, hex(tokens.text_secondary));

        let focused =
            input_style(ThemeMode::Light)(&light, InputStatus::Focused { is_hovered: false });
        assert_eq!(focused.border.color, hex("#2563EB"));
    }

    #[test]
    fn dividers_use_the_two_divider_tokens_only() {
        let light = theme_for(ThemeMode::Light);
        assert_eq!(
            divider_subtle_style(ThemeMode::Light)(&light).color,
            hex("#E2E2E2")
        );
        assert_eq!(
            divider_strong_style(ThemeMode::Light)(&light).color,
            hex("#CCCCCC")
        );
        assert_eq!(
            divider_subtle_style(ThemeMode::Dark)(&theme_for(ThemeMode::Dark)).color,
            hex("#2A2A2A")
        );
    }

    #[test]
    fn no_style_ever_carries_a_shadow() {
        let light = theme_for(ThemeMode::Light);
        assert_eq!(surface_panel(ThemeMode::Light)(&light).shadow, no_shadow());
        assert_eq!(chip_style(ThemeMode::Light)(&light).shadow, no_shadow());
        assert_eq!(
            primary_button(ThemeMode::Light)(&light, ButtonStatus::Pressed).shadow,
            no_shadow()
        );
        assert_eq!(LIGHT_TOKENS.background, "#F2F2F2");
    }

    #[test]
    fn modal_scrim_and_card_follow_the_two_mode_contract() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let scrim = modal_scrim_style(mode)(&theme);
            assert_eq!(scrim.shadow, no_shadow());
            assert_eq!(scrim.border.radius, radius::NONE.into());
            let card = modal_card_style(mode)(&theme);
            assert_eq!(card.border.color, hex(tokens.text_muted));
            assert_eq!(card.border.width, 1.0);
            assert_eq!(card.border.radius, radius::MEDIUM.into());
            assert_eq!(card.shadow, no_shadow());
        }
        let light = theme_for(ThemeMode::Light);
        assert_eq!(
            modal_scrim_style(ThemeMode::Light)(&light).background,
            Some(Background::Color(with_alpha(
                hex(LIGHT_TOKENS.text_display),
                0.36
            )))
        );
        assert_eq!(
            modal_card_style(ThemeMode::Light)(&light).background,
            Some(Background::Color(hex(LIGHT_TOKENS.surface)))
        );
        let dark = theme_for(ThemeMode::Dark);
        assert_eq!(
            modal_scrim_style(ThemeMode::Dark)(&dark).background,
            Some(Background::Color(with_alpha(
                hex(DARK_TOKENS.background),
                0.72
            )))
        );
        assert_eq!(
            modal_card_style(ThemeMode::Dark)(&dark).background,
            Some(Background::Color(hex(DARK_TOKENS.surface_raised)))
        );
    }

    #[test]
    fn shell_and_media_frame_styles_are_token_derived_and_shadowless() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let shell = shell_panel_style(mode)(&theme);
            assert_eq!(
                shell.background,
                Some(Background::Color(hex(tokens.background)))
            );
            assert_eq!(shell.text_color, Some(hex(tokens.text_primary)));
            assert_eq!(shell.border.color, hex(tokens.divider_subtle));
            assert_eq!(shell.border.radius, radius::NONE.into());
            assert_eq!(shell.shadow, no_shadow());

            let frame = media_frame_style(mode)(&theme);
            assert_eq!(
                frame.background,
                Some(Background::Color(hex(tokens.surface)))
            );
            assert_eq!(frame.border.color, hex(tokens.divider_strong));
            assert_eq!(frame.border.width, 1.0);
            assert_eq!(frame.border.radius, radius::MEDIUM.into());
            assert_eq!(frame.shadow, no_shadow());
        }
    }

    #[test]
    fn card_and_list_row_styles_track_selection_and_hover() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let idle = card_button_style(mode, false)(&theme, ButtonStatus::Active);
            assert_eq!(
                idle.background,
                Some(Background::Color(hex(tokens.surface)))
            );
            assert_eq!(idle.border.color, hex(tokens.divider_subtle));
            assert_eq!(idle.border.radius, radius::MEDIUM.into());
            let selected = card_button_style(mode, true)(&theme, ButtonStatus::Active);
            assert_eq!(
                selected.background,
                Some(Background::Color(hex(tokens.surface_raised)))
            );
            assert_eq!(selected.border.color, hex(tokens.divider_strong));
            assert_eq!(selected.shadow, no_shadow());
            assert_ne!(
                selected.background,
                Some(Background::Color(hex(tokens.error)))
            );

            let row = list_row_button_style(mode, false)(&theme, ButtonStatus::Active);
            assert_eq!(row.background, None);
            assert_eq!(row.border.width, 0.0);
            assert_eq!(row.border.radius, radius::SMALL.into());
            let row_selected = list_row_button_style(mode, true)(&theme, ButtonStatus::Active);
            assert_eq!(row_selected.border.width, 1.0);
            assert_eq!(row_selected.border.color, hex(tokens.text_muted));
            assert_eq!(
                row_selected.background,
                Some(Background::Color(hex(tokens.surface_raised)))
            );
            let row_hovered = list_row_button_style(mode, false)(&theme, ButtonStatus::Hovered);
            assert_eq!(row_hovered.border.width, 0.0);
            let Background::Color(hover_bg) = row_hovered.background.unwrap() else {
                panic!("hovered list row must show a dimmed raised fill");
            };
            assert!((hover_bg.a - motion::HOVER_OPACITY).abs() < 1e-6);
            assert_eq!(row_hovered.shadow, no_shadow());
        }
    }

    #[test]
    fn checkbox_styles_are_monochrome_and_token_derived() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let unchecked = checkbox_box_style(mode, false)(&theme);
            assert_eq!(unchecked.background, None);
            assert_eq!(unchecked.border.color, hex(tokens.text_muted));
            assert_eq!(unchecked.border.width, 1.5);
            assert_eq!(unchecked.border.radius, radius::SMALL.into());
            let checked = checkbox_box_style(mode, true)(&theme);
            assert_eq!(
                checked.background,
                Some(Background::Color(hex(tokens.surface_raised)))
            );
            let inner = checkbox_inner_style(mode)(&theme);
            assert_eq!(
                inner.background,
                Some(Background::Color(hex(tokens.text_muted)))
            );
            assert_eq!(inner.border.width, 0.0);
            assert_eq!(inner.border.radius, radius::SMALL.into());
            for style in [unchecked, checked, inner] {
                assert_eq!(style.shadow, no_shadow());
                assert_ne!(style.background, Some(Background::Color(hex(tokens.error))));
            }
        }
    }

    #[test]
    fn transparent_chip_and_borderless_input_hide_all_chrome() {
        let light = theme_for(ThemeMode::Light);
        let transparent = transparent_button_style()(&light, ButtonStatus::Active);
        assert_eq!(transparent.background, None);
        assert_eq!(transparent.text_color, Color::TRANSPARENT);
        assert_eq!(transparent.border.width, 0.0);
        assert_eq!(transparent.border.radius, radius::NONE.into());
        assert_eq!(transparent.shadow, no_shadow());

        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let idle = borderless_input_style(mode)(&theme, InputStatus::Active);
            assert_eq!(idle.background, Background::Color(Color::TRANSPARENT));
            assert_eq!(idle.border.width, 0.0);
            assert_eq!(idle.border.color, Color::TRANSPARENT);
            assert_eq!(idle.border.radius, radius::NONE.into());
            let focused =
                borderless_input_style(mode)(&theme, InputStatus::Focused { is_hovered: false });
            assert_eq!(focused.border.width, 0.0);
            assert_eq!(focused.icon, hex(tokens.text_muted));
            assert_eq!(focused.value, hex(tokens.text_primary));
            assert_eq!(focused.placeholder, hex(tokens.text_secondary));
        }
    }

    #[test]
    fn search_icon_keycap_and_search_button_styles_use_the_radius_scale() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let ink = hex(tokens.text_secondary);

            let ring = search_ring_style(ink)(&theme);
            assert_eq!(ring.border.width, 1.75);
            assert_eq!(ring.border.color, ink);
            assert_eq!(ring.border.radius, radius::PILL.into());
            assert_eq!(ring.background, None);
            let handle = search_handle_style(ink)(&theme);
            assert_eq!(handle.background, Some(Background::Color(ink)));
            assert_eq!(handle.border.radius, radius::SMALL.into());

            let idle = search_action_button_style(mode, false)(&theme, ButtonStatus::Active);
            assert_eq!(
                idle.background,
                Some(Background::Color(hex(tokens.surface)))
            );
            assert_eq!(idle.border.color, hex(tokens.divider_strong));
            assert_eq!(idle.border.radius, radius::SMALL.into());
            let idle_hovered =
                search_action_button_style(mode, false)(&theme, ButtonStatus::Hovered);
            assert_eq!(
                idle_hovered.background,
                Some(Background::Color(hex(tokens.surface_raised)))
            );
            let active = search_action_button_style(mode, true)(&theme, ButtonStatus::Active);
            assert_eq!(active.border.color, hex(tokens.text_muted));
            assert_eq!(
                active.background,
                Some(Background::Color(hex(tokens.surface_raised)))
            );
            assert_eq!(active.text_color, hex(tokens.text_primary));
            let active_hovered =
                search_action_button_style(mode, true)(&theme, ButtonStatus::Hovered);
            assert!((active_hovered.text_color.a - motion::HOVER_OPACITY).abs() < 1e-6);

            let keycap = keycap_style(mode)(&theme);
            assert_eq!(
                keycap.background,
                Some(Background::Color(hex(tokens.surface)))
            );
            assert_eq!(keycap.border.color, hex(tokens.divider_strong));
            assert_eq!(keycap.border.radius, radius::SMALL.into());
            assert_eq!(keycap.text_color, Some(hex(tokens.text_muted)));
            for style in [ring, handle, keycap] {
                assert_eq!(style.shadow, no_shadow());
            }
            assert_eq!(idle.shadow, no_shadow());
            assert_eq!(active.shadow, no_shadow());
        }
    }

    #[test]
    fn progress_clamps_keep_lengths_and_alpha_in_valid_ranges() {
        assert_eq!(progress_clamped(-0.05), 0.0);
        assert_eq!(progress_clamped(0.5), 0.5);
        assert_eq!(progress_clamped(1.0), 1.0);
        assert_eq!(progress_clamped(1.05), 1.0);
        assert_eq!(progress_non_negative(-0.05), 0.0);
        assert_eq!(progress_non_negative(1.05), 1.05);
        // mix_colors endpoints are exact and it clamps t.
        let a = Color::from_rgb(0.2, 0.4, 0.6);
        let b = Color::from_rgb(0.8, 0.0, 1.0);
        assert_eq!(mix_colors(a, b, 0.0), a);
        assert_eq!(mix_colors(a, b, 1.0), b);
        assert_eq!(mix_colors(a, b, 1.05), b);
        assert_eq!(mix_colors(a, b, -0.05), a);
        let mid = mix_colors(a, b, 0.5);
        assert!((mid.r - 0.5).abs() < 1e-6 && (mid.g - 0.2).abs() < 1e-6);
    }

    #[test]
    fn animated_scrim_scales_alpha_and_clamps_overshoot() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let base = if mode == ThemeMode::Light {
                hex(tokens.text_display)
            } else {
                hex(tokens.background)
            };
            let base_alpha = if mode == ThemeMode::Light { 0.36 } else { 0.72 };

            let at_zero = modal_scrim_alpha_style(mode, 0.0)(&theme);
            let Background::Color(zero) = at_zero.background.unwrap() else {
                panic!("animated scrim must always carry a background");
            };
            assert_eq!(zero.a, 0.0);
            assert_eq!(Color { a: 1.0, ..zero }, base);

            let at_half = modal_scrim_alpha_style(mode, 0.5)(&theme);
            let Background::Color(half) = at_half.background.unwrap() else {
                unreachable!()
            };
            assert!((half.a - base_alpha * 0.5).abs() < 1e-6);

            // progress = 1.0 reproduces the static modal_scrim_style exactly.
            assert_eq!(
                modal_scrim_alpha_style(mode, 1.0)(&theme).background,
                modal_scrim_style(mode)(&theme).background
            );
            // Overshoot and undershoot stay clamped inside 0.0..=1.0.
            let over = modal_scrim_alpha_style(mode, 1.05)(&theme);
            let under = modal_scrim_alpha_style(mode, -0.05)(&theme);
            let Background::Color(over_c) = over.background.unwrap() else {
                unreachable!()
            };
            let Background::Color(under_c) = under.background.unwrap() else {
                unreachable!()
            };
            assert_eq!(over_c.a, base_alpha);
            assert_eq!(under_c.a, 0.0);
            assert_eq!(at_zero.shadow, no_shadow());
            assert_eq!(over.border.radius, radius::NONE.into());
        }
    }

    #[test]
    fn overlay_drawer_and_icon_styles_are_token_derived_and_shadowless() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let drawer = overlay_drawer_style(mode)(&theme);
            assert_eq!(
                drawer.background,
                Some(Background::Color(hex(tokens.surface)))
            );
            // Hovered nav items lift to `surface_raised` inside the drawer, so
            // the drawer fill must stay on the lower `surface` tier: identical
            // fills would make the hover semi-highlight invisible when undocked.
            assert_ne!(
                drawer.background,
                Some(Background::Color(hex(tokens.surface_raised)))
            );
            assert_eq!(drawer.border.color, hex(tokens.divider_strong));
            assert_eq!(drawer.border.width, 1.0);
            assert_eq!(drawer.border.radius, radius::MEDIUM.into());
            assert_eq!(drawer.shadow, no_shadow());

            let ink = hex(tokens.text_secondary);
            let frame = sidebar_icon_frame_style(ink)(&theme);
            assert_eq!(frame.background, None);
            assert_eq!(frame.border.color, ink);
            assert_eq!(frame.border.width, 1.5);
            assert_eq!(frame.border.radius, radius::SMALL.into());
            let bar = sidebar_icon_bar_style(ink)(&theme);
            assert_eq!(bar.background, Some(Background::Color(ink)));
            assert_eq!(bar.border.radius, radius::SMALL.into());
            let head = dock_icon_frame_style(ink)(&theme);
            assert_eq!(head.background, None);
            assert_eq!(head.border.width, 1.0);
            assert_eq!(head.border.radius, radius::NONE.into());
            let pane_on = dock_icon_pane_style(ink, true)(&theme);
            assert_eq!(pane_on.background, Some(Background::Color(ink)));
            assert_eq!(pane_on.border.width, 0.0);
            assert_eq!(pane_on.border.radius, radius::NONE.into());
            let pane_off = dock_icon_pane_style(ink, false)(&theme);
            assert_eq!(pane_off.background, None);
            assert_eq!(pane_off.border.width, 1.0);
            assert_eq!(pane_off.border.radius, radius::NONE.into());
            for style in [drawer, frame, bar, head, pane_on, pane_off] {
                assert_eq!(style.shadow, no_shadow());
                assert_ne!(style.background, Some(Background::Color(hex(tokens.error))));
            }
        }
    }

    #[test]
    fn execute_button_is_essential_yellow_across_all_modes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let active = execute_button(mode)(&theme, ButtonStatus::Active);
            assert_eq!(
                active.background,
                Some(Background::Color(hex(tokens.essential_yellow)))
            );
            assert_eq!(active.text_color, hex(tokens.essential_yellow_ink));
            assert_eq!(active.border.color, hex(tokens.essential_yellow));
            assert_eq!(active.border.width, 1.0);
            assert_eq!(active.border.radius, radius::SMALL.into());
            assert_eq!(active.shadow, no_shadow());

            // Hover fades fill, text, and matched border to the shared 0.8
            // emphasis; disabled renders at 0.5 alpha with zero shadow.
            let hovered = execute_button(mode)(&theme, ButtonStatus::Hovered);
            let Background::Color(hover_fill) = hovered.background.unwrap() else {
                unreachable!()
            };
            assert!((hover_fill.a - motion::HOVER_OPACITY).abs() < 1e-6);
            assert_eq!(hovered.border.color, hover_fill);
            assert!((hovered.text_color.a - motion::HOVER_OPACITY).abs() < 1e-6);

            let disabled = execute_button(mode)(&theme, ButtonStatus::Disabled);
            let Background::Color(disabled_fill) = disabled.background.unwrap() else {
                unreachable!()
            };
            assert!((disabled_fill.a - 0.5).abs() < 1e-6);
            assert_eq!(disabled.shadow, no_shadow());
        }
    }

    #[test]
    fn ai_badge_and_dot_styles_use_the_essential_yellow_tiers() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let badge = ai_badge_style(mode)(&theme);
            assert_eq!(
                badge.background,
                Some(Background::Color(hex(tokens.essential_yellow_surface)))
            );
            assert_eq!(badge.border.color, hex(tokens.essential_yellow_text));
            assert_eq!(badge.border.width, 1.0);
            assert_eq!(badge.border.radius, radius::PILL.into());
            assert_eq!(badge.text_color, Some(hex(tokens.essential_yellow_text)));
            assert_eq!(badge.shadow, no_shadow());

            let dot = ai_dot_style(mode)(&theme);
            assert_eq!(
                dot.background,
                Some(Background::Color(hex(tokens.essential_yellow)))
            );
            assert_eq!(dot.border.width, 0.0);
            assert_eq!(dot.border.radius, radius::PILL.into());
            assert_eq!(dot.shadow, no_shadow());
        }
    }

    #[test]
    fn animated_checkbox_styles_match_the_static_endpoints_and_clamp() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            // Endpoints reproduce the static styles exactly.
            assert_eq!(
                checkbox_box_animated_style(mode, 0.0)(&theme).background,
                checkbox_box_style(mode, false)(&theme).background
            );
            assert_eq!(
                checkbox_box_animated_style(mode, 1.0)(&theme).background,
                checkbox_box_style(mode, true)(&theme).background
            );
            assert_eq!(
                checkbox_inner_animated_style(mode, 1.0)(&theme).background,
                checkbox_inner_style(mode)(&theme).background
            );
            // Overshoot/undershoot clamp: 1.05 behaves like 1.0, -0.05 like 0.0.
            let over = checkbox_box_animated_style(mode, 1.05)(&theme);
            let under = checkbox_box_animated_style(mode, -0.05)(&theme);
            assert_eq!(
                over.background,
                checkbox_box_style(mode, true)(&theme).background
            );
            assert_eq!(under.background, None);

            // Mid progress fades the fill in proportionally, alpha never < 0.
            let mid = checkbox_box_animated_style(mode, 0.5)(&theme);
            let Background::Color(mid_bg) = mid.background.unwrap() else {
                panic!("mid-progress checkbox must show a partial fill");
            };
            assert!((mid_bg.a - hex(tokens.surface_raised).a * 0.5).abs() < 1e-6);
            let inner = checkbox_inner_animated_style(mode, 0.5)(&theme);
            let Background::Color(inner_bg) = inner.background.unwrap() else {
                unreachable!()
            };
            assert!((inner_bg.a - hex(tokens.text_muted).a * 0.5).abs() < 1e-6);

            for style in [
                checkbox_box_animated_style(mode, 0.0)(&theme),
                mid,
                over,
                inner,
            ] {
                assert_eq!(style.shadow, no_shadow());
                assert_eq!(style.border.radius, radius::SMALL.into());
                assert_ne!(style.background, Some(Background::Color(hex(tokens.error))));
            }
        }
    }

    #[test]
    fn animated_toggle_styles_interpolate_the_monochrome_axis() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let off_fill = hex(tokens.background);
            let on_fill = hex(tokens.text_primary);

            let off = animated_toggle_track_style(mode, 0.0)(&theme);
            assert_eq!(off.background, Some(Background::Color(off_fill)));
            assert_eq!(off.border.color, hex(tokens.divider_strong));
            assert_eq!(off.border.radius, radius::PILL.into());
            let on = animated_toggle_track_style(mode, 1.0)(&theme);
            assert_eq!(on.background, Some(Background::Color(on_fill)));
            assert_eq!(on.border.color, on_fill);

            let off_knob = animated_toggle_knob_style(mode, 0.0)(&theme);
            assert_eq!(off_knob.background, Some(Background::Color(on_fill)));
            let on_knob = animated_toggle_knob_style(mode, 1.0)(&theme);
            assert_eq!(on_knob.background, Some(Background::Color(off_fill)));

            let mid = animated_toggle_track_style(mode, 0.5)(&theme);
            let Background::Color(mid_bg) = mid.background.unwrap() else {
                panic!("mid toggle track must have a fill");
            };
            assert!((mid_bg.r - (off_fill.r + on_fill.r) / 2.0).abs() < 1e-6);

            // Overshoot/undershoot stay inside the palette endpoints.
            assert_eq!(
                animated_toggle_track_style(mode, 1.05)(&theme).background,
                on.background
            );
            assert_eq!(
                animated_toggle_track_style(mode, -0.05)(&theme).background,
                off.background
            );
            assert_eq!(
                animated_toggle_knob_style(mode, 1.05)(&theme).background,
                on_knob.background
            );
            for style in [off, on, mid, off_knob, on_knob] {
                assert_eq!(style.shadow, no_shadow());
                assert_ne!(style.background, Some(Background::Color(hex(tokens.error))));
            }
        }
    }

    #[test]
    fn scrollable_style_stays_monochrome_and_visible_on_raised_surfaces() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let active = scrollable_style_from_theme(
                &theme,
                ScrollStatus::Active {
                    is_horizontal_scrollbar_disabled: false,
                    is_vertical_scrollbar_disabled: false,
                },
            );
            let hovered = scrollable_style(mode)(
                &theme,
                ScrollStatus::Hovered {
                    is_horizontal_scrollbar_hovered: false,
                    is_vertical_scrollbar_hovered: true,
                    is_horizontal_scrollbar_disabled: false,
                    is_vertical_scrollbar_disabled: false,
                },
            );
            let dragged = scrollable_style(mode)(
                &theme,
                ScrollStatus::Dragged {
                    is_horizontal_scrollbar_dragged: false,
                    is_vertical_scrollbar_dragged: true,
                    is_horizontal_scrollbar_disabled: false,
                    is_vertical_scrollbar_disabled: false,
                },
            );

            // Transparent rail — never a dark box fighting surface_raised.
            assert_eq!(active.vertical_rail.background, None);
            assert_eq!(
                active.vertical_rail.scroller.border.radius,
                radius::PILL.into()
            );
            assert_eq!(active.auto_scroll.shadow, no_shadow());

            // Thumb stays distinct from surface_raised and never turns red accent.
            let raised = Background::Color(hex(tokens.surface_raised));
            let accent = Background::Color(hex(tokens.accent));
            for rail in [
                active.vertical_rail,
                hovered.vertical_rail,
                dragged.vertical_rail,
            ] {
                assert_ne!(rail.scroller.background, raised);
                assert_ne!(rail.scroller.background, accent);
            }
            assert_eq!(
                hovered.vertical_rail.scroller.background,
                Background::Color(hex(tokens.text_secondary))
            );
            assert_eq!(
                dragged.vertical_rail.scroller.background,
                Background::Color(hex(tokens.text_primary))
            );
        }
    }

    #[test]
    fn pick_list_field_and_menu_styles_are_token_derived_and_shadowless() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let idle = pick_list_style(mode)(&theme, PickListStatus::Active);
            assert_eq!(idle.background, Background::Color(hex(tokens.surface)));
            assert_eq!(idle.border.color, hex(tokens.divider_strong));
            assert_eq!(idle.border.width, 1.0);
            assert_eq!(idle.text_color, hex(tokens.text_primary));
            assert_eq!(idle.placeholder_color, hex(tokens.text_muted));
            assert_eq!(idle.handle_color, hex(tokens.text_secondary));
            let opened =
                pick_list_style(mode)(&theme, PickListStatus::Opened { is_hovered: false });
            assert_eq!(opened.border.color, hex(tokens.text_muted));

            let menu = pick_list_menu_style(mode)(&theme);
            assert_eq!(menu.shadow, no_shadow());
            assert_eq!(menu.background, Background::Color(hex(tokens.surface)));
            assert_eq!(menu.border.color, hex(tokens.divider_strong));
            assert_eq!(menu.text_color, hex(tokens.text_secondary));
            assert_eq!(menu.selected_text_color, hex(tokens.text_primary));
            assert_eq!(
                menu.selected_background,
                Background::Color(hex(tokens.surface_raised))
            );
            assert_ne!(
                menu.selected_background,
                Background::Color(hex(tokens.error))
            );

            let bin = icon_bin_body_style(hex(tokens.text_secondary))(&theme);
            assert_eq!(bin.border.width, 1.5);
            assert_eq!(bin.border.color, hex(tokens.text_secondary));
            assert_eq!(bin.background, None);
            assert_eq!(bin.shadow, no_shadow());
        }
    }
}
