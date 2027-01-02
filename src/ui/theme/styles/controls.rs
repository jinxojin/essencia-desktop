//! Controls, inputs, badges, dividers, progress, checkbox, toggle, scrollbar, and pick-list styles.

use iced::widget::button::{self, Status as ButtonStatus};
#[cfg(test)]
use iced::widget::overlay::menu::Style as MenuStyle;
#[cfg(test)]
use iced::widget::pick_list::{Status as PickListStatus, Style as PickListStyle};
use iced::widget::rule::FillMode;
use iced::widget::scrollable::{AutoScroll, Rail, Scrollbar, Scroller, Status as ScrollStatus};
use iced::widget::slider::{
    Handle as SliderHandle, HandleShape, Rail as SliderRail, Status as SliderStatus,
    Style as SliderStyle,
};
use iced::widget::svg::{self, Status as SvgStatus};
use iced::widget::text_input::Status as InputStatus;
use iced::widget::{container, rule, scrollable, text_input};
use iced::{Background, Border, Color, Theme};

use crate::app::ThemeMode;
use crate::ui::theme::{
    card_border, grey_strong, motion, parse_hex, radius, surface_elevated, surface_inset,
    tokens_for,
};

use super::{
    INNER_CARD_RADIUS, dimmed_container_style, flat_container, mix_colors, no_shadow,
    progress_clamped, token_border, with_alpha,
};

/// AI-processing pill badge: the tinted `essential_yellow_surface` fill, a
/// 1px `essential_yellow_text` hairline, `essential_yellow_text` label color,
/// radius `PILL`, zero shadow.
pub fn ai_badge_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| {
        flat_container(
            Some(parse_hex(tokens.essential_yellow_text)),
            Some(parse_hex(tokens.essential_yellow_surface)),
            parse_hex(tokens.essential_yellow_text),
            1.0,
            radius::PILL,
        )
    }
}

/// The indicator dot inside [`crate::ui::components::feedback::ai_processing_badge`]:
/// a solid `essential_yellow` fill, borderless, radius `PILL` (a round dot),
/// zero shadow.
pub fn ai_dot_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let dot = parse_hex(tokens.essential_yellow);
    move |_| flat_container(Some(dot), Some(dot), dot, 0.0, radius::PILL)
}

/// The component lifecycle badge pill (`components::state::state_badge`):
/// `background` fill with `foreground` ink, a same-color 1px hairline at
/// `PILL` radius, zero shadow. Colors come from the `ComponentState` token
/// mapping at the call site — geometry only lives here.
pub fn state_badge_style(
    foreground: Color,
    background: Color,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    move |_| {
        flat_container(
            Some(foreground),
            Some(background),
            background,
            1.0,
            radius::PILL,
        )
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
    move |_| {
        flat_container(
            None,
            Some(parse_hex(tokens.surface_raised)),
            parse_hex(tokens.divider_subtle),
            1.0,
            radius::PILL,
        )
    }
}

/// Essential Yellow fill portion of a [`download_progress_track_style`]
/// bar: solid `essential_yellow` fill, borderless, radius `PILL`, zero shadow.
pub fn download_progress_fill_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let fill = parse_hex(tokens.essential_yellow);
    move |_| flat_container(Some(fill), Some(fill), fill, 0.0, radius::PILL)
}

/// Inspector processing telemetry strip card (mobile parity:
/// `EssenciaProcessingCard`, 2027-01-01): a flat `surface` card with a
/// 1px `essential_yellow`-tinted hairline at the `medium` surface
/// radius. The card only exists while processing, so the tint is
/// constant; zero shadow, no gradient.
pub fn processing_telemetry_card_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let border = with_alpha(parse_hex(tokens.essential_yellow), 0.25);
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_primary)),
            Some(parse_hex(tokens.surface)),
            border,
            1.0,
            radius::MEDIUM,
        )
    }
}

/// The 2px telemetry hairline track (mobile parity: the 2dp
/// `EssenciaProgressBar` track): `surface_raised` fill, borderless,
/// radius `PILL`, zero shadow. The Essential Yellow fill portion reuses
/// [`download_progress_fill_style`] on a `FillPortion` width.
pub fn processing_telemetry_track_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| {
        flat_container(
            None,
            Some(parse_hex(tokens.surface_raised)),
            parse_hex(tokens.divider_subtle),
            0.0,
            radius::PILL,
        )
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
            backgrounds: (Background::Color(fill), Background::Color(rail_fill)),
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

/// Chip / pill: `surface_raised` fill, `card_border` hairline, full-round radius.
pub fn chip_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let border = card_border(mode);
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_secondary)),
            Some(parse_hex(tokens.surface_raised)),
            border,
            1.0,
            radius::PILL,
        )
    }
}

/// Inner model-selector card sitting inside a `surface` panel: subtle
/// [`surface_inset`] fill, `12px` inner-card radius, crisp [`card_border`],
/// hover lift to `divider_strong`, pressed deeper tint.
pub fn model_selector_box_style(
    mode: ThemeMode,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let base_fill = surface_inset(mode);
    let strong = parse_hex(tokens.divider_strong);
    let hover_fill = mix_colors(base_fill, strong, 0.18);
    let pressed_fill = mix_colors(base_fill, strong, 0.42);
    let idle_border = card_border(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_, status| {
        let (fill, border_color, text_color) = match status {
            ButtonStatus::Active => (base_fill, idle_border, ink),
            ButtonStatus::Hovered => (hover_fill, strong, ink),
            ButtonStatus::Pressed => (pressed_fill, grey_strong(mode), ink),
            ButtonStatus::Disabled => (
                with_alpha(base_fill, 0.5),
                with_alpha(idle_border, 0.5),
                with_alpha(ink, 0.5),
            ),
        };
        button::Style {
            background: Some(Background::Color(fill)),
            text_color,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: INNER_CARD_RADIUS.into(),
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Red signal live-recording pill strip (deliberately distinct from
/// [`ai_badge_style`]'s Essential Yellow processing badge). Solid `accent`
/// fill with `accent_ink` guarantees WCAG AA body contrast across all modes.
/// Strictly for the live recording signal — idle/paused status pills use
/// [`muted_pill_style`] so red never decorates a non-recording state.
pub fn recording_pill_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let bg = parse_hex(tokens.accent);
    let ink = parse_hex(tokens.accent_ink);
    move |_| flat_container(Some(ink), Some(bg), bg, 1.0, radius::PILL)
}

/// Muted counterpart of [`recording_pill_style`]: `surface_elevated` fill
/// with `text_secondary` ink and a `card_border` hairline at `PILL` radius —
/// status pills carrying no live signal (idle READY / PAUSED) never borrow
/// the red recording accent.
pub fn muted_pill_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let bg = surface_elevated(mode);
    let tokens = tokens_for(mode);
    let ink = parse_hex(tokens.text_secondary);
    let border = card_border(mode);
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, radius::PILL)
}

/// Read-only Tape marker timestamp pill (Tape Mode slice 4): a recessed
/// [`surface_inset`] well with `text_secondary` ink and a `card_border`
/// hairline at `PILL` radius. The inset tier — versus the raised
/// [`chip_style`]'s interactive chips — keeps the recorder's `[MM:SS]`
/// strip visibly non-pressable; no accent, never red.
pub fn marker_stamp_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let bg = surface_inset(mode);
    let tokens = tokens_for(mode);
    let ink = parse_hex(tokens.text_secondary);
    let border = card_border(mode);
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, radius::PILL)
}

/// Live Tape status dot (recorder header): a solid `color` fill at
/// `PILL` radius, no border or shadow. Signal Red strictly while the
/// take records; the muted token for paused/idle — the dot never
/// decorates a non-recording state with the red accent.
pub fn tape_status_dot_style(color: Color) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    move |_| flat_container(None, Some(color), color, 0.0, radius::PILL)
}

/// Clean transparent container wrapping Pica mascot SVGs (no fill, border,
/// radius, or shadow).
pub fn mascot_container_style(
    _mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    move |_| flat_container(None, None, Color::TRANSPARENT, 0.0, radius::NONE)
}

/// Segmented-meter cell: flat `color` fill, flush same-color border at zero
/// width, `none` radius, no shadow. Used by the feedback `segmented_bar`.
pub fn segment_cell_style(color: Color) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    move |_| flat_container(None, Some(color), color, 0.0, radius::NONE)
}

/// Selected chip: monochrome inversion — `text_primary` fill, `background`
/// label, 1px `text_primary` hairline, pill radius. Never red.
pub fn selected_chip_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let ink = parse_hex(tokens.text_primary);
    move |_| {
        flat_container(
            Some(parse_hex(tokens.background)),
            Some(ink),
            parse_hex(tokens.text_primary),
            1.0,
            radius::PILL,
        )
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

/// Monochrome ink tint for the bundled SVG icon glyphs. Iced 0.14 applies
/// `svg::Style.color` as a rasterization-time color filter: both render
/// backends (`iced_wgpu` and `iced_tiny_skia`) replace every rendered
/// pixel's RGB with this color while preserving its alpha (verified in the
/// vendored `image/vector.rs` / `vector.rs`), so a black-stroke monochrome
/// SVG re-tints cleanly to any theme ink in Light, Dark, and ExtraDark.
/// Hover keeps the same ink — emphasis is carried by the surrounding
/// button chrome, never by the glyph.
pub fn svg_icon_style(ink: Color) -> impl Fn(&Theme, SvgStatus) -> svg::Style + Copy + 'static {
    move |_, _| svg::Style { color: Some(ink) }
}

/// Interactive monochrome SVG tint that shifts from `idle_ink` to `hover_ink`
/// when hovered (using `svg::Status::Hovered`).
pub fn svg_icon_style_interactive(
    idle_ink: Color,
    hover_ink: Color,
) -> impl Fn(&Theme, SvgStatus) -> svg::Style + Copy + 'static {
    move |_, status| svg::Style {
        color: Some(match status {
            SvgStatus::Hovered => hover_ink,
            SvgStatus::Idle => idle_ink,
        }),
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
    move |_| flat_container(Some(ink), Some(bg), border, 1.0, radius::SMALL)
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

/// The 16x16 checkbox outline: transparent (or `surface_raised` when
/// checked), `text_muted` hairline, radius `SMALL`, no shadow.
#[cfg(test)]
pub(super) fn checkbox_box_style(
    mode: ThemeMode,
    checked: bool,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    let border = parse_hex(tokens.text_muted);
    let fill = parse_hex(tokens.surface_raised);
    move |_| {
        flat_container(
            Some(border),
            checked.then_some(fill),
            border,
            1.5,
            radius::SMALL,
        )
    }
}

/// The centered 8x8 inner square of a checked checkbox: solid `text_muted`
/// fill, no border (its color only satisfies the iced non-transparent-color
/// invariant), radius `SMALL`, no shadow.
#[cfg(test)]
pub(super) fn checkbox_inner_style(
    mode: ThemeMode,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let ink = parse_hex(tokens_for(mode).text_muted);
    move |_| flat_container(Some(ink), Some(ink), ink, 0.0, radius::SMALL)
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
    move |_| {
        flat_container(
            Some(border),
            (p > 0.0).then_some(fill),
            border,
            1.5,
            radius::SMALL,
        )
    }
}

/// The inner check square during a spring check animation: solid
/// `text_muted` ink whose alpha rises with clamped progress. At `1.0` it is
/// exactly [`checkbox_inner_style`]; at `0.0` the ink is fully transparent
/// (the non-transparent-color invariant still satisfied by the border).
/// Radius `SMALL`, no shadow.
#[cfg(test)]
pub fn checkbox_inner_animated_style(
    mode: ThemeMode,
    progress: f32,
) -> impl Fn(&Theme) -> iced::widget::container::Style + Copy + 'static {
    let ink = parse_hex(tokens_for(mode).text_muted);
    let fill = with_alpha(ink, progress_clamped(progress));
    move |_| flat_container(Some(ink), Some(fill), ink, 0.0, radius::SMALL)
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
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_primary)),
            Some(fill),
            border,
            1.0,
            radius::PILL,
        )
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
    move |_| {
        flat_container(
            Some(parse_hex(tokens.text_primary)),
            Some(fill),
            fill,
            0.0,
            radius::PILL,
        )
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
#[cfg(test)]
pub(super) fn pick_list_style(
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

/// Outer 1px frame wrapping a [`crate::ui::components::controls::split_action_button`]
/// so the left action, 1px vertical divider, and right chevron share one crisp
/// border at `radius::SMALL` with zero double-borders or shadows.
pub fn split_button_frame_style(
    fill: Option<Color>,
    border_color: Color,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    move |_| flat_container(None, fill, border_color, 1.0, radius::SMALL)
}

/// 1px vertical divider separating the primary and chevron segments of a
/// [`crate::ui::components::controls::split_action_button`].
pub fn split_button_divider_style(
    color: Color,
) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    move |_| flat_container(None, Some(color), color, 0.0, radius::NONE)
}

/// Borderless inner segment wrapper for a split button that inherits its
/// variant's active/hover/pressed/disabled fills while rounding only its outer
/// corners concentrically inside [`split_button_frame_style`].
pub fn split_button_segment_style(
    base: impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static,
    is_left: bool,
) -> impl Fn(&Theme, ButtonStatus) -> button::Style + Copy + 'static {
    let inner_radius = (radius::SMALL - 1.0).max(0.0);
    move |theme, status| {
        let mut style = base(theme, status);
        style.border.width = 0.0;
        style.border.radius = if is_left {
            iced::border::left(inner_radius)
        } else {
            iced::border::right(inner_radius)
        };
        style.shadow = no_shadow();
        style
    }
}

/// Dropdown menu of a [`pick_list_style`] field: flat `surface` panel with a
/// 1px `divider_strong` hairline, `text_secondary` option copy, and the
/// selected option marked by a `surface_raised` fill with `text_primary`
/// ink — never the red accent, and zero shadows per the design system.
#[cfg(test)]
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
