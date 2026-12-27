//! Keyboard focus routing, Quick Capture field cycling, and Search scroll following.

use crate::app::{AppMessage, AppState, CaptureMessage, QuickCaptureField};
use crate::ui::views;
use iced::Task;

/// Dispatches keyboard focus to the Spotlight search input
/// ([`views::search_input_id`]).
pub fn focus_search_task() -> Task<AppMessage> {
    iced::widget::operation::focus(views::search_input_id())
}

/// Dispatches keyboard focus to the Quick Capture TITLE field
/// ([`views::quick_capture_title_id`]) so the first keystroke writes the title.
pub fn focus_quick_capture_task() -> Task<AppMessage> {
    iced::widget::operation::focus(views::quick_capture_title_id())
}

/// Stable focus [`iced::widget::Id`] for a [`QuickCaptureField`] — TITLE,
/// DETAILS, or TASK DUE — the three fields `Tab`/`Shift+Tab` cycles through
/// while Quick Capture is open (`Task 4L-2`).
pub fn quick_capture_field_id(field: QuickCaptureField) -> iced::widget::Id {
    match field {
        QuickCaptureField::Title => views::quick_capture_title_id(),
        QuickCaptureField::Details => views::quick_capture_details_id(),
        QuickCaptureField::Due => views::quick_capture_due_id(),
    }
}

/// Dispatches keyboard focus to whichever [`QuickCaptureField`] app-core
/// currently tracks after a `QuickCaptureCycleField` transition.
pub fn quick_capture_field_focus_task(field: QuickCaptureField) -> Task<AppMessage> {
    iced::widget::operation::focus(quick_capture_field_id(field))
}

/// Keyboard-only fallback for `Tab`/`Shift+Tab` outside Quick Capture:
/// dispatches Iced's native `focus_next`/`focus_previous` operations, which
/// wrap around every focusable widget in the tree (Phase 7 audit: Iced 0.14
/// registers focus only for `text_input`/`text_editor` — buttons and other
/// controls stay unreachable by keyboard upstream, documented honestly in
/// `docs/ACCESSIBILITY.md` rather than papered over).
pub fn focus_cycle_task(reverse: bool) -> Task<AppMessage> {
    if reverse {
        iced::widget::operation::focus_previous()
    } else {
        iced::widget::operation::focus_next()
    }
}

/// Pure routing gate for the `Tab`/`Shift+Tab` keystroke: `Some(reverse)`
/// when a `QuickCaptureCycleField` message must fall back to native focus
/// cycling because Quick Capture is CLOSED (previously the keystroke was
/// dropped, so main views had no keyboard traversal at all), `None` when the
/// Quick Capture drawer owns the cycle or the message is not a cycle.
pub fn focus_cycle_fallback(quick_capture_open: bool, message: &AppMessage) -> Option<bool> {
    match message {
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse })
            if !quick_capture_open =>
        {
            Some(*reverse)
        }
        _ => None,
    }
}

/// Proportional vertical scroll offset (`0.0` = first row at the top, `1.0` =
/// last row at the bottom) for the highlighted Spotlight result. Pure and
/// total-guarded: `total == 0` (no results) or a single row yields `0.0`, and
/// an out-of-range selection clamps into `[0.0, 1.0]`.
pub fn search_scroll_ratio(selected: usize, total: usize) -> f32 {
    if total <= 1 {
        return 0.0;
    }
    let last = total - 1;
    selected.min(last) as f32 / last as f32
}

/// Snaps the Spotlight results scrollable ([`views::search_results_scroll_id`])
/// to a proportional [`iced::widget::scrollable::RelativeOffset`], keeping the
/// highlighted row inside the viewport while `↑↓` walks the list.
pub fn search_scroll_snap_task(ratio: f32) -> Task<AppMessage> {
    iced::widget::operation::snap_to(
        views::search_results_scroll_id(),
        iced::widget::scrollable::RelativeOffset {
            x: 0.0,
            y: ratio.clamp(0.0, 1.0),
        },
    )
}

/// Whether a transition must snap the Spotlight results viewport: Search is
/// still open after the transition and either the highlighted index moved
/// (`SearchMoveSelection`) or the query changed and reset it
/// (`SearchQueryChanged`). Pure predicate so tests can gate the routing.
pub fn search_scroll_follow_needed(
    index_before: usize,
    query_changed: bool,
    state_after: &AppState,
) -> bool {
    state_after.search_overlay.search_open
        && (query_changed || index_before != state_after.search_overlay.search_selected_index)
}

/// Whether a transition must (re-)dispatch focus to the Spotlight input:
/// Search just opened (closed → open) or the query was cleared to empty
/// while open. Ordinary non-empty typing keystrokes never refocus, so the
/// caret position and selection stay untouched while typing.
pub fn search_should_refocus(
    open_before: bool,
    query_before: &str,
    state_after: &AppState,
) -> bool {
    if !state_after.search_overlay.search_open {
        return false;
    }
    let opened = !open_before;
    let cleared_to_empty = !query_before.trim().is_empty()
        && state_after.search_overlay.search_query.trim().is_empty();
    opened || cleared_to_empty
}

/// Whether a transition must dispatch focus to the Quick Capture TITLE:
/// only the closed → open transition (Ctrl+N, the sidebar button, or the
/// `--overlay quick-capture` boot path). Typing inside the drawer never
/// refocuses, so the caret in TITLE/DETAILS/TASK DUE stays put.
pub fn quick_capture_should_focus(open_before: bool, state_after: &AppState) -> bool {
    !open_before && state_after.quick_capture_open
}

/// Which overlay input a shell transition must dispatch focus to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTarget {
    /// The Spotlight search input ([`views::search_input_id`]).
    Search,
    /// The Quick Capture TITLE field ([`views::quick_capture_title_id`]).
    QuickCapture,
}

/// Resolve the [`FocusTarget`] (if any) a transition dispatches: the Spotlight
/// input when Search opens or its query clears to empty while open, and the
/// Quick Capture TITLE when that drawer opens. Ordinary typing yields `None`,
/// so caret positions are never disturbed.
pub fn focus_target(
    search_open_before: bool,
    capture_open_before: bool,
    query_before: &str,
    state_after: &AppState,
) -> Option<FocusTarget> {
    if search_should_refocus(search_open_before, query_before, state_after) {
        Some(FocusTarget::Search)
    } else if quick_capture_should_focus(capture_open_before, state_after) {
        Some(FocusTarget::QuickCapture)
    } else {
        None
    }
}

/// Dispatch the focus [`Task`] paired with a [`FocusTarget`].
pub fn focus_task_for(target: FocusTarget) -> Task<AppMessage> {
    match target {
        FocusTarget::Search => focus_search_task(),
        FocusTarget::QuickCapture => focus_quick_capture_task(),
    }
}
