//! Settings destination (Task 4D; split out of `secondary` in Task 4I-2):
//! card-based tabs mirroring Mobile's `Settings*Page.kt` rhythm — sentence-case
//! card titles (`card_title`/`card_description`), `divider_subtle` groupings,
//! and one subject per `surface_panel` card — while preserving every
//! Desktop-specific control: theme pills, Extra dark (OLED), Reduce motion,
//! Clipboard auto-detect, Task due reminders, hotkey/Global shortcut rebinds,
//! SQLite storage with backup/export/import and workspace clear, Peer Sync
//! pairing/LAN/UFW helpers, Essential MCP integration, and About licenses.
//! Load-state preview controls are showcase-only (examples/design_showcase.rs),
//! never rendered here. Styling is delegated to Layer 2 primitives and
//! `styles::*` — no inline style closures. The Extra dark (OLED) and Reduce
//! motion switches are spring-animated pills driven by
//! `MotionState::extra_dark_toggle` / `reduced_motion_toggle`; theme is a
//! Light/Dark pill selector that dispatches `ToggleTheme`.

use crate::app::{AppMessage, AppState, BackupMessage};
use crate::ui::components::controls::{
    ButtonVariant, InputExtras, action_button, labeled_input_advanced, toggle_switch,
};
use crate::ui::components::feedback::{
    compact_copy_button, confirmation_banner, copyable_error_banner,
};
use crate::ui::components::surfaces::{divider_subtle, surface_panel};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use crate::ui::views::meta_pair;
use iced::widget::{Column, Row, column, container, text};
use iced::{Alignment, Element, Length};

use super::{busy_line, card_description, card_title};

/// Settings → Storage tab, mirroring Mobile's `SettingsStoragePage.kt` card
/// rhythm: a "On this device" card (database location + persistence error),
/// a "Backup" card (export/import with the media switch), and the Desktop-only
/// "Workspace" card (clear). Every control keeps its exact app-core message.
pub(super) fn local_storage_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let location = if state.db_location.is_empty() {
        "not opened yet".to_owned()
    } else {
        state.db_location.clone()
    };

    // Card 1 — On this device: the active database location plus the
    // persistence error banner (with its non-destructive dismiss) whenever
    // the store reported a failure.
    let mut device_body: Vec<Element<'a, AppMessage>> = vec![
        card_title(mode, "On this device"),
        card_description(
            mode,
            "Captures, tasks, and collections persist locally; nothing leaves this machine unless Essential MCP is connected.",
        ),
        divider_subtle(mode).into(),
        meta_pair(mode, "Database".to_owned(), location).into(),
    ];
    if let Some(err) = &state.persistence_error {
        device_body.push(copyable_error_banner(
            mode,
            err,
            AppMessage::CopyToClipboard(err.clone()),
        ));
        device_body.push(
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Dismiss persistence error",
                Some(AppMessage::DismissPersistenceError),
            )
            .into(),
        );
    }
    let device_card = surface_panel(
        mode,
        Column::with_children(device_body).spacing(spacing::SM),
    )
    .width(Length::Fill);

    // Card 2 — Backup: one title, one description, the media switch, and the
    // export/import actions with their clean status lines.
    let mut backup_body: Vec<Element<'a, AppMessage>> = vec![
        card_title(mode, "Backup"),
        card_description(
            mode,
            "Export every capture (tags, transcripts, links), task, and collection to a timestamped folder with Markdown notes and a lossless backup.json. With media on below, image and voice files ride along under media/ so an import restores them too. Import merges a backup folder back in — newer local changes win, nothing is deleted.",
        ),
    ];
    if state.backup.export_in_progress {
        backup_body.push(busy_line(mode, "Exporting…"));
    }
    if state.backup.import_in_progress {
        backup_body.push(busy_line(mode, "Importing…"));
    }
    backup_body.push(
        toggle_switch(
            mode,
            "Include images and voice",
            state.backup.backup_include_media,
            |on| AppMessage::Backup(BackupMessage::BackupIncludeMediaToggled(on)),
        )
        .into(),
    );
    backup_body.push(
        text("Copy image and voice files into the backup folder under media/, named by content hash. Off exports text only — imported notes keep transcripts and captions but have no pictures or playable audio.")
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill)
            .into(),
    );
    backup_body.push(
        action_button(
            mode,
            ButtonVariant::Primary,
            "Export backup",
            if state.backup.export_in_progress || state.backup.import_in_progress {
                None
            } else {
                Some(AppMessage::Backup(BackupMessage::ExportBackupRequested))
            },
        )
        .into(),
    );
    match &state.backup.last_export_result {
        Some(Ok(outcome)) => {
            let path = outcome.folder.clone();
            backup_body.push(
                Row::with_children(vec![
                    text(path.clone())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill)
                        .into(),
                    compact_copy_button(mode, AppMessage::CopyToClipboard(path)),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .into(),
            );
            backup_body.push(
                text(format!(
                    "Media: {} of {} files exported ({} skipped).",
                    outcome.media_exported, outcome.media_referenced, outcome.media_skipped
                ))
                .font(UI_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
            );
        }
        Some(Err(err)) => {
            backup_body.push(copyable_error_banner(
                mode,
                err,
                AppMessage::CopyToClipboard(err.clone()),
            ));
        }
        None => {}
    }
    backup_body.push(divider_subtle(mode).into());
    backup_body.push(
        container(labeled_input_advanced(
            mode,
            "BACKUP FOLDER OR backup.json PATH",
            "/home/user/exports/essencia-backup-20261212-093000",
            state.backup.backup_import_path.as_str(),
            |path| AppMessage::Backup(BackupMessage::BackupImportPathChanged(path)),
            InputExtras {
                hint: None,
                mono: true,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
    );
    backup_body.push(
        action_button(
            mode,
            ButtonVariant::Secondary,
            "Import backup",
            if state.backup.import_in_progress
                || state.backup.export_in_progress
                || state.backup.backup_import_path.trim().is_empty()
            {
                None
            } else {
                Some(AppMessage::Backup(BackupMessage::ImportBackupRequested))
            },
        )
        .into(),
    );
    match &state.backup.last_import_result {
        Some(Ok(outcome)) => {
            backup_body.push(
                text(outcome.summary_line())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill)
                    .into(),
            );
        }
        Some(Err(err)) => {
            backup_body.push(copyable_error_banner(
                mode,
                err,
                AppMessage::CopyToClipboard(err.clone()),
            ));
        }
        None => {}
    }
    let backup_card = surface_panel(
        mode,
        Column::with_children(backup_body).spacing(spacing::SM),
    )
    .width(Length::Fill);

    // Card 3 — Workspace (Desktop-only): clear the local workspace behind an
    // inline two-step confirmation (never a modal).
    let mut workspace_body: Vec<Element<'a, AppMessage>> = vec![
        card_title(mode, "Workspace"),
        card_description(
            mode,
            "Clear empties local captures, tasks, and collections.",
        ),
        divider_subtle(mode).into(),
    ];
    if state.confirming_clear_workspace {
        workspace_body.push(confirmation_banner(
            mode,
            "Clear the local workspace?",
            "This permanently deletes every local capture, task, event, and collection on this device. It cannot be undone.",
            "Clear workspace",
            AppMessage::ConfirmClearWorkspace,
            AppMessage::CancelClearWorkspace,
        ));
    } else {
        workspace_body.push(
            action_button(
                mode,
                ButtonVariant::Destructive,
                "Clear workspace",
                if state.sync_status.connected {
                    None
                } else {
                    Some(AppMessage::RequestClearWorkspace)
                },
            )
            .into(),
        );
    }
    let workspace_card = surface_panel(
        mode,
        Column::with_children(workspace_body).spacing(spacing::SM),
    )
    .width(Length::Fill);

    column![device_card, backup_card, workspace_card]
        .spacing(spacing::MD)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::SettingsTab;
    use crate::app::{ThemeMode, boot_with_theme, update, update_with_effects};
    use crate::ui::views::settings::settings;
    #[test]
    fn settings_surfaces_db_location_and_persistence_error_with_dismiss() {
        let mut state = boot_with_theme(ThemeMode::Light);
        // Before any load: the section renders the honest "not opened yet"
        // placeholder.
        let _ = settings(&state);
        state.db_location = "in-memory".to_owned();
        let _ = settings(&state);

        state.persistence_error = Some("db locked".to_owned());
        let _ = settings(&state);
        update(&mut state, AppMessage::DismissPersistenceError);
        assert!(state.persistence_error.is_none());
        let _ = settings(&state);

        // Persistence failures from the store render the same banner.
        update(
            &mut state,
            AppMessage::PersistenceFailed("write failed".to_owned()),
        );
        assert_eq!(state.persistence_error.as_deref(), Some("write failed"));
        let _ = settings(&state);
    }

    #[test]
    fn settings_clear_workspace_requires_confirmation_and_cancel_is_inert() {
        let mut state = boot_with_theme(ThemeMode::Light);
        assert!(!state.captures.is_empty());
        update(&mut state, AppMessage::RequestClearWorkspace);
        assert!(state.confirming_clear_workspace);
        let _ = settings(&state);
        update(&mut state, AppMessage::CancelClearWorkspace);
        assert!(!state.confirming_clear_workspace);
        assert!(!state.captures.is_empty());
        assert!(!state.tasks.is_empty());
        assert!(!state.collections.is_empty());

        update(&mut state, AppMessage::RequestClearWorkspace);
        update(&mut state, AppMessage::ConfirmClearWorkspace);
        assert!(!state.confirming_clear_workspace);
        assert!(state.captures.is_empty());
        assert!(state.tasks.is_empty());
        assert!(state.collections.is_empty());
        assert!(state.selected_capture.is_none());
        let _ = settings(&state);
    }

    #[test]
    fn settings_storage_export_block_constructs_in_every_export_state() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            update(
                &mut state,
                AppMessage::SelectSettingsTab(Some(SettingsTab::Storage)),
            );
            // Idle: no request yet, button enabled.
            assert!(!state.backup.export_in_progress);
            assert!(state.backup.last_export_result.is_none());
            let _ = settings(&state);
            // Exporting: badge renders and the button goes inert.
            update_with_effects(
                &mut state,
                AppMessage::Backup(BackupMessage::ExportBackupRequested),
            );
            assert!(state.backup.export_in_progress);
            let _ = settings(&state);
            // Succeeded: exported path row + copy button.
            update(
                &mut state,
                AppMessage::Backup(BackupMessage::ExportBackupFinished(Ok(crate::app::BackupExportOutcome {
                    folder:
                        "/home/user/.local/share/essencia/exports/essencia-backup-20261209-101500"
                            .to_owned(),
                    media_referenced: 2,
                    media_exported: 2,
                    media_skipped: 0,
                }))),
            );
            // Import block renders in its idle state too.
            let _ = settings(&state);
            assert!(!state.backup.export_in_progress);
            let _ = settings(&state);
            // Failed: copyable error banner instead of a path row.
            update_with_effects(
                &mut state,
                AppMessage::Backup(BackupMessage::ExportBackupRequested),
            );
            update(
                &mut state,
                AppMessage::Backup(BackupMessage::ExportBackupFinished(Err(
                    "create export folder failed: permission denied".to_owned(),
                ))),
            );
            let _ = settings(&state);
        }
    }
}
