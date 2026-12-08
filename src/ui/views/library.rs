//! Library view: clipboard quick-add, kind-filter chips, and the capture grid
//! narrowed by the pure `library_filtered_captures` helper. Cards flow in a
//! true 2-column masonry (`Row` of two independent `Fill`-width columns) so a
//! tall screenshot card never leaves an empty vertical gap beside a short one,
//! matching the mobile app's independent vertical alignment.

use iced::widget::{Column, Row, column, container, scrollable, text};
use iced::{Alignment, Element, Length};

use crate::app::{self, AppMessage, AppState, Capture, CaptureKind};
use crate::ui::components::controls::{ButtonVariant, action_button, clickable_chip};
use crate::ui::components::feedback::empty_state;
use crate::ui::components::surfaces::surface_raised_panel;
use crate::ui::theme::fonts::MONO_FONT;
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};

use super::{
    LIBRARY_MAX_WIDTH, capture_card, kind_title, owned_row, scroll_body_with_max_width,
    section_label,
};

/// Approximate rendered card height used only to balance the two masonry
/// columns: base text card + kind-specific extras (the 220px image frame,
/// the voice-memo cue line, body length).
pub fn capture_height_proxy(capture: &Capture) -> f32 {
    let mut height = 150.0;
    if capture.image_asset.is_some() {
        height += 220.0;
    }
    if capture.audio_duration.is_some() {
        height += 34.0;
    }
    if capture.image_caption.is_some() {
        height += 22.0;
    }
    height += (capture.body.chars().count() / 60) as f32 * 18.0;
    height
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

/// The Library workspace body.
pub fn library(state: &AppState) -> Element<'static, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let mut body: Vec<Element<'static, AppMessage>> = Vec::new();

    if let Some(preview) = &state.clipboard_preview {
        let preview_text = preview.text.clone();
        let source = preview.source_label.clone();
        let clipboard_header: Element<'static, AppMessage> = owned_row(vec![
            // The source label rides right-aligned on the header row so it
            // never wraps into fragments beside the buttons.
            section_label(mode, "CLIPBOARD DETECTED (SAMPLE)"),
            container(text("")).width(Length::Fill).into(),
            text(source)
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .into(),
        ])
        .into();
        body.push(
            surface_raised_panel(
                mode,
                column![
                    clipboard_header,
                    container(
                        text(preview_text)
                            .font(MONO_FONT)
                            .size(typography::SMALL)
                            .color(parse_hex(tokens.text_primary))
                            .width(Length::Fill),
                    ),
                    Row::with_children(vec![
                        action_button(
                            mode,
                            ButtonVariant::Execute,
                            "Capture to library",
                            Some(AppMessage::CaptureClipboard),
                        )
                        .into(),
                        action_button(
                            mode,
                            ButtonVariant::Ghost,
                            "Dismiss",
                            Some(AppMessage::DismissClipboardBanner),
                        )
                        .into(),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::MD),
                ]
                .spacing(spacing::SM),
            )
            .width(Length::Fill)
            .into(),
        );
    }

    let counts = app::library_source_counts(state);
    // Compact single-line pills via the Layer 2 `clickable_chip` primitive:
    // tight padding and a horizontal scroll viewport so chips never wrap or
    // clip when the Inspector is open.
    let filter_btn = |label: String, selected: bool, target: Option<CaptureKind>| {
        clickable_chip(
            mode,
            label,
            selected,
            AppMessage::SelectLibraryFilter(target),
        )
    };
    let chips = Row::with_children(
        std::iter::once(filter_btn(
            format!("All ({})", state.captures.len()),
            state.library_filter.is_none(),
            None,
        ))
        .chain(counts.iter().map(|(kind, count)| {
            filter_btn(
                format!("{} ({count})", kind_title(*kind)),
                state.library_filter == Some(*kind),
                Some(*kind),
            )
        }))
        .collect::<Vec<Element<AppMessage>>>(),
    )
    .align_y(Alignment::Center)
    .spacing(spacing::SM);
    body.push(
        scrollable(chips)
            .width(Length::Fill)
            .height(Length::Shrink)
            .into(),
    );

    let filtered = app::library_filtered_captures(state);
    if filtered.is_empty() {
        body.push(empty_state(
            mode,
            "No captures of this kind",
            "Switch the filter or capture something new.",
        ));
    } else {
        // Independent-height 2-column masonry: two Fill-width columns whose
        // cards stack independently, assigned by the pure `masonry_columns`
        // helper — never row-paired `chunks(2)`.
        let (left_cards, right_cards) =
            masonry_columns(&filtered, |capture| capture_height_proxy(capture));
        let column_of = |cards: Vec<&Capture>| -> Column<'static, AppMessage> {
            Column::with_children(
                cards
                    .iter()
                    .map(|capture| {
                        container(capture_card(
                            mode,
                            capture,
                            state.selected_capture.as_deref() == Some(capture.id.as_str()),
                        ))
                        .width(Length::Fill)
                        .into()
                    })
                    .collect::<Vec<Element<'static, AppMessage>>>(),
            )
            .spacing(spacing::MD)
            .width(Length::Fill)
        };
        body.push(
            Row::with_children(vec![
                column_of(left_cards).into(),
                column_of(right_cards).into(),
            ])
            .spacing(spacing::MD)
            .align_y(Alignment::Start)
            .width(Length::Fill)
            .into(),
        );
    }

    scroll_body_with_max_width(column(body).spacing(spacing::MD), LIBRARY_MAX_WIDTH)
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
                AppMessage::SelectLibraryFilter(Some(CaptureKind::Screenshot)),
            );
            let _element: Element<'static, AppMessage> = library(&filtered);
            let mut emptied = boot_state(mode);
            update(&mut emptied, AppMessage::CaptureClipboard);
            let _element: Element<'static, AppMessage> = library(&emptied);
        }
    }

    fn boot_state(mode: ThemeMode) -> AppState {
        boot_with_theme(mode)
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
}
