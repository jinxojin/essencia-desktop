//! Settings → Storage tab, mirroring Mobile's `SettingsStoragePage.kt` card
//! rhythm: an "On this device" card (database location + honest `AppState`
//! counts + persistence error) and a "Backup" card (export/import with status
//! chips, media switch, and native OS file picker). Zero `std::fs` calls
//! inside the view layer.

use crate::app::{AppMessage, AppState, BackupMessage};
use crate::ui::components::controls::{ButtonVariant, action_button, chip, toggle_switch};
use crate::ui::components::feedback::{compact_copy_button, copyable_error_banner};
use crate::ui::components::surfaces::{card_header, divider_subtle};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use crate::ui::views::{meta_pair, section_label};
use iced::widget::{Column, Row, column, text, text_input};
use iced::{Alignment, Element, Length};

use super::{busy_line, card_description, settings_card};

pub(super) fn local_storage_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let location = if state.db_location.is_empty() {
        "not opened yet".to_owned()
    } else {
        state.db_location.clone()
    };
    let storage_mode = if state.store_backed {
        "SQLite (local)"
    } else {
        "In-memory session"
    };

    // Card 1 — On this device: honest metrics from AppState only (no std::fs).
    let mut device_body: Vec<Element<'a, AppMessage>> = vec![
        card_header(mode, "On this device", None),
        divider_subtle(mode).into(),
        meta_pair(mode, "Mode".to_owned(), storage_mode.to_owned()).into(),
        meta_pair(mode, "Database".to_owned(), location).into(),
        divider_subtle(mode).into(),
        meta_pair(
            mode,
            "Captures".to_owned(),
            state.captures.len().to_string(),
        )
        .into(),
        meta_pair(mode, "Tasks".to_owned(), state.tasks.len().to_string()).into(),
        meta_pair(
            mode,
            "Collections".to_owned(),
            state.collections.len().to_string(),
        )
        .into(),
        meta_pair(mode, "Events".to_owned(), state.events.len().to_string()).into(),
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
    let device_card = settings_card(
        mode,
        Column::with_children(device_body).spacing(spacing::SM),
    );

    // Card 2 — Backup: clear status chip in header, media toggle, tidy
    // Export and Import sections.
    let backup_status_chip: Option<Element<'a, AppMessage>> = if state.backup.export_in_progress {
        Some(chip(mode, "Exporting…", true))
    } else if state.backup.import_in_progress {
        Some(chip(mode, "Importing…", true))
    } else if matches!(state.backup.last_export_result, Some(Err(_)))
        || matches!(state.backup.last_import_result, Some(Err(_)))
    {
        Some(chip(mode, "Last action failed", false))
    } else if state.backup.last_export_result.is_some() || state.backup.last_import_result.is_some()
    {
        Some(chip(mode, "Up to date", false))
    } else {
        None
    };

    let mut backup_body: Vec<Element<'a, AppMessage>> = vec![
        card_header(mode, "Backup", backup_status_chip),
        card_description(
            mode,
            "Export or import backup.json. Imports merge with local data.",
        ),
        divider_subtle(mode).into(),
    ];
    if state.backup.export_in_progress {
        backup_body.push(busy_line(mode, "Exporting…"));
    }
    if state.backup.import_in_progress {
        backup_body.push(busy_line(mode, "Importing…"));
    }
    backup_body.push(
        Row::with_children(vec![
            column![
                text("Include images and voice")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::BODY)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill),
                text("Bundle media/ sidecar.")
                    .font(UI_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            ]
            .width(Length::Fill)
            .into(),
            toggle_switch(mode, "", state.backup.backup_include_media, |on| {
                AppMessage::Backup(BackupMessage::BackupIncludeMediaToggled(on))
            })
            .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::MD)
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
                    chip(mode, "Exported", false),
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
    let browse_disabled = state.backup.browsing_import_file
        || state.backup.import_in_progress
        || state.backup.export_in_progress;
    let browse_label = if state.backup.browsing_import_file {
        "Opening…"
    } else {
        "Browse…"
    };
    backup_body.push(
        column![
            section_label(mode, "BACKUP FOLDER OR BACKUP.JSON PATH"),
            Row::with_children(vec![
                text_input(
                    "/home/user/exports/essencia-backup",
                    state.backup.backup_import_path.as_str(),
                )
                .on_input(|path| AppMessage::Backup(BackupMessage::BackupImportPathChanged(path)))
                .font(MONO_FONT)
                .size(typography::SMALL)
                .padding(spacing::SMD)
                .style(styles::input_style(mode))
                .width(Length::Fill)
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Secondary,
                    browse_label,
                    if browse_disabled {
                        None
                    } else {
                        Some(AppMessage::Backup(BackupMessage::BrowseBackupFileRequested))
                    },
                )
                .height(Length::Fixed(40.0))
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::SM)
            .width(Length::Fill),
        ]
        .spacing(spacing::XS)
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
                Row::with_children(vec![
                    chip(mode, "Imported", false),
                    text(outcome.summary_line())
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill)
                        .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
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
    let backup_card = settings_card(
        mode,
        Column::with_children(backup_body).spacing(spacing::SM),
    );

    column![device_card, backup_card]
        .spacing(spacing::MD)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{SettingsTab, ThemeMode, boot_with_theme, update, update_with_effects};
    use crate::ui::views::settings::settings;

    #[test]
    fn settings_surfaces_db_location_and_persistence_error_with_dismiss() {
        let mut state = boot_with_theme(ThemeMode::Light);
        let _ = settings(&state);
        state.db_location = "in-memory".to_owned();
        let _ = settings(&state);

        state.persistence_error = Some("db locked".to_owned());
        let _ = settings(&state);
        update(&mut state, AppMessage::DismissPersistenceError);
        assert!(state.persistence_error.is_none());
        let _ = settings(&state);

        update(
            &mut state,
            AppMessage::PersistenceFailed("write failed".to_owned()),
        );
        assert_eq!(state.persistence_error.as_deref(), Some("write failed"));
        let _ = settings(&state);
    }

    #[test]
    fn settings_storage_browse_backup_file_sets_flag_and_builds_in_all_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            update(
                &mut state,
                AppMessage::SelectSettingsTab(Some(SettingsTab::Storage)),
            );
            assert!(!state.backup.browsing_import_file);
            let _ = settings(&state);

            let fx = update_with_effects(
                &mut state,
                AppMessage::Backup(BackupMessage::BrowseBackupFileRequested),
            );
            assert!(state.backup.browsing_import_file);
            assert!(!fx.is_empty());
            let _ = settings(&state);

            update(
                &mut state,
                AppMessage::Backup(BackupMessage::BrowseBackupFileFinished(Ok(Some(
                    "/home/user/exports/backup.json".to_owned(),
                )))),
            );
            assert!(!state.backup.browsing_import_file);
            assert_eq!(
                state.backup.backup_import_path,
                "/home/user/exports/backup.json"
            );
            let _ = settings(&state);
        }
    }

    #[test]
    fn settings_storage_export_block_constructs_in_every_export_state() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            update(
                &mut state,
                AppMessage::SelectSettingsTab(Some(SettingsTab::Storage)),
            );
            assert!(!state.backup.export_in_progress);
            assert!(state.backup.last_export_result.is_none());
            let _ = settings(&state);
            update_with_effects(
                &mut state,
                AppMessage::Backup(BackupMessage::ExportBackupRequested),
            );
            assert!(state.backup.export_in_progress);
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Backup(BackupMessage::ExportBackupFinished(Ok(
                    crate::app::BackupExportOutcome {
                        folder:
                            "/home/user/.local/share/essencia/exports/essencia-backup-20261209-101500"
                                .to_owned(),
                        media_referenced: 2,
                        media_exported: 2,
                        media_skipped: 0,
                    },
                ))),
            );
            let _ = settings(&state);
            assert!(!state.backup.export_in_progress);
            let _ = settings(&state);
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
