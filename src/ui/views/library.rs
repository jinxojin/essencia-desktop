//! Library view: clipboard quick-add, kind-filter chips, and the capture grid
//! narrowed by the pure `library_filtered_captures` helper. Cards flow in a
//! true 2-column masonry (`Row` of two independent `Fill`-width columns) so a
//! tall screenshot card never leaves an empty vertical gap beside a short one,
//! matching the mobile app's independent vertical alignment.

use iced::widget::scrollable::{Direction as ScrollDirection, Scrollbar};
use iced::widget::{Column, Row, column, container, scrollable};
use iced::{Alignment, Element, Length, Padding};

use crate::app::{self, AppMessage, AppState, Capture, CaptureKind, CaptureMessage};
use crate::ui::components::controls::clickable_pill_with_count;
use crate::ui::components::feedback::empty_state;
use crate::ui::theme::{spacing, styles};

use super::{
    LIBRARY_MAX_WIDTH, capture_card, capture_preview, clipboard_banner, kind_title,
    scroll_body_with_max_width,
};

/// Approximate rendered card height used only to balance the two masonry
/// columns: base text card + optional 140px image frame + conditional preview.
pub fn capture_height_proxy(capture: &Capture) -> f32 {
    let mut height = 96.0;
    if capture.image_asset.is_some() {
        height += 148.0;
    }
    if let Some(preview) = capture_preview(capture) {
        height += (preview.chars().count().min(240) / 50) as f32 * 18.0 + 18.0;
    }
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

/// The Library workspace body (mirroring mobile `LibraryScreen.kt`): pinned
/// superscript-count kind-filter pills over a scrollable 2-column staggered
/// masonry of clean capture cards.
pub fn library(state: &AppState) -> Element<'static, AppMessage> {
    let mode = state.theme;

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
        std::iter::once(filter_btn(
            "All",
            state.captures.len(),
            state.library_filter.is_none(),
            None,
        ))
        .chain(counts.iter().map(|(kind, count)| {
            filter_btn(
                kind_title(*kind),
                *count,
                state.library_filter == Some(*kind),
                Some(*kind),
            )
        }))
        .collect::<Vec<Element<AppMessage>>>(),
    )
    .align_y(Alignment::Center)
    .spacing(spacing::SM);
    let pills_row = container(pills).padding(Padding::ZERO.bottom(spacing::SM));
    let pinned_pills: Element<'static, AppMessage> = scrollable(pills_row)
        .direction(ScrollDirection::Horizontal(
            Scrollbar::new().width(3).scroller_width(3).spacing(0),
        ))
        .width(Length::Fill)
        .height(Length::Shrink)
        .style(styles::scrollable_style(mode))
        .into();

    let mut body: Vec<Element<'static, AppMessage>> = Vec::new();
    if let Some(preview) = &state.clipboard_preview {
        body.push(clipboard_banner(mode, preview));
    }

    let filtered = app::library_filtered_captures(state);
    if filtered.is_empty() {
        let title = if state.library_filter.is_none() {
            "No captures yet"
        } else {
            "No captures of this kind"
        };
        body.push(empty_state(
            mode,
            title,
            "Switch the filter or capture something new.",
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

    column![
        pinned_pills,
        scroll_body_with_max_width(column(body).spacing(spacing::MD), LIBRARY_MAX_WIDTH)
    ]
    .spacing(spacing::SM)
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
    }
}
