//! Trash destination (Slice 3): the 30-day holding pen for soft-deleted
//! captures. Every row shows the honest days-remaining countdown (mono
//! `CAPTION`) and offers Restore (`Primary`) plus Delete permanently
//! (destructive). `Empty trash` sits in the header with an inline
//! confirmation — never a modal — and an honest [`empty_state`] when Trash
//! is quiet. All styling rides shared Layer 2 primitives; zero inline style
//! closures, and no Execute fill: Trash actions are monochrome/red per
//! DESIGN_SYSTEM §0.
//!
//! The countdown reuses the pure core helper [`crate::app::trash_days_remaining`],
//! whose signature carries a `chrono::NaiveDateTime` — the only way Layer 2
//! can feed the wall clock to Layer 1 without a services import (the
//! boundaries test enforces no `crate::services`).

use chrono::{Local, NaiveDateTime};
use iced::widget::{Column, column, mouse_area, text};
use iced::{Alignment, Element, Length};

use crate::app::{
    AppMessage, AppState, Capture, CaptureMessage, ContextMenuTarget, IconPack, ThemeMode,
    trash_days_remaining,
};
use crate::ui::components::controls::{
    ButtonVariant, action_button, button_with_tooltip, svg_icon_button,
};
use crate::ui::components::feedback::{confirmation_banner, empty_state_with_mascot};
use crate::ui::components::surfaces::{
    divider_subtle, list_row_button, page_header, surface_panel,
};
use crate::ui::icons::{PicaPose, UiIcon};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};

use super::{kind_title, owned_row, scroll_body, section_label};

/// Pure countdown copy for one trashed capture, testable with a fixed clock:
/// `"23 days left"`, `"purges today"` at day zero, and an honest fallback
/// when the stamp is missing (should never happen for Trash rows).
pub fn days_remaining_label(deleted_at: Option<&str>, now: NaiveDateTime) -> String {
    match trash_days_remaining(deleted_at, now) {
        Some(0) => "purges today".to_owned(),
        Some(days) => format!("{days} days left"),
        None => "no trash stamp".to_owned(),
    }
}

/// One Trash row: title (`"(untitled)"` fallback) over compact kind +
/// days-remaining mono meta inside the shared list-row chrome so narrow
/// windows never crush titles, paired with Restore (`Primary`) and a
/// pack-aware `UiIcon::Delete` icon button. A permanent delete raises the
/// shared inline [`confirmation_banner`].
fn trash_row(
    mode: ThemeMode,
    pack: IconPack,
    capture: &Capture,
    days_label: String,
    confirming_delete: bool,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let title = if capture.title.trim().is_empty() {
        "(untitled)".to_owned()
    } else {
        capture.title.clone()
    };
    let row = list_row_button(
        mode,
        false,
        column![
            text(title)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_display))
                .width(Length::Fill),
            text(format!(
                "{} · {}",
                kind_title(capture.kind).to_uppercase(),
                days_label
            ))
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted)),
        ]
        .spacing(2.0)
        .width(Length::Fill),
        None,
    );
    if confirming_delete {
        let confirmation = confirmation_banner(
            mode,
            "Delete this capture permanently?",
            "This permanently removes the capture, its linked tasks, collection memberships, and media file. It cannot be undone.",
            "Delete permanently",
            AppMessage::Capture(CaptureMessage::ConfirmPermanentlyDeleteCapture(
                capture.id.clone(),
            )),
            AppMessage::Capture(CaptureMessage::CancelPermanentlyDeleteCapture),
        );
        return column![
            mouse_area(row).on_right_press(AppMessage::OpenContextMenu(
                ContextMenuTarget::Capture(capture.id.clone())
            )),
            confirmation,
        ]
        .spacing(spacing::XS)
        .into();
    }
    let delete_btn = button_with_tooltip(
        mode,
        svg_icon_button(
            mode,
            pack,
            UiIcon::Delete,
            false,
            16.0,
            ButtonVariant::Ghost,
            Some(AppMessage::Capture(
                CaptureMessage::RequestPermanentlyDeleteCapture(capture.id.clone()),
            )),
        ),
        "Delete permanently",
    );
    let actions = owned_row(vec![
        row,
        action_button(
            mode,
            ButtonVariant::Primary,
            "Restore",
            Some(AppMessage::Capture(CaptureMessage::RestoreCapture(
                capture.id.clone(),
            ))),
        )
        .into(),
        delete_btn,
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::SM);
    mouse_area(actions)
        .on_right_press(AppMessage::OpenContextMenu(ContextMenuTarget::Capture(
            capture.id.clone(),
        )))
        .into()
}

/// The Trash view body for [`crate::app::WorkspaceView::Trash`].
pub fn trash(state: &AppState) -> Element<'_, AppMessage> {
    trash_with_mascot(state, 0)
}

/// The Trash view body carrying an explicit Pica mascot animation frame
/// (`0..=2`).
pub fn trash_with_mascot(state: &AppState, mascot_frame: u8) -> Element<'_, AppMessage> {
    let mode = state.theme;
    let icon_pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let now = Local::now().naive_local();

    let empty_trash_button = action_button(
        mode,
        ButtonVariant::Secondary,
        "Empty trash",
        if state.trashed_captures.is_empty() || state.confirming_empty_trash {
            None
        } else {
            Some(AppMessage::Capture(CaptureMessage::RequestEmptyTrash))
        },
    );

    let mut content: Vec<Element<AppMessage>> = vec![
        column![
            page_header(mode, "Trash", Some(empty_trash_button.into())),
            text("Trashed captures are removed automatically after 30 days.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted)),
        ]
        .spacing(spacing::XS)
        .into(),
    ];

    if state.confirming_empty_trash {
        let count = state.trashed_captures.len();
        content.push(confirmation_banner(
            mode,
            "Empty the Trash?",
            format!(
                "This permanently removes {} trashed capture{}, their linked tasks, collection memberships, and media files. It cannot be undone.",
                count,
                if count == 1 { "" } else { "s" }
            ),
            "Empty trash",
            AppMessage::Capture(CaptureMessage::ConfirmEmptyTrash),
            AppMessage::Capture(CaptureMessage::CancelEmptyTrash),
        ));
    }

    let panel: Element<AppMessage> = if state.trashed_captures.is_empty() {
        empty_state_with_mascot(
            mode,
            PicaPose::Trash,
            mascot_frame,
            "Trash is empty",
            "Deleted captures appear here before permanent removal.",
            None,
        )
    } else {
        let mut rows: Vec<Element<AppMessage>> = Vec::new();
        for (index, capture) in state.trashed_captures.iter().enumerate() {
            let row = trash_row(
                mode,
                icon_pack,
                capture,
                days_remaining_label(capture.deleted_at.as_deref(), now),
                state.confirming_permanent_delete_id.as_deref() == Some(capture.id.as_str()),
            );
            let row = if index > 0 {
                column![divider_subtle(mode), row]
                    .spacing(spacing::XS)
                    .into()
            } else {
                row
            };
            rows.push(row);
        }
        surface_panel(
            mode,
            Column::with_children(
                std::iter::once(section_label(mode, "TRASHED CAPTURES"))
                    .chain(rows)
                    .collect::<Vec<Element<AppMessage>>>(),
            )
            .spacing(spacing::XS),
        )
        .width(Length::Fill)
        .into()
    };
    content.push(panel);

    // Row right-press raises the same capture context menu as the cards.
    scroll_body(Column::with_children(content).spacing(spacing::MD))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, WorkspaceView, boot_with_theme, update};
    use chrono::{NaiveDate, NaiveTime};

    fn clock(year: i32, month: u32, day: u32) -> NaiveDateTime {
        NaiveDateTime::new(
            NaiveDate::from_ymd_opt(year, month, day).expect("valid date"),
            NaiveTime::from_hms_opt(10, 0, 0).expect("valid time"),
        )
    }

    #[test]
    fn days_remaining_label_counts_down_the_30_day_window() {
        assert_eq!(
            days_remaining_label(Some("2026-12-01T10:00:00"), clock(2026, 12, 9)),
            "22 days left"
        );
        assert_eq!(
            days_remaining_label(Some("2026-12-09T10:00:00"), clock(2026, 12, 9)),
            "30 days left"
        );
        assert_eq!(
            days_remaining_label(Some("2026-11-09T10:00:00"), clock(2026, 12, 9)),
            "purges today"
        );
        assert_eq!(
            days_remaining_label(None, clock(2026, 12, 9)),
            "no trash stamp"
        );
    }

    #[test]
    fn trash_view_renders_rows_and_empty_state_across_themes() {
        // Empty Trash: honest empty state in every theme.
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let state = boot_with_theme(mode);
            assert!(state.trashed_captures.is_empty());
            let _element: Element<'_, AppMessage> = trash(&state);
        }
        // Non-empty: rows with countdown + Restore/Delete dispatch.
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = boot_with_theme(mode);
            let id = state.captures[0].id.clone();
            update(
                &mut state,
                AppMessage::Capture(CaptureMessage::TrashCapture(id)),
            );
            assert_eq!(state.trashed_captures.len(), 1);
            let _element: Element<'_, AppMessage> = trash(&state);
        }
    }

    #[test]
    fn empty_trash_confirmation_is_inline_and_cancelable() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let id = state.captures[0].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::TrashCapture(id)),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::RequestEmptyTrash),
        );
        assert!(
            state.confirming_empty_trash,
            "core raises the inline confirm"
        );
        let _: Element<'_, AppMessage> = trash(&state);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::CancelEmptyTrash),
        );
        assert!(!state.confirming_empty_trash);
        let _: Element<'_, AppMessage> = trash(&state);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::RequestEmptyTrash),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ConfirmEmptyTrash),
        );
        assert!(
            state.trashed_captures.is_empty(),
            "confirm purges everything"
        );
        let _: Element<'_, AppMessage> = trash(&state);
    }

    #[test]
    fn permanent_delete_requires_confirmation_and_cancel_is_inert() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let id = state.captures[0].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::TrashCapture(id.clone())),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::RequestPermanentlyDeleteCapture(id.clone())),
        );
        assert_eq!(
            state.confirming_permanent_delete_id.as_deref(),
            Some(id.as_str())
        );
        assert_eq!(state.trashed_captures.len(), 1);
        let _: Element<'_, AppMessage> = trash(&state);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::CancelPermanentlyDeleteCapture),
        );
        assert!(state.confirming_permanent_delete_id.is_none());
        assert_eq!(state.trashed_captures.len(), 1);
        let _: Element<'_, AppMessage> = trash(&state);

        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::RequestPermanentlyDeleteCapture(id.clone())),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ConfirmPermanentlyDeleteCapture(id.clone())),
        );
        assert!(state.confirming_permanent_delete_id.is_none());
        assert!(state.trashed_captures.is_empty());
        assert!(state.captures.iter().all(|capture| capture.id != id));
        let _: Element<'_, AppMessage> = trash(&state);
    }

    #[test]
    fn restore_dispatch_returns_capture_to_the_active_list() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let id = state.captures[0].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::TrashCapture(id.clone())),
        );
        assert!(state.captures.iter().all(|c| c.id != id));
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::RestoreCapture(id.clone())),
        );
        assert!(state.captures.iter().any(|c| c.id == id));
        assert!(state.trashed_captures.is_empty());
    }

    #[test]
    fn trash_reachable_via_sidebar_navigation() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        update(&mut state, AppMessage::SelectNav(WorkspaceView::Trash));
        assert_eq!(state.view, WorkspaceView::Trash);
        let _element: Element<'_, AppMessage> = trash(&state);
    }

    #[test]
    fn trash_handles_untitled_capture_and_mascot_frames() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        for frame in 0..=2 {
            let _empty: Element<'_, AppMessage> = trash_with_mascot(&state, frame);
        }
        state.captures[0].title = "   ".to_owned();
        let id = state.captures[0].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::TrashCapture(id)),
        );
        let _row: Element<'_, AppMessage> = trash_with_mascot(&state, 1);
    }
}
