//! Layer 2 — EssenciaTapeDeck telemetry widget (mobile parity, task
//! `task_desktop_tape_deck_visual_lock` v5 lock): a pure reel/cue-bridge
//! geometry module plus dynamic in-memory SVG rendering for the Tape Mode
//! recorder.
//!
//! Twin pack-aware 48px reels (a strictly 3-primitive Minimal Ring for
//! Classic, a 14+3+1 Dot Matrix ring for Dot Matrix) turn at 26 RPM supply
//! / 1.12x take-up — the angles are state-driven reel inertia from
//! [`crate::app::MeetingState::step_tape_reels`], so a pause coasts them to
//! rest and a resume spins back up from the live velocity. The centered
//! `[Play/Pause]` + tabular-mono `MM:SS` transport and the 12-square RMS
//! meter sit above the Essential Yellow cue bridge linking the reel inner
//! edges: a 1.0px resting hairline with 1.35px end pins whose decoupled
//! [`MarkerGlowEnvelope`] (50ms cubic attack, 750ms exit with a slower
//! width decay) washes the bridge and yellow overlays on BOTH reels
//! whenever a marker is dropped. Zero new crates — the deck is one
//! `iced::widget::svg` [`Handle::from_memory`] per frame (never
//! `iced/canvas`, which pulls lyon). All colors come from `tokens_for(mode)`;
//! reduced motion keeps the reel angles at rest and pulses opacity only
//! (0.65 * envelope alpha, fixed resting widths).

use std::borrow::Cow;

use iced::widget::svg::Handle as SvgHandle;
use iced::widget::{Column, Row, Space, Stack, container, svg, text};
use iced::{Alignment, Color, Element, Length};

use crate::app::meeting::ease_out_cubic;
use crate::app::{IconPack, ThemeMode};
use crate::ui::components::controls::{ButtonVariant, svg_icon_button};
use crate::ui::icons::UiIcon;
use crate::ui::theme::fonts::MONO_FONT;
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

/// Twin-reel glyph family, derived from the active icon pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapeReelStyle {
    /// Classic pack: an outer ring, one radial stripe, and a center dot.
    MinimalRing,
    /// Dot Matrix pack: a rotating 14-dot ring, 3 rotating hub dots,
    /// and one static axle dot.
    DotMatrix,
}

/// Pack → reel style: Classic keeps the Minimal Ring, Dot Matrix gets the
/// dot-ring reel. Pure — unit-tested.
pub fn tape_reel_style(pack: IconPack) -> TapeReelStyle {
    match pack {
        IconPack::Classic => TapeReelStyle::MinimalRing,
        IconPack::DotMatrix => TapeReelStyle::DotMatrix,
    }
}

/// Outer dot count of the Dot Matrix reel ring (14 outer + 3 hub + 1 axle).
pub const TAPE_REEL_DOT_COUNT: usize = 14;

/// Rotating hub-dot count of the Dot Matrix reel (the 3 in 14+3+1).
pub const TAPE_REEL_HUB_DOT_COUNT: usize = 3;

/// Minimal Ring stroke width and center-dot radius (v5 lock).
pub const TAPE_REEL_STROKE_WIDTH: f32 = 1.8;
pub const TAPE_MINIMAL_RING_CENTER_DOT_RADIUS: f32 = 1.4;

/// Dot Matrix dot radii (v5 lock): 14 outer 1.45, 3 hub 1.85, axle 1.35.
pub const TAPE_DOT_OUTER_RADIUS: f32 = 1.45;
pub const TAPE_DOT_HUB_RADIUS: f32 = 1.85;
pub const TAPE_DOT_CENTER_RADIUS: f32 = 1.35;

/// Minimal Ring stripe span as fractions of the reel radius (0.24r → 0.84r).
pub const TAPE_REEL_STRIPE_INNER_FRACTION: f32 = 0.24;
pub const TAPE_REEL_STRIPE_OUTER_FRACTION: f32 = 0.84;

/// Dot Matrix hub-dot ring radius as a fraction of the reel radius (0.48r).
pub const TAPE_DOT_HUB_FRACTION: f32 = 0.48;

/// Marker envelope timing (v5 lock): 50ms cubic attack, 750ms exit.
pub const TAPE_CUE_ATTACK_MS: f32 = 50.0;
pub const TAPE_CUE_DECAY_MS: f32 = 750.0;
pub const TAPE_CUE_TOTAL_MS: f32 = TAPE_CUE_ATTACK_MS + TAPE_CUE_DECAY_MS;

/// Cue-bridge widths: 1.0 resting hairline → 2.2 yellow glow (scaled by
/// the envelope width, tapering to 0.0 at the end of the pulse).
pub const TAPE_CUE_RESTING_WIDTH: f32 = 1.0;
pub const TAPE_CUE_GLOW_WIDTH: f32 = 2.2;

/// Cue-bridge end pins: 1.35 resting, +0.55 * envelope width glowing.
pub const TAPE_CUE_PIN_RADIUS: f32 = 1.35;
pub const TAPE_CUE_PIN_GLOW: f32 = 0.55;

/// Cue-bridge halo (full motion only): 4.4 * envelope width at
/// 0.20 * alpha (the mobile `ProcessingBorder` layered-alpha precedent —
/// no blur/shadow APIs).
pub const TAPE_CUE_HALO_WIDTH: f32 = 4.4;
pub const TAPE_CUE_HALO_ALPHA: f32 = 0.20;

/// Cue bridge spans the reel inner edges: a 4px gap, y = centerY + 0.78r
/// (below the top-anchored transport + meter column, above the deck floor).
pub const TAPE_CUE_EDGE_GAP: f32 = 4.0;
pub const TAPE_CUE_Y_FRACTION: f32 = 0.78;

/// Reduced-motion pulse: opacity only, 0.65 * envelope alpha.
pub const TAPE_REDUCED_MOTION_GLOW_ALPHA: f32 = 0.65;

/// Reel geometry (token-derived): 48px diameter (24px radius); the deck is
/// two reel diameters tall so the top-anchored transport + meter column and
/// the inner-edge cue bridge never overlap.
pub const TAPE_REEL_DIAMETER: f32 = spacing::XXL;
pub const TAPE_DECK_HEIGHT: f32 = spacing::XXL * 2.0;

/// RMS meter layout (deep-sweep lock): 5.0px squares on a 3.0px grid.
pub const TAPE_METER_CELL: f32 = 5.0;
pub const TAPE_METER_SPACING: f32 = 3.0;

/// Squares in the live level meter below the transport (mobile
/// `RECORDING_SEGMENT_COUNT` parity; the lit count is computed by the
/// caller from `rms_active_segments` and clamped here).
pub const TAPE_METER_SEGMENTS: usize = 12;

/// Decoupled marker pulse envelope (v5 lock): alpha and width evolve on
/// separate curves — a 50ms ease-out-cubic attack to (1.0, 1.0), then a
/// 750ms exit where alpha = (1-d)^1.8 and width = 1-d^1.5 (the width
/// decays slower than the alpha), then exactly (0.0, 0.0) at and past
/// 800ms. Pure — unit-tested.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkerGlowEnvelope {
    pub alpha: f32,
    pub width: f32,
}

/// Marker pulse envelope for `elapsed_ms` since the marker drop. Pure —
/// mirrors the mobile `markerGlowEnvelope` byte-for-byte.
pub fn marker_glow_envelope(elapsed_ms: f32) -> MarkerGlowEnvelope {
    if elapsed_ms <= 0.0 {
        return MarkerGlowEnvelope {
            alpha: 0.0,
            width: 0.0,
        };
    }
    if elapsed_ms < TAPE_CUE_ATTACK_MS {
        let eased = ease_out_cubic(elapsed_ms / TAPE_CUE_ATTACK_MS);
        return MarkerGlowEnvelope {
            alpha: eased,
            width: eased,
        };
    }
    if elapsed_ms >= TAPE_CUE_TOTAL_MS {
        return MarkerGlowEnvelope {
            alpha: 0.0,
            width: 0.0,
        };
    }
    let d = (elapsed_ms - TAPE_CUE_ATTACK_MS) / TAPE_CUE_DECAY_MS;
    MarkerGlowEnvelope {
        alpha: (1.0 - d).powf(1.8),
        width: 1.0 - d.powf(1.5),
    }
}

/// Minimal Ring stripe endpoints: one straight radial stripe per reel,
/// from 0.24r to 0.84r along the rotation angle. Pure — unit-tested.
pub fn tape_reel_stripe_endpoints(
    center_x: f32,
    center_y: f32,
    radius: f32,
    rotation_degrees: f32,
) -> ((f32, f32), (f32, f32)) {
    let angle = rotation_degrees.to_radians();
    let (cos_a, sin_a) = (angle.cos(), angle.sin());
    (
        (
            center_x + radius * TAPE_REEL_STRIPE_INNER_FRACTION * cos_a,
            center_y + radius * TAPE_REEL_STRIPE_INNER_FRACTION * sin_a,
        ),
        (
            center_x + radius * TAPE_REEL_STRIPE_OUTER_FRACTION * cos_a,
            center_y + radius * TAPE_REEL_STRIPE_OUTER_FRACTION * sin_a,
        ),
    )
}

/// Reel spoke angles in radians: `count` evenly spaced angles rotated by
/// `rotation_degrees` (the Dot Matrix dot placement law). Pure —
/// unit-tested.
pub fn tape_reel_spoke_angles(rotation_degrees: f32, count: usize) -> Vec<f32> {
    (0..count)
        .map(|i| {
            let degrees = i as f32 * (360.0 / count as f32) + rotation_degrees;
            degrees.to_radians()
        })
        .collect()
}

/// Dot Matrix reel dot centers: `count` points evenly spaced on the
/// circle `(center_x, center_y, radius)` rotated by `rotation_degrees` —
/// every center sits exactly `radius` from the center. Pure —
/// unit-tested.
pub fn tape_reel_dot_centers(
    center_x: f32,
    center_y: f32,
    radius: f32,
    rotation_degrees: f32,
    count: usize,
) -> Vec<(f32, f32)> {
    tape_reel_spoke_angles(rotation_degrees, count)
        .into_iter()
        .map(|angle| {
            (
                center_x + radius * angle.cos(),
                center_y + radius * angle.sin(),
            )
        })
        .collect()
}

/// One SVG fragment number: two decimals keep the per-frame payload small.
fn f(value: f32) -> String {
    format!("{value:.2}")
}

/// `rgba(...)` for an iced [`Color`] — SVG renderers take CSS alpha, and
/// the pulse alphas are fractional.
fn css(color: Color) -> String {
    format!(
        "rgba({},{},{},{})",
        (color.r * 255.0).round() as u32,
        (color.g * 255.0).round() as u32,
        (color.b * 255.0).round() as u32,
        color.a
    )
}

/// One twin reel — strictly per-pack primitives (v5 lock):
/// [`TapeReelStyle::MinimalRing`] draws the outer 360° circle (r, 1.8,
/// muted), one straight radial stripe (0.24r → 0.84r, 1.8, round cap,
/// primary), and the center dot (1.4, muted); [`TapeReelStyle::DotMatrix`]
/// draws 14 outer dots (1.45, muted), 3 rotating hub dots on the 0.48r
/// circle (1.85, primary), and the static axle dot (1.35, muted).
fn reel_svg(
    style: TapeReelStyle,
    cx: f32,
    cy: f32,
    radius: f32,
    rotation: f32,
    muted: &str,
    primary: &str,
) -> String {
    let mut out = String::with_capacity(512);
    match style {
        TapeReelStyle::MinimalRing => {
            out.push_str(&format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"none\" stroke=\"{muted}\" stroke-width=\"{}\"/>",
                f(cx),
                f(cy),
                f(radius),
                f(TAPE_REEL_STROKE_WIDTH)
            ));
            let ((start_x, start_y), (end_x, end_y)) =
                tape_reel_stripe_endpoints(cx, cy, radius, rotation);
            out.push_str(&format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{primary}\" stroke-width=\"{}\" stroke-linecap=\"round\"/>",
                f(start_x),
                f(start_y),
                f(end_x),
                f(end_y),
                f(TAPE_REEL_STROKE_WIDTH)
            ));
            out.push_str(&format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{muted}\"/>",
                f(cx),
                f(cy),
                f(TAPE_MINIMAL_RING_CENTER_DOT_RADIUS)
            ));
        }
        TapeReelStyle::DotMatrix => {
            for (x, y) in tape_reel_dot_centers(cx, cy, radius, rotation, TAPE_REEL_DOT_COUNT) {
                out.push_str(&format!(
                    "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{muted}\"/>",
                    f(x),
                    f(y),
                    f(TAPE_DOT_OUTER_RADIUS)
                ));
            }
            for (x, y) in tape_reel_dot_centers(
                cx,
                cy,
                radius * TAPE_DOT_HUB_FRACTION,
                rotation,
                TAPE_REEL_HUB_DOT_COUNT,
            ) {
                out.push_str(&format!(
                    "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{primary}\"/>",
                    f(x),
                    f(y),
                    f(TAPE_DOT_HUB_RADIUS)
                ));
            }
            // Static axle dot: the reel's center, never a rotation cue.
            out.push_str(&format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{muted}\"/>",
                f(cx),
                f(cy),
                f(TAPE_DOT_CENTER_RADIUS)
            ));
        }
    }
    out
}

/// Yellow glow overlay — the same primitives re-drawn in Essential Yellow
/// at `alpha` (v5 lock: both reels pulse per marker). Layered alpha
/// strokes only (the `ProcessingBorder` precedent, confined to this
/// transient indicator; no shadow/gradient/blur APIs).
fn reel_glow_svg(
    style: TapeReelStyle,
    cx: f32,
    cy: f32,
    radius: f32,
    rotation: f32,
    yellow: &str,
    alpha: f32,
) -> String {
    let mut out = String::with_capacity(512);
    match style {
        TapeReelStyle::MinimalRing => {
            out.push_str(&format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"none\" stroke=\"{yellow}\" stroke-opacity=\"{}\" stroke-width=\"{}\"/>",
                f(cx),
                f(cy),
                f(radius),
                f(alpha),
                f(TAPE_REEL_STROKE_WIDTH)
            ));
            let ((start_x, start_y), (end_x, end_y)) =
                tape_reel_stripe_endpoints(cx, cy, radius, rotation);
            out.push_str(&format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{yellow}\" stroke-opacity=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\"/>",
                f(start_x),
                f(start_y),
                f(end_x),
                f(end_y),
                f(alpha),
                f(TAPE_REEL_STROKE_WIDTH)
            ));
            out.push_str(&format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{yellow}\" fill-opacity=\"{}\"/>",
                f(cx),
                f(cy),
                f(TAPE_MINIMAL_RING_CENTER_DOT_RADIUS),
                f(alpha)
            ));
        }
        TapeReelStyle::DotMatrix => {
            for (x, y) in tape_reel_dot_centers(cx, cy, radius, rotation, TAPE_REEL_DOT_COUNT) {
                out.push_str(&format!(
                    "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{yellow}\" fill-opacity=\"{}\"/>",
                    f(x),
                    f(y),
                    f(TAPE_DOT_OUTER_RADIUS),
                    f(alpha)
                ));
            }
            for (x, y) in tape_reel_dot_centers(
                cx,
                cy,
                radius * TAPE_DOT_HUB_FRACTION,
                rotation,
                TAPE_REEL_HUB_DOT_COUNT,
            ) {
                out.push_str(&format!(
                    "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{yellow}\" fill-opacity=\"{}\"/>",
                    f(x),
                    f(y),
                    f(TAPE_DOT_HUB_RADIUS),
                    f(alpha)
                ));
            }
            out.push_str(&format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{yellow}\" fill-opacity=\"{}\"/>",
                f(cx),
                f(cy),
                f(TAPE_DOT_CENTER_RADIUS),
                f(alpha)
            ));
        }
    }
    out
}

/// The cue bridge between the reel inner edges: a resting hairline + end
/// pins (always visible), then the Essential Yellow glow overlay scaled
/// by the [`MarkerGlowEnvelope`] — core 2.2 * width, pins 1.35 + 0.55 *
/// width, plus the 4.4 * width halo at 0.20 * alpha. Reduced motion keeps
/// fixed resting widths and pulses opacity only (no halo).
fn cue_bridge_svg(
    start_x: f32,
    end_x: f32,
    y: f32,
    envelope: MarkerGlowEnvelope,
    reduced_motion: bool,
    resting: &str,
    yellow: &str,
) -> String {
    let mut out = String::with_capacity(768);
    out.push_str(&format!(
        "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{resting}\" stroke-width=\"{}\" stroke-linecap=\"round\"/>",
        f(start_x),
        f(y),
        f(end_x),
        f(y),
        f(TAPE_CUE_RESTING_WIDTH)
    ));
    for cx in [start_x, end_x] {
        out.push_str(&format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{resting}\"/>",
            f(cx),
            f(y),
            f(TAPE_CUE_PIN_RADIUS)
        ));
    }
    let (alpha, width) = if reduced_motion {
        (TAPE_REDUCED_MOTION_GLOW_ALPHA * envelope.alpha, 0.0)
    } else {
        (envelope.alpha, envelope.width)
    };
    if alpha <= 0.0 {
        return out;
    }
    if !reduced_motion {
        // Halo under the glowing core (layered alpha strokes only).
        out.push_str(&format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{yellow}\" stroke-opacity=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\"/>",
            f(start_x),
            f(y),
            f(end_x),
            f(y),
            f(TAPE_CUE_HALO_ALPHA * alpha),
            f(TAPE_CUE_HALO_WIDTH * width)
        ));
    }
    let glow_width = if reduced_motion {
        TAPE_CUE_RESTING_WIDTH
    } else {
        TAPE_CUE_GLOW_WIDTH * width
    };
    let glow_pin = if reduced_motion {
        TAPE_CUE_PIN_RADIUS
    } else {
        TAPE_CUE_PIN_RADIUS + TAPE_CUE_PIN_GLOW * width
    };
    out.push_str(&format!(
        "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{yellow}\" stroke-opacity=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\"/>",
        f(start_x),
        f(y),
        f(end_x),
        f(y),
        f(alpha),
        f(glow_width)
    ));
    for cx in [start_x, end_x] {
        out.push_str(&format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{yellow}\" fill-opacity=\"{}\"/>",
            f(cx),
            f(y),
            f(glow_pin),
            f(alpha)
        ));
    }
    out
}

/// The full deck SVG: twin pack-aware reels at the edges (each at its own
/// state-driven angle), the inner-edge cue bridge with the decoupled
/// marker glow envelope, and yellow glow overlays on both reels while the
/// envelope is hot. Token colors for `mode`. Called per frame with fresh
/// geometry — [`SvgHandle::from_memory`] carries it into the `svg` widget
/// (no canvas, no new crates).
pub fn tape_deck_svg(
    mode: ThemeMode,
    pack: IconPack,
    width: f32,
    left_angle_deg: f32,
    right_angle_deg: f32,
    envelope: MarkerGlowEnvelope,
    reduced_motion: bool,
) -> Vec<u8> {
    let tokens = tokens_for(mode);
    let muted = css(parse_hex(tokens.text_muted));
    let primary = css(parse_hex(tokens.text_primary));
    let resting = css(parse_hex(tokens.divider_strong));
    let yellow = css(parse_hex(tokens.essential_yellow));
    let style = tape_reel_style(pack);
    let radius = TAPE_REEL_DIAMETER / 2.0;
    let cy = TAPE_DECK_HEIGHT / 2.0;
    let left_cx = radius;
    let right_cx = width - radius;
    let glow_alpha = if reduced_motion {
        TAPE_REDUCED_MOTION_GLOW_ALPHA * envelope.alpha
    } else {
        envelope.alpha
    };
    let mut svg = String::with_capacity(2048);
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">",
        f(width),
        f(TAPE_DECK_HEIGHT),
        f(width),
        f(TAPE_DECK_HEIGHT)
    ));
    svg.push_str(&reel_svg(
        style,
        left_cx,
        cy,
        radius,
        left_angle_deg,
        &muted,
        &primary,
    ));
    svg.push_str(&reel_svg(
        style,
        right_cx,
        cy,
        radius,
        right_angle_deg,
        &muted,
        &primary,
    ));
    if glow_alpha > 0.0 {
        svg.push_str(&reel_glow_svg(
            style,
            left_cx,
            cy,
            radius,
            left_angle_deg,
            &yellow,
            glow_alpha,
        ));
        svg.push_str(&reel_glow_svg(
            style,
            right_cx,
            cy,
            radius,
            right_angle_deg,
            &yellow,
            glow_alpha,
        ));
    }
    svg.push_str(&cue_bridge_svg(
        left_cx + radius + TAPE_CUE_EDGE_GAP,
        right_cx - radius - TAPE_CUE_EDGE_GAP,
        cy + radius * TAPE_CUE_Y_FRACTION,
        envelope,
        reduced_motion,
        &resting,
        &yellow,
    ));
    svg.push_str("</svg>");
    svg.into_bytes()
}

/// Everything the deck widget renders from — the caller owns the state-
/// driven reel angles, the marker pulse clock, and the (already gain-free)
/// lit segment count; the widget only draws.
pub struct TapeDeck<'a, Message: Clone + 'a> {
    pub mode: ThemeMode,
    pub pack: IconPack,
    /// Deck SVG width (the card's inner width).
    pub width: f32,
    /// Supply-reel rotation in degrees (state-driven reel inertia).
    pub left_angle_deg: f32,
    /// Take-up-reel rotation in degrees (1.12x the supply step).
    pub right_angle_deg: f32,
    /// Wall-clock ms since the last marker drop (`None` = no pulse).
    pub cue_elapsed_ms: Option<u64>,
    /// Reduced motion keeps the reel angles at rest and pulses opacity only.
    pub reduced_motion: bool,
    /// Paused session: the transport shows Play and the meter is dark.
    pub paused: bool,
    /// Tabular-mono `MM:SS` transport readout.
    pub clock: Cow<'a, str>,
    /// Lit squares of the 12-square meter (clamped to the segment count).
    pub meter_lit: usize,
    /// Centered transport press — toggles pause/resume.
    pub on_toggle_play_pause: Message,
}

/// The tape deck readout: the in-memory SVG deck (twin reels + cue
/// bridge + glow overlays) as the base layer of a [`Stack`], with the
/// centered transport column and the 12-square RMS meter floating
/// above it — the mobile `EssenciaTapeDeck` layout law (the transport
/// column sits between the reels, clear of them; the cue bridge spans
/// the reel inner edges beneath it).
pub fn tape_deck<'a, Message: Clone + 'a>(deck: TapeDeck<'a, Message>) -> Stack<'a, Message> {
    let TapeDeck {
        mode,
        pack,
        width,
        left_angle_deg,
        right_angle_deg,
        cue_elapsed_ms,
        reduced_motion,
        paused,
        clock,
        meter_lit,
        on_toggle_play_pause,
    } = deck;
    let tokens = tokens_for(mode);
    // Reduced motion keeps the reel angles at rest (mobile parity) — the
    // envelope still pulses opacity only through the SVG.
    let (left, right) = if reduced_motion {
        (0.0, 0.0)
    } else {
        (left_angle_deg, right_angle_deg)
    };
    let envelope = marker_glow_envelope(cue_elapsed_ms.map(|ms| ms as f32).unwrap_or(0.0));
    let deck_svg = svg(SvgHandle::from_memory(tape_deck_svg(
        mode,
        pack,
        width,
        left,
        right,
        envelope,
        reduced_motion,
    )))
    .width(Length::Fill)
    .height(Length::Fixed(TAPE_DECK_HEIGHT));

    let transport = Row::with_children(vec![
        svg_icon_button(
            mode,
            pack,
            if paused { UiIcon::Play } else { UiIcon::Pause },
            false,
            20.0,
            ButtonVariant::Ghost,
            Some(on_toggle_play_pause),
        ),
        text(clock)
            .font(MONO_FONT)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_display))
            .align_y(Alignment::Center)
            .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::XS);

    let meter = Row::with_children(
        (0..TAPE_METER_SEGMENTS)
            .map(|index| {
                container(
                    Space::new()
                        .width(Length::Fixed(TAPE_METER_CELL))
                        .height(Length::Fixed(TAPE_METER_CELL)),
                )
                .style(styles::segment_cell_style(parse_hex(
                    if index < meter_lit.min(TAPE_METER_SEGMENTS) {
                        tokens.essential_yellow
                    } else {
                        tokens.divider_strong
                    },
                )))
                .into()
            })
            .collect::<Vec<Element<'a, Message>>>(),
    )
    .spacing(TAPE_METER_SPACING)
    .align_y(Alignment::Center);

    // Top-anchored transport + meter column: it sits above the inner-edge
    // cue bridge (deck floor region), never over it. The centered Column
    // keeps the transport row centered over the wider 12-square meter.
    let column = container(
        Column::new()
            .align_x(Alignment::Center)
            .spacing(spacing::XS)
            .push(transport)
            .push(meter),
    )
    .width(Length::Fill)
    .height(Length::Fixed(TAPE_DECK_HEIGHT))
    .padding(iced::Padding {
        top: spacing::SM,
        ..Default::default()
    })
    .align_x(Alignment::Center)
    .align_y(Alignment::Start);

    Stack::with_children(vec![deck_svg.into(), column.into()])
        .width(Length::Fill)
        .height(Length::Fixed(TAPE_DECK_HEIGHT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::IconPack;
    use crate::app::ThemeMode;

    fn dark_svg(pack: IconPack, width: f32, envelope: MarkerGlowEnvelope, reduced: bool) -> String {
        String::from_utf8(tape_deck_svg(
            ThemeMode::Dark,
            pack,
            width,
            0.0,
            0.0,
            envelope,
            reduced,
        ))
        .expect("utf-8 svg")
    }

    const REST: MarkerGlowEnvelope = MarkerGlowEnvelope {
        alpha: 0.0,
        width: 0.0,
    };
    const PEAK: MarkerGlowEnvelope = MarkerGlowEnvelope {
        alpha: 1.0,
        width: 1.0,
    };

    fn yellow_css() -> String {
        css(parse_hex(tokens_for(ThemeMode::Dark).essential_yellow))
    }

    #[test]
    fn reel_style_follows_the_icon_pack() {
        assert_eq!(
            tape_reel_style(IconPack::Classic),
            TapeReelStyle::MinimalRing
        );
        assert_eq!(
            tape_reel_style(IconPack::DotMatrix),
            TapeReelStyle::DotMatrix
        );
    }

    #[test]
    fn envelope_peaks_at_full_alpha_and_width_in_fifty_ms() {
        assert_eq!(marker_glow_envelope(0.0), REST);
        // Negative elapsed (a late first frame) clamps to rest.
        assert_eq!(marker_glow_envelope(-10.0), REST);
        let peak = marker_glow_envelope(TAPE_CUE_ATTACK_MS);
        assert_eq!(peak, PEAK);
    }

    #[test]
    fn envelope_width_outlives_alpha_during_the_exit() {
        // d = elapsed - 50 over 750; width decays slower than alpha.
        for d in [0.25, 0.50, 0.75] {
            let envelope = marker_glow_envelope(TAPE_CUE_ATTACK_MS + d * TAPE_CUE_DECAY_MS);
            assert!(
                envelope.width > envelope.alpha,
                "width must outlast alpha at d={d}: {envelope:?}"
            );
            assert!((0.0..=1.0).contains(&envelope.alpha));
            assert!((0.0..=1.0).contains(&envelope.width));
        }
    }

    #[test]
    fn envelope_rests_exactly_at_and_past_eight_hundred_ms() {
        assert_eq!(marker_glow_envelope(TAPE_CUE_TOTAL_MS), REST);
        assert_eq!(marker_glow_envelope(TAPE_CUE_TOTAL_MS + 1.0), REST);
        assert_eq!(marker_glow_envelope(1_500.0), REST);
    }

    #[test]
    fn envelope_rises_then_falls_staying_inside_zero_one() {
        let mut previous = -1.0;
        let mut elapsed = 5.0;
        while elapsed < TAPE_CUE_ATTACK_MS {
            let envelope = marker_glow_envelope(elapsed);
            assert!(envelope.alpha > previous, "attack must rise: t={elapsed}");
            assert_eq!(envelope.alpha, envelope.width);
            previous = envelope.alpha;
            elapsed += 5.0;
        }
        let mut previous = 2.0;
        let mut elapsed = TAPE_CUE_ATTACK_MS + 25.0;
        while elapsed < TAPE_CUE_TOTAL_MS {
            let envelope = marker_glow_envelope(elapsed);
            assert!(envelope.alpha < previous, "exit must fall: t={elapsed}");
            assert!(envelope.width < 1.0);
            previous = envelope.alpha;
            elapsed += 25.0;
        }
    }

    #[test]
    fn envelope_curves_match_the_locked_formula() {
        // Exit at d: alpha = (1-d)^1.8, width = 1-d^1.5.
        let d = 0.4;
        let envelope = marker_glow_envelope(TAPE_CUE_ATTACK_MS + d * TAPE_CUE_DECAY_MS);
        assert!((envelope.alpha - (1.0 - d).powf(1.8)).abs() < 1e-5);
        assert!((envelope.width - (1.0 - d.powf(1.5))).abs() < 1e-5);
        // Attack is ease-out cubic: at half progress, 1-(0.5)^3 = 0.875.
        let half = marker_glow_envelope(TAPE_CUE_ATTACK_MS / 2.0);
        assert!((half.alpha - 0.875).abs() < 1e-5);
        assert!((half.width - 0.875).abs() < 1e-5);
    }

    #[test]
    fn cue_widths_span_rest_to_glow() {
        assert_eq!(TAPE_CUE_RESTING_WIDTH, 1.0);
        assert_eq!(TAPE_CUE_GLOW_WIDTH, 2.2);
        let resting = TAPE_CUE_RESTING_WIDTH;
        let glow = TAPE_CUE_GLOW_WIDTH;
        assert!(
            glow > resting,
            "glow core is wider than the resting hairline"
        );
        assert_eq!(TAPE_CUE_PIN_RADIUS, 1.35);
        assert_eq!(TAPE_CUE_PIN_GLOW, 0.55);
        assert_eq!(TAPE_CUE_HALO_WIDTH, 4.4);
        assert_eq!(TAPE_CUE_HALO_ALPHA, 0.20);
        assert_eq!(TAPE_REDUCED_MOTION_GLOW_ALPHA, 0.65);
        assert_eq!(TAPE_CUE_TOTAL_MS, 800.0);
    }

    #[test]
    fn minimal_ring_stripe_is_one_straight_segment_inside_the_ring() {
        let radius = TAPE_REEL_DIAMETER / 2.0;
        assert_eq!(radius, 24.0);
        let center = (100.0, 120.0);
        let ((start_x, start_y), (end_x, end_y)) =
            tape_reel_stripe_endpoints(center.0, center.1, radius, 0.0);
        // Exactly one straight segment: start at 0.24r, end at 0.84r, both
        // radii collinear with the center.
        let start_dist = ((start_x - center.0).powi(2) + (start_y - center.1).powi(2)).sqrt();
        let end_dist = ((end_x - center.0).powi(2) + (end_y - center.1).powi(2)).sqrt();
        assert!((start_dist - radius * TAPE_REEL_STRIPE_INNER_FRACTION).abs() < 1e-3);
        assert!((end_dist - radius * TAPE_REEL_STRIPE_OUTER_FRACTION).abs() < 1e-3);
        let cross =
            (end_x - start_x) * (start_y - center.1) - (end_y - start_y) * (start_x - center.0);
        assert!(cross.abs() < 1e-2);
        // A 37-degree rotation swings the stripe by exactly 37 degrees
        // while preserving both endpoint radii.
        let ((r_start_x, r_start_y), (r_end_x, r_end_y)) =
            tape_reel_stripe_endpoints(center.0, center.1, radius, 37.0);
        let base_angle = (start_y - center.1).atan2(start_x - center.0);
        let rotated_angle = (r_start_y - center.1).atan2(r_start_x - center.0);
        let swing = (rotated_angle - base_angle).rem_euclid(2.0 * std::f32::consts::PI);
        assert!((swing - 37.0f32.to_radians()).abs() < 1e-3);
        let r_start_dist = ((r_start_x - center.0).powi(2) + (r_start_y - center.1).powi(2)).sqrt();
        let r_end_dist = ((r_end_x - center.0).powi(2) + (r_end_y - center.1).powi(2)).sqrt();
        assert!((r_start_dist - radius * TAPE_REEL_STRIPE_INNER_FRACTION).abs() < 1e-3);
        assert!((r_end_dist - radius * TAPE_REEL_STRIPE_OUTER_FRACTION).abs() < 1e-3);
    }

    #[test]
    fn dot_matrix_dots_lie_on_their_rings() {
        let radius = 24.0;
        let centers = tape_reel_dot_centers(0.0, 0.0, radius, 0.0, TAPE_REEL_DOT_COUNT);
        assert_eq!(centers.len(), 14);
        for (x, y) in centers {
            let distance = (x * x + y * y).sqrt();
            assert!(
                (distance - radius).abs() < 1e-3,
                "outer dots sit on the reel circle"
            );
        }
        let hub_radius = radius * TAPE_DOT_HUB_FRACTION;
        let hubs = tape_reel_dot_centers(0.0, 0.0, hub_radius, 0.0, TAPE_REEL_HUB_DOT_COUNT);
        assert_eq!(hubs.len(), 3);
        for &(x, y) in &hubs {
            let distance = (x * x + y * y).sqrt();
            assert!(
                (distance - hub_radius).abs() < 1e-3,
                "hub dots sit on the 0.48r circle"
            );
        }
        // Hub dots rotate with the reel: a 120-degree step shifts them by one.
        let rotated = tape_reel_dot_centers(0.0, 0.0, hub_radius, 120.0, TAPE_REEL_HUB_DOT_COUNT);
        for (index, rotated_center) in rotated.iter().enumerate() {
            let next = (index + 1) % hubs.len();
            assert!((hubs[next].0 - rotated_center.0).abs() < 1e-3);
            assert!((hubs[next].1 - rotated_center.1).abs() < 1e-3);
        }
    }

    #[test]
    fn deck_svg_is_pack_aware_and_token_colored() {
        let classic = dark_svg(IconPack::Classic, 472.0, REST, false);
        assert!(classic.starts_with("<svg"));
        assert!(classic.ends_with("</svg>"));
        // Minimal Ring: strictly 3 primitives per reel — ring + ONE stripe
        // line + center dot — plus the resting bridge (1 line + 2 pins).
        assert_eq!(classic.matches("<line").count(), 2 + 1);
        assert_eq!(classic.matches("<circle").count(), 2 * 2 + 2);
        let dot = dark_svg(IconPack::DotMatrix, 472.0, REST, false);
        // Dot Matrix: 14 + 3 + 1 dots per reel, no stripes — the single
        // `<line>` is the resting cue bridge.
        assert_eq!(
            dot.matches("<circle").count(),
            2 * (TAPE_REEL_DOT_COUNT + TAPE_REEL_HUB_DOT_COUNT + 1) + 2
        );
        assert_eq!(dot.matches("<line").count(), 1);
        // Essential Yellow only enters while the marker envelope glows.
        let yellow = yellow_css();
        assert!(!classic.contains(&yellow), "resting deck stays monochrome");

        let pulsing = dark_svg(IconPack::Classic, 472.0, PEAK, false);
        assert!(
            pulsing.contains(&yellow),
            "pulse paints the reels + bridge yellow"
        );
        // Glow overlays on BOTH reels (ring + stripe + center dot each),
        // halo + glowing core lines, and the enlarged glowing pins.
        assert_eq!(pulsing.matches("<line").count(), 3 + 2 + 2);
        assert_eq!(pulsing.matches("<circle").count(), 6 + 2 * 2 + 2);
        assert!(
            pulsing.contains("stroke-opacity=\"0.20\""),
            "halo alpha 0.20 * 1.0"
        );
        assert!(
            pulsing.contains("stroke-width=\"4.40\""),
            "halo width 4.4 * width"
        );
        assert!(
            pulsing.contains("stroke-width=\"2.20\""),
            "glow core 2.2 * width"
        );
        assert!(
            pulsing.contains("r=\"1.90\""),
            "glow pin 1.35 + 0.55 * width"
        );
        let dot_pulsing = dark_svg(IconPack::DotMatrix, 472.0, PEAK, false);
        assert_eq!(
            dot_pulsing.matches("<circle").count(),
            38 + 2 * 18 + 2,
            "14+3+1 dots per reel glow in yellow"
        );
        assert_eq!(dot_pulsing.matches("<line").count(), 1 + 2);
    }

    #[test]
    fn reduced_motion_pulses_opacity_only_at_fixed_resting_widths() {
        let svg = dark_svg(IconPack::Classic, 472.0, PEAK, true);
        // 0.65 * envelope alpha, no halo, fixed resting widths.
        assert!(svg.contains("stroke-opacity=\"0.65\""));
        assert!(
            !svg.contains("stroke-width=\"4.40\""),
            "no halo under reduced motion"
        );
        assert!(
            svg.contains("stroke-width=\"1.00\""),
            "glow core keeps the resting width"
        );
        assert!(svg.contains("r=\"1.35\""), "pins keep the resting radius");
        assert_eq!(
            svg.matches("<line").count(),
            2 + 2 + 1 + 1,
            "reel stripes + glowing stripes + resting hairline + glowing core"
        );
    }

    #[test]
    fn deck_geometry_matches_the_v5_lock() {
        // Mobile parity: 48px reels (24px radius) in a 96px deck (two reel
        // diameters) — the top-anchored transport + meter column clears the
        // inner-edge cue bridge at 0.78r.
        assert_eq!(TAPE_REEL_DIAMETER, 48.0);
        assert_eq!(TAPE_REEL_DIAMETER / 2.0, 24.0);
        assert_eq!(TAPE_DECK_HEIGHT, 96.0);
        assert_eq!(TAPE_CUE_Y_FRACTION, 0.78);
        assert_eq!(TAPE_METER_CELL, 5.0);
        assert_eq!(TAPE_METER_SPACING, 3.0);
        assert_eq!(TAPE_REEL_STROKE_WIDTH, 1.8);
        assert_eq!(TAPE_MINIMAL_RING_CENTER_DOT_RADIUS, 1.4);
        assert_eq!(TAPE_DOT_OUTER_RADIUS, 1.45);
        assert_eq!(TAPE_DOT_HUB_RADIUS, 1.85);
        assert_eq!(TAPE_DOT_CENTER_RADIUS, 1.35);
        assert_eq!(TAPE_METER_SEGMENTS, 12);
    }
}
