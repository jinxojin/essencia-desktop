//! Layer 1 — workspace backup export/import messages.

use super::super::*;

pub(super) fn update(state: &mut AppState, message: BackupMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        BackupMessage::ExportBackupRequested => {
            // Single-flight: a second click while an export is in flight is
            // ignored instead of racing two writers into the exports dir.
            if state.backup.export_in_progress {
                debug!("backup export already in flight; ignoring duplicate request");
                return effects;
            }
            state.backup.export_in_progress = true;
            state.backup.last_export_result = None;
            debug!("workspace backup export requested");
            effects.push(AppEffect::Backup(BackupEffect::StoreExportBackup {
                exports_root: None,
                include_media: state.backup.backup_include_media,
            }));
        }
        BackupMessage::BackupIncludeMediaToggled(on) => {
            state.backup.backup_include_media = on;
        }
        BackupMessage::ExportBackupFinished(result) => {
            state.backup.export_in_progress = false;
            match result {
                Ok(outcome) => {
                    state.status = format!(
                        "Workspace backup exported to {} · media {}/{} files",
                        outcome.folder, outcome.media_exported, outcome.media_referenced
                    );
                    debug!(folder = %outcome.folder, "workspace backup export finished");
                    show_info_toast(state, format!("Backup exported to {}", outcome.folder));
                    state.backup.last_export_result = Some(Ok(outcome));
                }
                Err(err) => {
                    show_error_toast(state, format!("Backup export failed: {err}"));
                    state.backup.last_export_result = Some(Err(err));
                    debug!("workspace backup export failed");
                }
            }
        }
        BackupMessage::BackupImportPathChanged(path) => {
            state.backup.backup_import_path = path;
        }
        BackupMessage::BrowseBackupFileRequested => {
            if state.backup.browsing_import_file || state.backup.import_in_progress {
                debug!("backup file picker or import already active; ignoring duplicate request");
                return effects;
            }
            state.backup.browsing_import_file = true;
            effects.push(AppEffect::Backup(BackupEffect::PickBackupFile));
        }
        BackupMessage::BrowseBackupFileFinished(result) => {
            state.backup.browsing_import_file = false;
            match result {
                Ok(Some(path)) => {
                    let trimmed = path.trim().to_owned();
                    if !trimmed.is_empty() {
                        state.backup.backup_import_path = trimmed.clone();
                        state.backup.import_in_progress = true;
                        state.backup.last_import_result = None;
                        debug!("workspace backup import triggered from file picker");
                        effects.push(AppEffect::Backup(BackupEffect::StoreImportBackup {
                            path: trimmed,
                        }));
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    show_error_toast(state, format!("File picker unavailable: {err}"));
                }
            }
        }
        BackupMessage::ImportBackupRequested => {
            // Single-flight and path-gated: an empty draft never fires.
            if state.backup.import_in_progress {
                debug!("backup import already in flight; ignoring duplicate request");
                return effects;
            }
            let path = state.backup.backup_import_path.trim().to_owned();
            if path.is_empty() {
                return effects;
            }
            state.backup.import_in_progress = true;
            state.backup.last_import_result = None;
            debug!("workspace backup import requested");
            effects.push(AppEffect::Backup(BackupEffect::StoreImportBackup { path }));
        }
        BackupMessage::ImportBackupFinished(result) => {
            state.backup.import_in_progress = false;
            match result {
                Ok(outcome) => {
                    state.status = outcome.summary_line();
                    debug!("workspace backup import finished");
                    show_info_toast(state, outcome.summary_line());
                    state.backup.last_import_result = Some(Ok(outcome));
                    // Merged rows must show immediately.
                    effects.push(AppEffect::StoreReloadWorkspace);
                }
                Err(err) => {
                    show_error_toast(state, format!("Backup import failed: {err}"));
                    state.backup.last_import_result = Some(Err(err));
                    debug!("workspace backup import failed");
                }
            }
        }
    }
    effects
}
