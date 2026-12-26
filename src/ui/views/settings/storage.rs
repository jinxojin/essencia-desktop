//! Settings → Storage tab: calm "On this device" summary card (mode chip,
//! compact 4-stat grid, copyable DB path, persistence error) and "Backup" card
//! (export/import with status chips, media switch, and native OS file picker).
//! Zero `std::fs` calls inside the view layer.

use crate::app::{AppMessage, AppState, BackupMessage, ThemeMode};
use crate::ui::components::adw;
use crate::ui::components::controls::{ButtonVariant, action_button, chip};
use crate::ui::components::feedback::{compact_copy_icon_button, copyable_error_banner};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use iced::widget::{Column, Row, column, container, text};
use iced::{Alignment, Element, Length};

use super::busy_line;

fn stat_cell<'a>(mode: ThemeMode, label: &'static str, value: usize) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    column![
        text(value.to_string())
            .font(MONO_FONT)
            .size(typography::MD)
            .color(parse_hex(tokens.text_display)),
        text(label)
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted)),
    ]
    .spacing(2.0)
    .width(Length::FillPortion(1))
    .into()
}

pub(super) fn local_storage_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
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

    // Group 1 — On this device: compact 4-stat strip + copyable DB path.
    let stats_row = container(
        Row::with_children(vec![
            stat_cell(mode, "Captures", state.captures.len()),
            stat_cell(mode, "Tasks", state.tasks.len()),
            stat_cell(mode, "Collections", state.collections.len()),
            stat_cell(mode, "Events", state.events.len()),
        ])
        .spacing(spacing::SM)
        .width(Length::Fill),
    )
    .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
    .width(Length::Fill);

    let db_copy = (!state.db_location.is_empty())
        .then(|| AppMessage::CopyToClipboard(state.db_location.clone()));
    let mut device_rows: Vec<Element<'a, AppMessage>> = vec![
        stats_row.into(),
        adw::property_row(
            mode,
            "Database",
            location,
            true,
            Some(compact_copy_icon_button(mode, pack, db_copy)),
            None,
        ),
    ];
    if let Some(err) = &state.persistence_error {
        device_rows.push(
            container(
                column![
                    copyable_error_banner(mode, err, AppMessage::CopyToClipboard(err.clone())),
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Dismiss persistence error",
                        Some(AppMessage::DismissPersistenceError),
                    ),
                ]
                .spacing(spacing::SM),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }
    let device_group = adw::preferences_group(
        mode,
        "On this device",
        None,
        Some(chip(mode, storage_mode, false)),
        device_rows,
    );

    // Group 2 — Backup: media switch + primary export / secondary import row.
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

    let mut backup_rows: Vec<Element<'a, AppMessage>> = vec![adw::switch_row(
        mode,
        "Include images and voice",
        Some("Bundle media/ sidecar.".into()),
        state.backup.backup_include_media,
        None,
        true,
        |on| AppMessage::Backup(BackupMessage::BackupIncludeMediaToggled(on)),
    )];
    if state.backup.export_in_progress {
        backup_rows.push(
            container(busy_line(mode, "Exporting…"))
                .padding([spacing::SM, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
        );
    }
    if state.backup.import_in_progress {
        backup_rows.push(
            container(busy_line(mode, "Importing…"))
                .padding([spacing::SM, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
        );
    }
    let import_busy = state.backup.browsing_import_file
        || state.backup.import_in_progress
        || state.backup.export_in_progress;
    let import_label = if state.backup.browsing_import_file {
        "Opening…"
    } else if state.backup.import_in_progress {
        "Importing…"
    } else {
        "Import backup"
    };
    backup_rows.push(
        container(
            Row::with_children(vec![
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
                action_button(
                    mode,
                    ButtonVariant::Secondary,
                    import_label,
                    if import_busy {
                        None
                    } else {
                        Some(AppMessage::Backup(BackupMessage::BrowseBackupFileRequested))
                    },
                )
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::SM)
            .wrap(),
        )
        .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
        .width(Length::Fill)
        .into(),
    );
    match &state.backup.last_export_result {
        Some(Ok(outcome)) => {
            let path = outcome.folder.clone();
            let detail = format!(
                "{path}\nMedia: {} of {} files exported ({} skipped).",
                outcome.media_exported, outcome.media_referenced, outcome.media_skipped
            );
            backup_rows.push(adw::property_row(
                mode,
                "Exported",
                detail,
                true,
                Some(compact_copy_icon_button(
                    mode,
                    pack,
                    Some(AppMessage::CopyToClipboard(path)),
                )),
                None,
            ));
        }
        Some(Err(err)) => {
            backup_rows.push(
                container(copyable_error_banner(
                    mode,
                    err,
                    AppMessage::CopyToClipboard(err.clone()),
                ))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
            );
        }
        None => {}
    }
    match &state.backup.last_import_result {
        Some(Ok(outcome)) => {
            backup_rows.push(adw::property_row(
                mode,
                "Imported",
                outcome.summary_line(),
                false,
                None,
                None,
            ));
        }
        Some(Err(err)) => {
            backup_rows.push(
                container(copyable_error_banner(
                    mode,
                    err,
                    AppMessage::CopyToClipboard(err.clone()),
                ))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
            );
        }
        None => {}
    }
    let backup_group = adw::preferences_group(
        mode,
        "Backup",
        Some("Export or import backup.json. Imports merge with local data.".into()),
        backup_status_chip,
        backup_rows,
    );

    Column::with_children(vec![device_group, backup_group])
        .spacing(spacing::LG)
        .width(Length::Fill)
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

            let fx = update_with_effects(
                &mut state,
                AppMessage::Backup(BackupMessage::BrowseBackupFileFinished(Ok(Some(
                    "/home/user/exports/backup.json".to_owned(),
                )))),
            );
            assert!(!state.backup.browsing_import_file);
            assert!(state.backup.import_in_progress);
            assert_eq!(
                state.backup.backup_import_path,
                "/home/user/exports/backup.json"
            );
            assert_eq!(
                fx,
                vec![crate::app::AppEffect::Backup(
                    crate::app::BackupEffect::StoreImportBackup {
                        path: "/home/user/exports/backup.json".to_owned(),
                    },
                )]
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
