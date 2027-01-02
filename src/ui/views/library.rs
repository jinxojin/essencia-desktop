//! Library view: kind-filter and Tape-filter chips and the capture grid
//! narrowed by the pure `library_filtered_captures` helper. Cards flow in a
//! true 2-column masonry (`Row` of two independent `Fill`-width columns) so
//! a tall screenshot card never leaves an empty vertical gap beside a short
//! one, matching the mobile app's independent vertical alignment.

use iced::widget::scrollable::{Direction as ScrollDirection, Scrollbar};
use iced::widget::{Column, Row, Space, button, column, container, image, scrollable, text};
use iced::{Alignment, ContentFit, Element, Length, Padding};

use crate::app::{
    self, AppMessage, AppState, Capture, CaptureKind, CaptureMessage, IconPack, ThemeMode,
};
use crate::ui::components::adw;
use crate::ui::components::controls::{
    ButtonVariant, action_button, chip, clickable_pill_with_count, icon_label_button, svg_icon,
};
use crate::ui::components::surfaces::{
    adw_media_frame, filter_rail_scroll_edges, horizontal_edge_faded_rail,
};
use crate::ui::icons::{PicaPose, UiIcon};
use crate::ui::motion::AI_PROCESSING_STATUS;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

use super::for_you::humanize_date_label;
use super::{
    LIBRARY_MAX_WIDTH, capture_preview, is_tape_capture, kind_title, media,
    wrap_capture_right_press,
};

/// Maximum number of tag pills rendered directly on a library capture card.
const MAX_CARD_TAGS: usize = 3;

/// Maximum character count for a Library card preview line.
const CARD_PREVIEW_MAX_CHARS: usize = 180;

/// Structured Tape Mode section headings (mobile `TAPE_SUMMARY_HEADINGS`
/// parity). A card preview stops before these when a lead paragraph precedes
/// them so the card never shows half a bullet list.
const TAPE_CARD_PREVIEW_HEADINGS: [&str; 6] = [
    "key decisions:",
    "key concepts:",
    "key answers:",
    "key points:",
    "open items:",
    "highlights:",
];

/// Pure, testable Library card preview clamp:
/// - when a structured Tape heading (`Key decisions:` …) follows a lead
///   summary paragraph, keep only the lead;
/// - collapse newlines, blank lines, and repeated whitespace to single spaces;
/// - truncate on a word boundary with `…` when longer than `max_chars`.
pub fn truncate_card_preview(preview: &str, max_chars: usize) -> String {
    let mut lead: Vec<&str> = Vec::new();
    let mut cut_before_heading = false;
    for line in preview.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let is_heading = TAPE_CARD_PREVIEW_HEADINGS.iter().any(|heading| {
            trimmed
                .get(..heading.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(heading))
        });
        if is_heading {
            // Only drop the heading when lead prose already precedes it: a
            // summary that starts with a heading keeps its full structure.
            cut_before_heading = !lead.is_empty();
            break;
        }
        lead.push(trimmed);
    }
    let base = if cut_before_heading {
        lead.join(" ")
    } else {
        preview.to_owned()
    };
    let normalized = base.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() <= max_chars {
        return normalized;
    }
    if max_chars == 0 {
        return String::new();
    }
    let chars: Vec<char> = normalized.chars().collect();
    let budget = max_chars - 1;
    let mut cut = budget;
    while cut > 0 && !chars[cut].is_whitespace() {
        cut -= 1;
    }
    if cut == 0 {
        cut = budget;
    }
    let mut out: String = chars[..cut].iter().collect();
    out.push('…');
    out
}

/// Approximate rendered card height used only to balance the two masonry
/// columns: base text card + optional media/placeholder frame + metadata row +
/// conditional preview and tag pills.
pub fn capture_height_proxy(capture: &Capture) -> f32 {
    let mut height = 120.0;
    if capture.image_asset.is_some() {
        height += 148.0;
    } else if capture.kind == CaptureKind::Screenshot {
        height += 112.0;
    }
    if let Some(preview) = capture_preview(capture) {
        let preview = truncate_card_preview(preview, CARD_PREVIEW_MAX_CHARS);
        height += (preview.chars().count() / 50) as f32 * 18.0 + 18.0;
    }
    if capture.tags.iter().any(|t| !t.trim().is_empty()) {
        height += 28.0;
    }
    height
}

/// Icon representing a capture kind inside compact card badges.
fn kind_icon(kind: CaptureKind) -> UiIcon {
    match kind {
        CaptureKind::Voice => UiIcon::Microphone,
        CaptureKind::Screenshot => UiIcon::ShareImage,
        CaptureKind::Web => UiIcon::Api,
        CaptureKind::Note => UiIcon::Edit,
    }
}

/// Compact subtle pill displaying a capture kind icon + label or duration.
fn card_meta_pill(
    mode: ThemeMode,
    pack: IconPack,
    icon: Option<UiIcon>,
    label: String,
    mono: bool,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let ink = parse_hex(tokens.text_secondary);
    let mut row = Row::new().spacing(spacing::XS).align_y(Alignment::Center);
    if let Some(icon) = icon {
        row = row.push(svg_icon(pack, icon, false, 12.0, ink));
    }
    row = row.push(
        text(label)
            .font(if mono { MONO_FONT } else { UI_FONT_SEMIBOLD })
            .size(typography::CAPTION)
            .color(ink)
            .align_y(Alignment::Center),
    );
    container(row)
        .height(Length::Fixed(22.0))
        .align_y(Alignment::Center)
        .padding([0.0, spacing::SM])
        .style(styles::chip_style(mode))
        .into()
}

/// Enriched capture card used by Library and Collections:
/// - rounded `media_frame` thumbnail with `ContentFit::Cover` (matching card
///   surface so Extra Dark has zero stark black pillarbox bars)
/// - tasteful broken/missing-media placeholder instead of silently hiding the
///   frame when an image capture has no resolvable handle
/// - subtle kind badge with pack-aware `UiIcon`, optional voice duration chip,
///   and concise humanized creation timestamp
/// - up to 3 subtle wrapped tag pills when tags exist
pub(super) fn enriched_capture_card(
    mode: ThemeMode,
    pack: IconPack,
    capture: &Capture,
    selected: bool,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let processing = capture.ai_status == AI_PROCESSING_STATUS;
    let mut card = column![].spacing(spacing::SM);

    if let Some(handle) = capture
        .image_asset
        .as_deref()
        .and_then(media::sample_image_handle)
    {
        card = card.push(
            adw_media_frame(
                mode,
                image(handle)
                    .width(Length::Fill)
                    .height(Length::Fixed(140.0))
                    .content_fit(ContentFit::Cover),
            )
            .width(Length::Fill),
        );
    } else if capture.image_asset.is_some() || capture.kind == CaptureKind::Screenshot {
        let placeholder = container(
            column![
                svg_icon(
                    pack,
                    UiIcon::ShareImage,
                    false,
                    20.0,
                    parse_hex(tokens.text_muted),
                ),
                text("Media unavailable")
                    .font(UI_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted)),
            ]
            .spacing(spacing::XS)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fixed(104.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);
        card = card.push(adw_media_frame(mode, placeholder).width(Length::Fill));
    }

    let badge_label = if is_tape_capture(capture) {
        "Tape"
    } else {
        kind_title(capture.kind)
    };
    let mut meta = Row::new()
        .spacing(spacing::XS)
        .align_y(Alignment::Center)
        .push(card_meta_pill(
            mode,
            pack,
            Some(kind_icon(capture.kind)),
            badge_label.to_owned(),
            false,
        ));
    if let Some(duration) = capture
        .audio_duration
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        meta = meta.push(card_meta_pill(mode, pack, None, duration.to_owned(), true));
    }
    meta = meta.push(Space::new().width(Length::Fill)).push(
        text(humanize_date_label(&capture.created_label))
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_secondary)),
    );
    card = card.push(meta.width(Length::Fill).wrap());

    let title_text = if capture.title.trim().is_empty() {
        "(untitled)".to_owned()
    } else {
        capture.title.clone()
    };
    card = card.push(
        text(title_text)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill),
    );

    if let Some(preview) = capture_preview(capture) {
        card = card.push(
            text(truncate_card_preview(preview, CARD_PREVIEW_MAX_CHARS))
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    }

    let tag_pills: Vec<Element<'static, AppMessage>> = capture
        .tags
        .iter()
        .map(|tag| tag.trim())
        .filter(|tag| !tag.is_empty())
        .take(MAX_CARD_TAGS)
        .map(|tag| chip(mode, tag.to_owned(), false))
        .collect();
    if !tag_pills.is_empty() {
        card = card.push(Row::with_children(tag_pills).spacing(spacing::XS).wrap());
    }

    let card_btn = if processing {
        button(card)
            .padding(spacing::MD)
            .width(Length::Fill)
            .style(styles::adw_processing_card_button_style(mode, selected))
            .on_press(AppMessage::Capture(CaptureMessage::SelectCapture(
                capture.id.clone(),
            )))
    } else {
        button(card)
            .padding(spacing::MD)
            .width(Length::Fill)
            .style(styles::adw_card_button_style(mode, selected))
            .on_press(AppMessage::Capture(CaptureMessage::SelectCapture(
                capture.id.clone(),
            )))
    };

    wrap_capture_right_press(card_btn.into(), capture.id.clone())
}

/// Pure, testable masonry partition: greedily assign each item (in original
/// order) to whichever column is currently shorter. This keeps reading order
/// while preventing the empty vertical gaps a fixed `chunks(2)` row-pair grid
/// produces next to cards of very different heights.
pub fn masonry_columns<T: Clone>(items: &[T], height_of: impl Fn(&T) -> f32) -> (Vec<T>, Vec<T>) {
    let mut left: Vec<T> = Vec::new();
    let mut right: Vec<T> = Vec::new();
    let mut left_height = 0.0f32;
    let mut right_height = 0.0f32;
    for item in items {
        if left_height <= right_height {
            left_height += height_of(item);
            left.push(item.clone());
        } else {
            right_height += height_of(item);
            right.push(item.clone());
        }
    }
    (left, right)
}

/// Return the next Library kind filter: tapping the active pill clears it.
fn next_library_kind_filter(
    current: Option<CaptureKind>,
    tapped: CaptureKind,
) -> Option<CaptureKind> {
    if current == Some(tapped) {
        None
    } else {
        Some(tapped)
    }
}

/// The Library workspace body (mirroring mobile `LibraryScreen.kt`): pinned
/// header + superscript-count kind-filter pills over a scrollable 2-column
/// staggered masonry of enriched capture cards.
pub fn library(state: &AppState) -> Element<'static, AppMessage> {
    library_with_mascot(state, 0)
}

/// The Library workspace body carrying an explicit Pica mascot animation frame
/// (`0..=2`).
pub fn library_with_mascot(state: &AppState, mascot_frame: u8) -> Element<'static, AppMessage> {
    let mode = state.theme;
    let icon_pack = state.icon_pack;

    let counts = app::library_source_counts(state);
    // Pinned filter pills (matching For You and mobile LibraryScreen.kt):
    // superscript counts, no parentheses, horizontal scroll so pills never wrap.
    let filter_btn =
        |label: &'static str, count: usize, selected: bool, target: Option<CaptureKind>| {
            clickable_pill_with_count(
                mode,
                label,
                count,
                selected,
                AppMessage::Capture(CaptureMessage::SelectLibraryFilter(target)),
            )
        };
    let pills = Row::with_children(
        counts
            .iter()
            .map(|(kind, count)| {
                let selected = state.library_filter == Some(*kind);
                filter_btn(
                    kind_title(*kind),
                    *count,
                    selected,
                    next_library_kind_filter(state.library_filter, *kind),
                )
            })
            // Tape filter (Tape Mode slice 4, mobile LibraryScreen parity):
            // narrows the grid to the invariant tape tag — canonical `tape` or
            // the legacy `meeting` read-compat spelling — matched by the
            // app-layer `is_tape_tag` projection; the superscript count rides
            // every tagged capture.
            .chain(std::iter::once(clickable_pill_with_count(
                mode,
                "Tape",
                app::tape_capture_count(state),
                state.library_tape_filter,
                AppMessage::Capture(CaptureMessage::ToggleLibraryTapeFilter),
            )))
            .collect::<Vec<Element<AppMessage>>>(),
    )
    .align_y(Alignment::Center)
    .spacing(spacing::SM);
    let pills_row = container(pills).padding(Padding::ZERO.bottom(spacing::XS));
    let rail = scrollable(pills_row)
        .direction(ScrollDirection::Horizontal(
            Scrollbar::new().width(3).scroller_width(3).spacing(0),
        ))
        .width(Length::Fill)
        .height(Length::Shrink)
        .style(styles::scrollable_style(mode))
        .on_scroll(|viewport| {
            let bounds = viewport.bounds();
            let content = viewport.content_bounds();
            let relative = viewport.relative_offset();
            let (can_scroll_left, can_scroll_right) =
                filter_rail_scroll_edges(bounds.width, content.width, relative.x);
            AppMessage::SetLibraryFilterScrollEdges {
                can_scroll_left,
                can_scroll_right,
            }
        });
    let rail = horizontal_edge_faded_rail(
        mode,
        rail,
        state.library_can_scroll_left,
        state.library_can_scroll_right,
    );
    let pinned_pills = container(
        container(rail)
            .width(Length::Fill)
            .max_width(LIBRARY_MAX_WIDTH),
    )
    .width(Length::Fill)
    .align_x(Alignment::Center)
    .padding(Padding {
        top: spacing::SM,
        right: spacing::LG,
        bottom: 0.0,
        left: spacing::LG,
    });

    let mut body: Vec<Element<'static, AppMessage>> = Vec::new();

    let filtered = app::library_filtered_captures(state);
    if filtered.is_empty() {
        let (title, hint, cta) = if state.library_tape_filter {
            (
                "No tape captures",
                "Start a Tape and mark moments as you go.",
                action_button(
                    mode,
                    ButtonVariant::Secondary,
                    "New tape",
                    Some(AppMessage::Capture(CaptureMessage::OpenMeetingRecorder)),
                )
                .into(),
            )
        } else if state.library_filter.is_none() {
            (
                "No captures yet",
                "Capture a note, screenshot, or voice memo to start your library.",
                action_button(
                    mode,
                    ButtonVariant::Primary,
                    "New capture",
                    Some(AppMessage::Capture(CaptureMessage::ToggleQuickCapture)),
                )
                .into(),
            )
        } else {
            (
                "No captures of this kind",
                "Switch the filter or capture something new.",
                action_button(
                    mode,
                    ButtonVariant::Secondary,
                    "Show all",
                    Some(AppMessage::Capture(CaptureMessage::SelectLibraryFilter(
                        None,
                    ))),
                )
                .into(),
            )
        };
        body.push(adw::status_page(
            mode,
            PicaPose::Library,
            mascot_frame,
            title,
            hint,
            Some(cta),
        ));
    } else {
        // Independent-height 2-column masonry: two Fill-width columns whose
        // cards stack independently, assigned by the pure `masonry_columns`
        // helper — tighter SM spacing matching mobile `LazyVerticalStaggeredGrid`.
        let (left_cards, right_cards) =
            masonry_columns(&filtered, |capture| capture_height_proxy(capture));
        let column_of = |cards: Vec<&Capture>| -> Column<'static, AppMessage> {
            Column::with_children(
                cards
                    .iter()
                    .map(|capture| {
                        container(enriched_capture_card(
                            mode,
                            icon_pack,
                            capture,
                            state.selected_capture.as_deref() == Some(capture.id.as_str()),
                        ))
                        .width(Length::Fill)
                        .into()
                    })
                    .collect::<Vec<Element<'static, AppMessage>>>(),
            )
            .spacing(spacing::SM)
            .width(Length::Fill)
        };
        body.push(
            Row::with_children(vec![
                column_of(left_cards).into(),
                column_of(right_cards).into(),
            ])
            .spacing(spacing::SM)
            .align_y(Alignment::Start)
            .width(Length::Fill)
            .into(),
        );
    }

    let new_tape: Element<'static, AppMessage> = icon_label_button(
        mode,
        icon_pack,
        UiIcon::Microphone,
        "New tape",
        ButtonVariant::Secondary,
        Some(AppMessage::Capture(CaptureMessage::OpenMeetingRecorder)),
    )
    .into();
    column![
        adw::header_bar(mode, "Library", None, Some(new_tape)),
        pinned_pills,
        adw::clamp_scroll(mode, LIBRARY_MAX_WIDTH, column(body).spacing(spacing::MD)),
    ]
    .spacing(0.0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{CaptureKind, ThemeMode, boot_with_theme, update};

    #[test]
    fn library_constructs_for_both_themes_and_filters() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let state = boot_state(mode);
            let _element: Element<'static, AppMessage> = library(&state);
            let mut filtered = boot_state(mode);
            update(
                &mut filtered,
                AppMessage::Capture(CaptureMessage::SelectLibraryFilter(Some(
                    CaptureKind::Screenshot,
                ))),
            );
            let _element: Element<'static, AppMessage> = library(&filtered);
            let mut emptied = boot_state(mode);
            update(
                &mut emptied,
                AppMessage::Capture(CaptureMessage::CaptureClipboard),
            );
            let _element: Element<'static, AppMessage> = library(&emptied);
        }
    }

    fn boot_state(mode: ThemeMode) -> AppState {
        boot_with_theme(mode)
    }

    #[test]
    fn tape_filter_pill_toggles_the_grid_and_the_empty_state() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = boot_state(mode);
            update(
                &mut state,
                AppMessage::Capture(CaptureMessage::ToggleLibraryTapeFilter),
            );
            assert!(state.library_tape_filter);
            // No tape-tagged capture in the seed workspace: the empty tape
            // state renders (pills + status page construct cleanly).
            let _element: Element<'static, AppMessage> = library(&state);
            // Tagged captures (both spellings) populate the filtered grid.
            for (index, tag) in ["tape", "MEETING"].iter().enumerate() {
                state.captures.push(Capture {
                    id: format!("cap-tape-{index}"),
                    tags: vec![(*tag).to_owned()],
                    ..boot_state(mode).captures[0].clone()
                });
            }
            let _element: Element<'static, AppMessage> = library(&state);
            // Toggling again disarms the filter and restores the grid.
            update(
                &mut state,
                AppMessage::Capture(CaptureMessage::ToggleLibraryTapeFilter),
            );
            assert!(!state.library_tape_filter);
            let _element: Element<'static, AppMessage> = library(&state);
        }
    }

    #[test]
    fn masonry_partition_balances_heights_and_keeps_reading_order() {
        // A very tall first card must NOT force an empty gap beside it: the
        // greedy partition pushes the following short cards to the other
        // column instead of pairing rows.
        let heights = [300.0f32, 100.0, 100.0, 100.0];
        let (left, right) = masonry_columns(&heights, |h| *h);
        assert_eq!(left, vec![300.0]);
        assert_eq!(right, vec![100.0, 100.0, 100.0]);
        let left_total: f32 = left.iter().sum();
        let right_total: f32 = right.iter().sum();
        assert_eq!(left_total, right_total, "columns stay height-balanced");

        // Reading order is preserved across both columns combined.
        let items: Vec<i32> = (0..9).collect();
        let (left, right) = masonry_columns(&items, |_| 1.0);
        let merged: Vec<i32> = left.iter().chain(right.iter()).copied().collect();
        let mut sorted = merged.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, items);

        // Empty input yields two empty columns.
        let (left, right): (Vec<i32>, Vec<i32>) = masonry_columns(&[], |_| 1.0);
        assert!(left.is_empty() && right.is_empty());
    }

    #[test]
    fn truncate_card_preview_stops_before_tape_sections_after_a_lead() {
        let summary = "A tape of the review.\n\nKey decisions:\n- Ship the beta\n- Freeze scope\n\nHighlights:\n• Zero regressions";
        assert_eq!(truncate_card_preview(summary, 180), "A tape of the review.");
        // Every canonical heading stops after lead prose.
        for heading in [
            "Key decisions:",
            "Key concepts:",
            "Key answers:",
            "Key points:",
            "Open items:",
            "Highlights:",
        ] {
            let preview = format!("Lead summary.\n\n{heading}\n- Detail");
            assert_eq!(
                truncate_card_preview(&preview, 180),
                "Lead summary.",
                "heading {heading}"
            );
        }
        // Heading-first summaries have no lead to keep, so structure stays.
        assert_eq!(
            truncate_card_preview("Key points:\n- Ship Friday\n- Call legal", 180),
            "Key points: - Ship Friday - Call legal"
        );
    }

    #[test]
    fn truncate_card_preview_keeps_short_previews_and_collapses_newlines() {
        assert_eq!(
            truncate_card_preview("Milk, eggs, oat bread", 180),
            "Milk, eggs, oat bread"
        );
        assert_eq!(
            truncate_card_preview("First line.\n\nSecond line.", 180),
            "First line. Second line."
        );
    }

    #[test]
    fn truncate_card_preview_truncates_on_word_boundary_with_ellipsis() {
        let out = truncate_card_preview("one two three four five six seven", 20);
        assert_eq!(out, "one two three four…");
        assert!(out.chars().count() <= 20);
        assert!(out.ends_with('…'));
        assert!(!out.trim_end_matches('…').ends_with(' '));
    }

    #[test]
    fn truncate_card_preview_is_multibyte_utf8_safe() {
        assert_eq!(
            truncate_card_preview("Café ☕ meeting notes and follow ups", 12),
            "Café ☕…"
        );
        assert_eq!(truncate_card_preview("Café ☕", 180), "Café ☕");
        let out = truncate_card_preview("日本語のメモ 次の行 さらに続く", 8);
        assert!(out.ends_with('…'));
        assert!(out.chars().count() <= 8);
    }

    #[test]
    fn library_uses_mobile_image_label_and_capture_preview_suppression() {
        assert_eq!(kind_title(CaptureKind::Screenshot), "Image");
        let mut state = boot_state(ThemeMode::Dark);
        // Distinct summary surfaces as preview.
        let mut cap = state.captures[0].clone();
        cap.title = "Grocery run".to_owned();
        cap.summary = "Milk, eggs, oat bread".to_owned();
        assert_eq!(capture_preview(&cap), Some("Milk, eggs, oat bread"));
        // Summary duplicating title is suppressed when body also prefixes title.
        cap.summary = "Grocery run".to_owned();
        cap.body = "Grocery run tonight".to_owned();
        assert_eq!(capture_preview(&cap), None);
        // Empty workspace renders without panicking in both modes.
        update(&mut state, AppMessage::RequestClearWorkspace);
        update(&mut state, AppMessage::ConfirmClearWorkspace);
        let _empty: Element<'static, AppMessage> = library(&state);
        for frame in 0..=2 {
            let _empty: Element<'static, AppMessage> = library_with_mascot(&state, frame);
        }
    }

    #[test]
    fn enriched_cards_handle_missing_media_duration_and_tags() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_state(mode);
            let mut missing = state.captures[0].clone();
            missing.kind = CaptureKind::Screenshot;
            missing.image_asset = Some("/nonexistent/missing.png".to_owned());
            missing.tags = vec![
                "design".to_owned(),
                "desktop".to_owned(),
                "ui".to_owned(),
                "extra-ignored".to_owned(),
            ];
            let _card = enriched_capture_card(mode, IconPack::Classic, &missing, false);
            let _card_dot = enriched_capture_card(mode, IconPack::DotMatrix, &missing, true);

            let mut voice = state.captures[0].clone();
            voice.kind = CaptureKind::Voice;
            voice.image_asset = None;
            voice.audio_duration = Some("1:42".to_owned());
            // Tape-tagged voice captures read Tape in the card badge.
            let mut tape = voice.clone();
            tape.id = "cap-tape-card".to_owned();
            tape.tags = vec!["tape".to_owned()];
            assert!(is_tape_capture(&tape));
            assert!(!is_tape_capture(&voice));
            state.captures.push(missing);
            state.captures.push(voice);
            state.captures.push(tape);
            let _lib = library_with_mascot(&state, 1);
        }
    }

    #[test]
    fn kind_filter_pill_toggles_off_when_reselected() {
        assert_eq!(
            next_library_kind_filter(None, CaptureKind::Note),
            Some(CaptureKind::Note)
        );
        assert_eq!(
            next_library_kind_filter(Some(CaptureKind::Note), CaptureKind::Note),
            None
        );
        assert_eq!(
            next_library_kind_filter(Some(CaptureKind::Note), CaptureKind::Voice),
            Some(CaptureKind::Voice)
        );
        let mut state = boot_state(ThemeMode::Dark);
        let first = next_library_kind_filter(state.library_filter, CaptureKind::Voice);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectLibraryFilter(first)),
        );
        assert_eq!(state.library_filter, Some(CaptureKind::Voice));
        let second = next_library_kind_filter(state.library_filter, CaptureKind::Voice);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectLibraryFilter(second)),
        );
        assert_eq!(state.library_filter, None);
    }

    #[test]
    fn library_filter_scroll_edges_state_drives_edge_fades() {
        let mut state = boot_state(ThemeMode::Dark);
        assert!(!state.library_can_scroll_left && !state.library_can_scroll_right);
        update(
            &mut state,
            AppMessage::SetLibraryFilterScrollEdges {
                can_scroll_left: false,
                can_scroll_right: true,
            },
        );
        assert!(!state.library_can_scroll_left);
        assert!(state.library_can_scroll_right);
        let _: Element<'static, AppMessage> = library(&state);
        update(
            &mut state,
            AppMessage::SetLibraryFilterScrollEdges {
                can_scroll_left: true,
                can_scroll_right: false,
            },
        );
        let _: Element<'static, AppMessage> = library(&state);
    }
}
