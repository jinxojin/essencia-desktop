use super::*;

#[test]
fn theme_toggles_and_survive_data_transitions() {
    let mut state = boot();
    update(&mut state, AppMessage::ToggleTheme);
    assert_eq!(state.theme, ThemeMode::Dark);
    update(&mut state, AppMessage::ToggleTheme);
    assert_eq!(state.theme, ThemeMode::Light);
    update(&mut state, AppMessage::ToggleTheme);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert_eq!(state.theme, ThemeMode::Dark);
    assert_eq!(state.status, INITIAL_STATUS);
}

#[test]
fn theme_labels_round_trip_and_is_dark_covers_both_tiers() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        assert_eq!(ThemeMode::from_label(mode.label()), mode);
    }
    assert_eq!(ThemeMode::from_label("nonsense"), ThemeMode::Light);
    assert!(!ThemeMode::Light.is_dark());
    assert!(ThemeMode::Dark.is_dark());
    assert!(ThemeMode::ExtraDark.is_dark());
    assert_eq!(ThemeMode::dark_tier(true), ThemeMode::ExtraDark);
    assert_eq!(ThemeMode::dark_tier(false), ThemeMode::Dark);
}

#[test]
fn icon_pack_parses_persists_and_defaults_to_classic() {
    assert_eq!(IconPack::default(), IconPack::Classic);
    assert_eq!(IconPack::Classic.as_str(), "classic");
    assert_eq!(IconPack::DotMatrix.as_str(), "dot_matrix");
    assert_eq!(IconPack::Classic.label(), "Classic");
    assert_eq!(IconPack::DotMatrix.label(), "Dot Matrix");
    assert_eq!(IconPack::parse("classic"), IconPack::Classic);
    assert_eq!(IconPack::parse("dot_matrix"), IconPack::DotMatrix);
    assert_eq!(IconPack::parse("unknown"), IconPack::Classic);

    let mut state = boot();
    assert_eq!(state.icon_pack, IconPack::Classic);
    let effects = update_with_effects(&mut state, AppMessage::SetIconPack(IconPack::DotMatrix));
    assert_eq!(state.icon_pack, IconPack::DotMatrix);
    assert_eq!(
        effects,
        vec![AppEffect::StoreSaveIconPack {
            pack: IconPack::DotMatrix
        }]
    );

    let mut loaded = sample_local_data();
    loaded.icon_pack = IconPack::DotMatrix;
    let mut fresh = boot();
    update(
        &mut fresh,
        AppMessage::WorkspaceLoaded(Ok(Box::new(loaded))),
    );
    assert_eq!(fresh.icon_pack, IconPack::DotMatrix);
}

#[test]
fn tape_kind_default_parses_persists_and_defaults_to_auto() {
    assert_eq!(TapeKindPreference::default(), TapeKindPreference::Auto);
    assert_eq!(TapeKindPreference::Auto.as_str(), "auto");
    assert_eq!(TapeKindPreference::Meeting.as_str(), "meeting");
    assert_eq!(TapeKindPreference::Lecture.as_str(), "lecture");
    assert_eq!(TapeKindPreference::Interview.as_str(), "interview");
    assert_eq!(TapeKindPreference::General.as_str(), "general");
    for pref in TapeKindPreference::ALL {
        assert_eq!(TapeKindPreference::parse(pref.as_str()), pref);
    }
    assert_eq!(
        TapeKindPreference::parse("unknown"),
        TapeKindPreference::Auto
    );

    let mut state = boot();
    assert_eq!(state.tape_kind_default, TapeKindPreference::Auto);
    let effects = update_with_effects(
        &mut state,
        AppMessage::SetTapeKindDefault(TapeKindPreference::Lecture),
    );
    assert_eq!(state.tape_kind_default, TapeKindPreference::Lecture);
    assert_eq!(
        effects,
        vec![AppEffect::StoreSaveTapeKindDefault {
            preference: TapeKindPreference::Lecture,
        }]
    );

    let mut loaded = sample_local_data();
    loaded.tape_kind_default = TapeKindPreference::Interview;
    loaded.speaker_profiles = vec![SpeakerProfileSummary {
        id: "p-1".to_owned(),
        display_name: "Alice".to_owned(),
        is_self: true,
        sample_count: 2,
        updated_at: "2026-12-30T10:00:00".to_owned(),
    }];
    let mut fresh = boot();
    update(
        &mut fresh,
        AppMessage::WorkspaceLoaded(Ok(Box::new(loaded))),
    );
    assert_eq!(fresh.tape_kind_default, TapeKindPreference::Interview);
    assert_eq!(fresh.speaker_profiles.len(), 1);
    assert_eq!(fresh.speaker_profiles[0].display_name, "Alice");

    // Confirmation-gated forget and tab-switch cleanup.
    let fx = update_with_effects(
        &mut fresh,
        AppMessage::ConfirmDeleteSpeaker("p-1".to_owned()),
    );
    assert!(fx.is_empty(), "confirm without request is inert");
    assert_eq!(fresh.speaker_profiles.len(), 1);
    update(
        &mut fresh,
        AppMessage::RequestDeleteSpeaker("p-1".to_owned()),
    );
    assert_eq!(fresh.confirming_delete_speaker_id.as_deref(), Some("p-1"));
    update(
        &mut fresh,
        AppMessage::SelectSettingsTab(Some(SettingsTab::Appearance)),
    );
    assert!(fresh.confirming_delete_speaker_id.is_none());
    let fx = update_with_effects(
        &mut fresh,
        AppMessage::SelectSettingsTab(Some(SettingsTab::Tape)),
    );
    assert!(fx.contains(&AppEffect::StoreLoadSpeakerProfiles));
}

#[test]
fn tape_diarization_toggle_downloads_and_delete_resets_it() {
    let mut state = boot();
    assert!(!state.tape_diarization_enabled);
    assert!(!state.diarization_models_installed);

    // Toggling ON without models downloads first and stays honestly OFF.
    let fx = update_with_effects(&mut state, AppMessage::ToggleTapeDiarization(true));
    assert!(!state.tape_diarization_enabled);
    assert!(state.diarization_download_active.is_some());
    assert!(state.diarization_enable_on_complete);
    assert!(fx.contains(&AppEffect::Ai(AiEffect::AiDownloadDiarizationModels)));

    // Download completion auto-enables and persists `true`.
    let fx = update_with_effects(&mut state, AppMessage::DiarizationDownloadCompleted(Ok(())));
    assert!(state.diarization_models_installed);
    assert!(state.tape_diarization_enabled);
    assert!(state.diarization_download_active.is_none());
    assert!(fx.contains(&AppEffect::StoreSaveTapeDiarizationEnabled { enabled: true }));

    // Deleting speaker models resets the toggle to `false`.
    update(&mut state, AppMessage::RequestDeleteDiarizationModels);
    assert!(state.confirming_delete_diarization_models);
    let fx = update_with_effects(&mut state, AppMessage::ConfirmDeleteDiarizationModels);
    assert!(fx.contains(&AppEffect::Ai(AiEffect::AiDeleteDiarizationModels)));
    let fx = update_with_effects(&mut state, AppMessage::DiarizationDeleteCompleted(Ok(())));
    assert!(!state.diarization_models_installed);
    assert!(!state.tape_diarization_enabled);
    assert!(fx.contains(&AppEffect::StoreSaveTapeDiarizationEnabled { enabled: false }));
}

#[test]
fn extra_dark_tier_switches_under_dark_and_persists_both() {
    let mut state = boot();
    update(&mut state, AppMessage::ToggleTheme);
    assert_eq!(state.theme, ThemeMode::Dark);

    let effects = update_with_effects(&mut state, AppMessage::ToggleExtraDark);
    assert!(state.extra_dark_preferred);
    assert_eq!(state.theme, ThemeMode::ExtraDark);
    assert!(effects.contains(&AppEffect::StoreSaveTheme {
        theme: ThemeMode::ExtraDark
    }));
    assert!(effects.contains(&AppEffect::StoreSaveExtraDark { on: true }));

    let effects = update_with_effects(&mut state, AppMessage::ToggleExtraDark);
    assert!(!state.extra_dark_preferred);
    assert_eq!(state.theme, ThemeMode::Dark);
    assert!(effects.contains(&AppEffect::StoreSaveExtraDark { on: false }));
}

#[test]
fn extra_dark_in_light_mode_moves_only_the_preference() {
    let mut state = boot();
    let effects = update_with_effects(&mut state, AppMessage::ToggleExtraDark);
    assert_eq!(state.theme, ThemeMode::Light, "light must not flip dark");
    assert!(state.extra_dark_preferred);
    assert_eq!(effects, vec![AppEffect::StoreSaveExtraDark { on: true }]);

    // Re-entering dark from light honours the persisted tier selection.
    update(&mut state, AppMessage::ToggleTheme);
    assert_eq!(state.theme, ThemeMode::ExtraDark);
}

#[test]
fn toggle_theme_from_light_respects_extra_dark_preference() {
    let mut state = boot();
    state.extra_dark_preferred = true;
    update(&mut state, AppMessage::ToggleTheme);
    assert_eq!(state.theme, ThemeMode::ExtraDark);
    update(&mut state, AppMessage::ToggleTheme);
    assert_eq!(state.theme, ThemeMode::Light);
    assert!(state.extra_dark_preferred, "preference survives light mode");
}

#[test]
fn sidebar_and_reduced_motion_boot_with_defaults() {
    let state = boot();
    assert_eq!(state.sidebar_mode, SidebarMode::Docked);
    assert_eq!(SidebarMode::default(), SidebarMode::Docked);
    assert!(!state.reduced_motion);
}

#[test]
fn toggle_sidebar_flips_docked_to_hidden_and_back() {
    let mut state = boot();
    update(&mut state, AppMessage::ToggleSidebar);
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    update(&mut state, AppMessage::ToggleSidebar);
    assert_eq!(state.sidebar_mode, SidebarMode::Docked);
    // Re-docking from the hover-revealed Overlay position docks too.
    update(&mut state, AppMessage::OpenSidebarOverlay);
    assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
    update(&mut state, AppMessage::ToggleSidebar);
    assert_eq!(state.sidebar_mode, SidebarMode::Docked);
}

#[test]
fn opening_search_or_quick_capture_auto_hides_a_peeking_overlay() {
    let mut state = boot();
    update(&mut state, AppMessage::OpenSidebarOverlay);
    update(&mut state, AppMessage::ToggleSearch);
    assert!(state.search_overlay.search_open);
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    // Closing the modal leaves the sidebar Hidden (hover can peek again).
    update(&mut state, AppMessage::ToggleSearch);
    assert!(!state.search_overlay.search_open);
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    update(&mut state, AppMessage::OpenSidebarOverlay);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    assert!(state.quick_capture_open);
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    // A Docked layout is never auto-hidden by opening a modal.
    let mut docked = boot();
    update(&mut docked, AppMessage::ToggleSearch);
    assert_eq!(docked.sidebar_mode, SidebarMode::Docked);
}

#[test]
fn switching_settings_tabs_or_views_clears_pending_confirmations() {
    let mut state = boot();
    let arm_all = |state: &mut AppState| {
        state.confirming_empty_trash = true;
        state.confirming_permanent_delete_id = Some("cap-shot-1".to_owned());
        state.confirming_clear_workspace = true;
        state.peer_sync.pending_unpair_device_id = Some("peer-1".to_owned());
        state.peer_sync.vault_erase_armed = true;
        state.managed_ai.pending_delete_preset = Some(crate::services::ModelPreset::Lite);
    };
    let assert_all_cleared = |state: &AppState| {
        assert!(!state.confirming_empty_trash);
        assert!(state.confirming_permanent_delete_id.is_none());
        assert!(!state.confirming_clear_workspace);
        assert!(state.peer_sync.pending_unpair_device_id.is_none());
        assert!(!state.peer_sync.vault_erase_armed);
        assert!(state.managed_ai.pending_delete_preset.is_none());
    };

    arm_all(&mut state);
    update(
        &mut state,
        AppMessage::SelectSettingsTab(Some(SettingsTab::Storage)),
    );
    assert_all_cleared(&state);

    arm_all(&mut state);
    update(&mut state, AppMessage::SelectNav(WorkspaceView::Library));
    assert_all_cleared(&state);
}

#[test]
fn sidebar_explicit_transitions_and_reduced_motion_round_trip() {
    let mut state = boot();
    update(&mut state, AppMessage::OpenSidebarOverlay);
    assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
    update(&mut state, AppMessage::PinSidebar);
    assert_eq!(state.sidebar_mode, SidebarMode::Docked);
    update(&mut state, AppMessage::HideSidebar);
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    update(&mut state, AppMessage::PinSidebar);
    assert_eq!(state.sidebar_mode, SidebarMode::Docked);
    update(&mut state, AppMessage::ToggleReducedMotion);
    assert!(state.reduced_motion);
    update(&mut state, AppMessage::ToggleReducedMotion);
    assert!(!state.reduced_motion);
}

#[test]
fn preference_effects_emit_for_theme_sidebar_and_motion() {
    let mut state = boot();
    assert_eq!(
        update_with_effects(&mut state, AppMessage::ToggleTheme),
        vec![AppEffect::StoreSaveTheme {
            theme: ThemeMode::Dark
        }]
    );
    assert_eq!(
        update_with_effects(&mut state, AppMessage::ToggleSidebar),
        vec![AppEffect::StoreSaveSidebarMode {
            mode: SidebarMode::Hidden
        }]
    );
    assert_eq!(
        update_with_effects(&mut state, AppMessage::PinSidebar),
        vec![AppEffect::StoreSaveSidebarMode {
            mode: SidebarMode::Docked
        }]
    );
    assert_eq!(
        update_with_effects(&mut state, AppMessage::HideSidebar),
        vec![AppEffect::StoreSaveSidebarMode {
            mode: SidebarMode::Hidden
        }]
    );
    assert_eq!(
        update_with_effects(&mut state, AppMessage::ToggleReducedMotion),
        vec![AppEffect::StoreSaveReducedMotion { on: true }]
    );
    // Overlay is a hover peek: it is never persisted.
    assert!(update_with_effects(&mut state, AppMessage::OpenSidebarOverlay).is_empty());
    assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
}

#[test]
fn export_backup_request_is_single_flight_until_finished() {
    let mut state = boot();
    assert!(!state.backup.export_in_progress);
    assert!(state.backup.last_export_result.is_none());
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::ExportBackupRequested),
    );
    assert!(state.backup.export_in_progress);
    assert!(matches!(
        &fx[fx.len() - 1],
        AppEffect::Backup(BackupEffect::StoreExportBackup{ exports_root, include_media: true }) if exports_root.is_none()
    ));
    assert!(
        state.backup.backup_include_media,
        "media sidecar defaults ON"
    );
    assert_eq!(fx.len(), 1);
    // Re-click while in flight: no duplicate effect, flag stays raised.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::ExportBackupRequested),
    );
    assert!(fx.is_empty());
    assert!(state.backup.export_in_progress);
}

#[test]
fn export_backup_success_records_path_and_allows_retry() {
    let mut state = boot();
    update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::ExportBackupRequested),
    );
    let outcome = BackupExportOutcome {
        folder: "/data/exports/essencia-backup-20261209-101500".to_owned(),
        media_referenced: 3,
        media_exported: 2,
        media_skipped: 1,
    };
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::ExportBackupFinished(Ok(outcome.clone()))),
    );
    assert!(!state.backup.export_in_progress);
    assert_eq!(state.backup.last_export_result, Some(Ok(outcome)));
    assert!(state.status.contains("essencia-backup-20261209-101500"));
    // Finished clears the guard so a new request is accepted again.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::ExportBackupRequested),
    );
    assert_eq!(fx.len(), 1);
    assert!(state.backup.export_in_progress);
    // The next attempt clears the previous outcome up front.
    assert!(state.backup.last_export_result.is_none());
}

#[test]
fn export_backup_failure_records_reason_and_clears_guard() {
    let mut state = boot();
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
    assert!(!state.backup.export_in_progress);
    assert_eq!(
        state.backup.last_export_result,
        Some(Err(
            "create export folder failed: permission denied".to_owned()
        ))
    );
}

#[test]
fn backup_import_request_gates_on_path_and_single_flight() {
    let mut state = boot();
    assert!(
        state.backup.backup_include_media,
        "media sidecar defaults ON"
    );
    // Empty path draft never fires an import effect.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::ImportBackupRequested),
    );
    assert!(fx.is_empty());
    assert!(!state.backup.import_in_progress);
    // Toggle round-trips.
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::BackupIncludeMediaToggled(false)),
    );
    assert!(!state.backup.backup_include_media);
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::BackupIncludeMediaToggled(true)),
    );
    assert!(state.backup.backup_include_media);
    // Path + request fires exactly one import effect; re-clicks are ignored.
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::BackupImportPathChanged(
            "/data/backup".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::ImportBackupRequested),
    );
    assert!(state.backup.import_in_progress);
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Backup(BackupEffect::StoreImportBackup{ path }) if path == "/data/backup"
    )));
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::ImportBackupRequested),
    );
    assert!(fx.is_empty());
    // Success records honest counts and schedules a workspace reload.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::ImportBackupFinished(Ok(
            BackupImportOutcome {
                captures: 2,
                trashed_captures: 0,
                tasks: 1,
                collections: 1,
                events: 0,
                media_referenced: 4,
                media_imported: 3,
                media_skipped: 1,
            },
        ))),
    );
    assert!(!state.backup.import_in_progress);
    assert!(fx.contains(&AppEffect::StoreReloadWorkspace));
    assert!(state.status.contains("Imported 2 captures"));
    assert!(state.status.contains("media 3/4 files"));
}

#[test]
fn backup_file_picker_routes_to_media_and_handles_all_outcomes() {
    let pick_effect = AppEffect::Backup(BackupEffect::PickBackupFile);
    assert!(pick_effect.is_media());
    assert!(!pick_effect.is_store());
    assert!(
        AppEffect::Backup(BackupEffect::StoreImportBackup {
            path: "/data/backup".to_owned()
        })
        .is_store()
    );
    assert!(
        !AppEffect::Backup(BackupEffect::StoreExportBackup {
            exports_root: None,
            include_media: true
        })
        .is_media()
    );

    let mut state = boot();
    assert!(!state.backup.browsing_import_file);

    // First request sets browsing_import_file and emits PickBackupFile.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::BrowseBackupFileRequested),
    );
    assert!(state.backup.browsing_import_file);
    assert_eq!(fx, vec![AppEffect::Backup(BackupEffect::PickBackupFile)]);

    // Duplicate while picker is open is ignored.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::BrowseBackupFileRequested),
    );
    assert!(fx.is_empty());

    // Ok(Some(path)) populates backup_import_path, clears the picker flag, and
    // immediately triggers StoreImportBackup.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::BrowseBackupFileFinished(Ok(Some(
            "/backups/2026/backup.json".to_owned(),
        )))),
    );
    assert!(!state.backup.browsing_import_file);
    assert!(state.backup.import_in_progress);
    assert_eq!(state.backup.backup_import_path, "/backups/2026/backup.json");
    assert_eq!(
        fx,
        vec![AppEffect::Backup(BackupEffect::StoreImportBackup {
            path: "/backups/2026/backup.json".to_owned(),
        })]
    );

    // Picker is blocked while an import is in progress.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Backup(BackupMessage::BrowseBackupFileRequested),
    );
    assert!(fx.is_empty());
    assert!(!state.backup.browsing_import_file);
    state.backup.import_in_progress = false;

    // Ok(None) clears flag and keeps the previous path untouched.
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::BrowseBackupFileRequested),
    );
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::BrowseBackupFileFinished(Ok(None))),
    );
    assert!(!state.backup.browsing_import_file);
    assert_eq!(state.backup.backup_import_path, "/backups/2026/backup.json");

    // Err(reason) clears flag and surfaces an error toast.
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::BrowseBackupFileRequested),
    );
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::BrowseBackupFileFinished(Err(
            "portal closed".to_owned(),
        ))),
    );
    assert!(!state.backup.browsing_import_file);
    assert_eq!(state.toast.as_ref().map(|t| t.tone), Some(ToastTone::Error));
    assert!(
        state
            .toast
            .as_ref()
            .is_some_and(|t| t.text.contains("File picker unavailable"))
    );
}

#[test]
fn hotkey_rebind_saves_valid_combos_and_persists_them() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(HotkeyAction::Search)),
    );
    assert_eq!(fx, Vec::new(), "entering rebind mode persists nothing");
    assert_eq!(
        state.hotkey_rebind.rebinding_hotkey,
        Some(HotkeyAction::Search)
    );
    let combo = HotkeyCombo {
        command: true,
        alt: false,
        super_key: false,
        shift: false,
        key: "j".to_owned(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate { combo }),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Hotkey(HotkeyEffect::StoreSaveHotkeys {
            bindings: state.hotkey_bindings.encode(),
        })]
    );
    assert_eq!(state.hotkey_bindings.search.key, "j");
    assert_eq!(state.hotkey_bindings.search.label(), "CTRL+J");
    assert_eq!(
        state.hotkey_rebind.rebinding_hotkey, None,
        "a successful rebind exits capture mode"
    );
    assert_eq!(state.hotkey_rebind.hotkey_rebind_feedback, None);
}

#[test]
fn hotkey_rebind_rejects_reserved_combos_and_conflicts_with_feedback() {
    let mut state = boot();
    // Ctrl+1 is reserved for workspace navigation.
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(HotkeyAction::Search)),
    );
    let digit = HotkeyCombo {
        command: true,
        alt: false,
        super_key: false,
        shift: false,
        key: "1".to_owned(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate { combo: digit }),
    );
    assert_eq!(fx, Vec::new(), "a rejected combo persists nothing");
    let feedback = state
        .hotkey_rebind
        .hotkey_rebind_feedback
        .clone()
        .expect("reserved combo feedback");
    assert!(
        feedback.contains("Ctrl+1"),
        "feedback names the reserved combo"
    );
    assert_eq!(
        state.hotkey_rebind.rebinding_hotkey,
        Some(HotkeyAction::Search),
        "capture mode stays open"
    );
    // Esc is reserved.
    let esc = HotkeyCombo {
        command: true,
        alt: false,
        super_key: false,
        shift: false,
        key: "escape".to_owned(),
    };
    let _ = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate { combo: esc }),
    );
    assert!(
        state
            .hotkey_rebind
            .hotkey_rebind_feedback
            .as_deref()
            .unwrap()
            .contains("Esc")
    );
    // Ctrl+K collides with Spotlight Search itself while rebinding Long Voice.
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(HotkeyAction::LongVoice)),
    );
    let clash = HotkeyCombo {
        command: true,
        alt: false,
        super_key: false,
        shift: false,
        key: "k".to_owned(),
    };
    let _ = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate { combo: clash }),
    );
    let feedback = state
        .hotkey_rebind
        .hotkey_rebind_feedback
        .clone()
        .expect("conflict feedback");
    assert!(
        feedback.contains("Spotlight Search"),
        "conflict names the owning action"
    );
    assert_eq!(state.hotkey_rebind.hotkey_rebind_feedback, Some(feedback));
    assert_eq!(
        state.hotkey_bindings.long_voice.key, "r",
        "a conflicting combo never overwrites the binding"
    );
}

#[test]
fn escape_cancels_hotkey_rebind_before_touching_overlay_tiers() {
    let mut state = boot();
    update_with_effects(&mut state, AppMessage::ToggleSearch);
    assert!(state.search_overlay.search_open);
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(HotkeyAction::Settings)),
    );
    state.hotkey_rebind.hotkey_rebind_feedback = Some("stale".to_owned());
    update_with_effects(&mut state, AppMessage::CloseOverlay);
    assert_eq!(
        state.hotkey_rebind.rebinding_hotkey, None,
        "Esc cancels rebind capture"
    );
    assert_eq!(
        state.hotkey_rebind.hotkey_rebind_feedback, None,
        "conflict copy clears too"
    );
    assert!(
        state.search_overlay.search_open,
        "the pending overlay stays open"
    );
}

#[test]
fn reset_hotkey_bindings_restores_defaults_and_persists() {
    let mut state = boot();
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(
            HotkeyAction::ToggleSidebar,
        )),
    );
    let combo = HotkeyCombo {
        command: false,
        alt: true,
        super_key: false,
        shift: false,
        key: "b".to_owned(),
    };
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate { combo }),
    );
    assert!(state.hotkey_bindings.sidebar.alt);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::ResetHotkeyBindings),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Hotkey(HotkeyEffect::StoreSaveHotkeys {
            bindings: HotkeyBindings::default().encode(),
        })]
    );
    assert_eq!(state.hotkey_bindings, HotkeyBindings::default());
}

fn global_combo(key: &str, alt: bool, shift: bool) -> HotkeyCombo {
    HotkeyCombo {
        command: false,
        super_key: true,
        alt,
        shift,
        key: key.to_owned(),
    }
}

#[test]
fn global_hotkey_rebind_saves_valid_combos_and_persists_them() {
    let mut state = boot();
    assert_eq!(state.global_hotkey_bindings.capture.label(), "SUPER+ALT+E");
    let fx = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginGlobalHotkeyRebind(
            GlobalHotkeyAction::Search,
        )),
    );
    assert_eq!(fx, Vec::new(), "entering rebind mode persists nothing");
    assert_eq!(
        state.hotkey_rebind.rebinding_global_hotkey,
        Some(GlobalHotkeyAction::Search)
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::CommitGlobalHotkeyRebind {
            combo: global_combo("k", false, true),
        }),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Hotkey(HotkeyEffect::StoreSaveGlobalHotkeys {
            bindings: state.global_hotkey_bindings.encode(),
        })]
    );
    assert_eq!(state.global_hotkey_bindings.search.label(), "SUPER+SHIFT+K");
    assert_eq!(state.hotkey_rebind.rebinding_global_hotkey, None);
    assert_eq!(state.hotkey_rebind.global_hotkey_rebind_feedback, None);
}

#[test]
fn global_hotkey_rebind_rejects_bad_combos_and_names_conflicts() {
    let mut state = boot();
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginGlobalHotkeyRebind(
            GlobalHotkeyAction::Capture,
        )),
    );
    // A Ctrl-bearing combo is unsupported by the global runtime.
    let ctrl = HotkeyCombo {
        command: true,
        super_key: true,
        alt: true,
        shift: false,
        key: "e".to_owned(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::CommitGlobalHotkeyRebind { combo: ctrl }),
    );
    assert_eq!(fx, Vec::new(), "a rejected combo persists nothing");
    assert!(
        state
            .hotkey_rebind
            .global_hotkey_rebind_feedback
            .as_deref()
            .unwrap()
            .contains("Ctrl"),
        "feedback names the unsupported modifier"
    );
    assert_eq!(
        state.hotkey_rebind.rebinding_global_hotkey,
        Some(GlobalHotkeyAction::Capture),
        "capture mode stays open"
    );
    // Super+Alt+R already belongs to Global Voice Recording.
    let clash = global_combo("r", true, false);
    let _ = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::CommitGlobalHotkeyRebind { combo: clash }),
    );
    let feedback = state
        .hotkey_rebind
        .global_hotkey_rebind_feedback
        .clone()
        .expect("conflict feedback");
    assert!(
        feedback.contains("Global Voice Recording"),
        "conflict names the owning action"
    );
    assert_eq!(state.global_hotkey_bindings.capture.label(), "SUPER+ALT+E");
}

#[test]
fn in_app_and_global_rebind_capture_are_mutually_exclusive() {
    let mut state = boot();
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(HotkeyAction::Search)),
    );
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginGlobalHotkeyRebind(
            GlobalHotkeyAction::Voice,
        )),
    );
    assert_eq!(
        state.hotkey_rebind.rebinding_global_hotkey,
        Some(GlobalHotkeyAction::Voice),
        "the global begin wins"
    );
    assert_eq!(
        state.hotkey_rebind.rebinding_hotkey, None,
        "the in-app capture was cancelled"
    );
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(HotkeyAction::Search)),
    );
    assert_eq!(state.hotkey_rebind.rebinding_global_hotkey, None);
    assert_eq!(
        state.hotkey_rebind.rebinding_hotkey,
        Some(HotkeyAction::Search)
    );
}

#[test]
fn esc_and_explicit_cancel_end_global_rebind_without_touching_overlays() {
    let mut state = boot();
    update_with_effects(&mut state, AppMessage::ToggleSearch);
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginGlobalHotkeyRebind(
            GlobalHotkeyAction::Search,
        )),
    );
    state.hotkey_rebind.global_hotkey_rebind_feedback = Some("stale".to_owned());
    update_with_effects(&mut state, AppMessage::CloseOverlay);
    assert_eq!(
        state.hotkey_rebind.rebinding_global_hotkey, None,
        "Esc cancels global capture"
    );
    assert_eq!(state.hotkey_rebind.global_hotkey_rebind_feedback, None);
    assert!(
        state.search_overlay.search_open,
        "the pending overlay stays open"
    );

    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginGlobalHotkeyRebind(
            GlobalHotkeyAction::Capture,
        )),
    );
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::CancelGlobalHotkeyRebind),
    );
    assert_eq!(state.hotkey_rebind.rebinding_global_hotkey, None);
}

#[test]
fn reset_global_hotkey_bindings_restores_super_alt_defaults_and_persists() {
    let mut state = boot();
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::BeginGlobalHotkeyRebind(
            GlobalHotkeyAction::Capture,
        )),
    );
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::CommitGlobalHotkeyRebind {
            combo: global_combo("t", true, false),
        }),
    );
    assert_eq!(state.global_hotkey_bindings.capture.label(), "SUPER+ALT+T");
    let fx = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::ResetGlobalHotkeyBindings),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Hotkey(HotkeyEffect::StoreSaveGlobalHotkeys {
            bindings: GlobalHotkeyBindings::default().encode(),
        })]
    );
    assert_eq!(
        state.global_hotkey_bindings,
        GlobalHotkeyBindings::default()
    );
}

#[test]
fn global_hotkey_status_portal_and_niri_messages_flow() {
    let mut state = boot();
    assert_eq!(state.global_hotkey_status.summary(), "Inactive");
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::GlobalHotkeyStatusUpdated(
            GlobalHotkeyStatus {
                backend: GlobalHotkeyBackend::CompositorConfig,
                detail: Some("niri".to_owned()),
            },
        )),
    );
    assert_eq!(
        state.global_hotkey_status.summary(),
        "Compositor config · niri"
    );

    let fx = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::OpenGlobalShortcutPortal),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Hotkey(HotkeyEffect::OpenGlobalShortcutPortal)]
    );

    let fx = update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::ApplyNiriGlobalHotkeys),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Hotkey(HotkeyEffect::ApplyNiriGlobalHotkeys {
            bindings: state.global_hotkey_bindings.encode(),
        })],
        "the apply effect carries the current encoded table"
    );

    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::NiriConfigApplied {
            applied: true,
            detail: Some("Niri config updated (backup at config.kdl.bak)".to_owned()),
        }),
    );
    assert!(
        state
            .hotkey_rebind
            .global_hotkey_rebind_feedback
            .as_deref()
            .unwrap()
            .contains("backup"),
        "apply success copy surfaces on the Hotkeys row"
    );
    update_with_effects(
        &mut state,
        AppMessage::Hotkey(HotkeyMessage::NiriConfigApplied {
            applied: false,
            detail: None,
        }),
    );
    assert!(
        state
            .hotkey_rebind
            .global_hotkey_rebind_feedback
            .as_deref()
            .unwrap()
            .contains("failed"),
        "apply failure copy surfaces on the Hotkeys row"
    );
}

// ---- ADR-0011 Slice 3: "Your voice" enrollment + 10-second sample ----

#[test]
fn self_voice_enrollment_collects_non_tape_voice_notes_and_reports_counts() {
    let mut state = boot();
    // Boot voice memo without audio: no enrollable notes, honest status, no
    // effect (the runtime never runs on an empty candidate list).
    let fx = update_with_effects(&mut state, AppMessage::EnrollSelfVoice);
    assert!(fx.is_empty());
    assert_eq!(
        state.self_voice_status.as_deref(),
        Some("No voice notes yet. Record a sample instead.")
    );

    // Two voice notes with local audio (and one tagged tape, excluded).
    {
        let voice = state
            .captures
            .iter_mut()
            .find(|c| c.id == "cap-voice-1")
            .expect("boot has cap-voice-1");
        voice.audio_path = Some("/tmp/note-1.wav".to_owned());
        voice.tags.push("tape".to_owned());
    }
    let fx = update_with_effects(&mut state, AppMessage::EnrollSelfVoice);
    // cap-voice-1 is now tape-tagged: still no enrollable notes.
    assert!(fx.is_empty());
    assert_eq!(
        state.self_voice_status.as_deref(),
        Some("No voice notes yet. Record a sample instead.")
    );

    // Untag it: candidates collected, busy set, effect emitted.
    state
        .captures
        .iter_mut()
        .find(|c| c.id == "cap-voice-1")
        .expect("boot has cap-voice-1")
        .tags
        .retain(|tag| tag != "tape");
    let fx = update_with_effects(&mut state, AppMessage::EnrollSelfVoice);
    assert!(state.self_voice_busy);
    assert!(fx.iter().any(|effect| match effect {
        AppEffect::Ai(AiEffect::AiEnrollSelfVoice { candidates, .. }) => {
            candidates.len() == 1
                && candidates[0].0 == "cap-voice-1"
                && candidates[0].1 == "/tmp/note-1.wav"
        }
        _ => false,
    }));

    // Consensus success: honest counts + self-profile save effect replacing
    // sample_count directly and preserving custom display names.
    state.speaker_profiles = vec![SpeakerProfileSummary {
        id: "self-1".to_owned(),
        display_name: "Custom Me".to_owned(),
        is_self: true,
        sample_count: 2,
        updated_at: "2026-12-30T10:00:00".to_owned(),
    }];
    let fx = update_with_effects(
        &mut state,
        AppMessage::SelfVoiceEnrolled(Ok(SelfVoiceEnrollOutcome {
            embedding_bytes: vec![7u8; 1024],
            inliers: 3,
            total: 4,
            skipped: 1,
        })),
    );
    assert!(!state.self_voice_busy);
    assert_eq!(
        state.self_voice_status.as_deref(),
        Some("Enrolled from 3 of 4 samples (1 skipped).")
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::StoreSaveSelfVoice {
            existing_profile_id: Some(id),
            display_name,
            sample_count: 3,
            ..
        } if id == "self-1" && display_name == "Custom Me"
    )));

    // First-time consensus enrollment defaults to "You".
    state.speaker_profiles.clear();
    let fx = update_with_effects(
        &mut state,
        AppMessage::SelfVoiceEnrolled(Ok(SelfVoiceEnrollOutcome {
            embedding_bytes: vec![5u8; 1024],
            inliers: 2,
            total: 2,
            skipped: 0,
        })),
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::StoreSaveSelfVoice {
            existing_profile_id: None,
            display_name,
            sample_count: 2,
            ..
        } if display_name == "You"
    )));

    // Audio-less voice notes do not consume slots in ENROLL_MAX_NOTES (8).
    let base = state
        .captures
        .iter()
        .find(|c| c.id == "cap-voice-1")
        .expect("boot has cap-voice-1")
        .clone();
    let mut no_audio = Vec::new();
    for i in 0..10 {
        let mut c = base.clone();
        c.id = format!("cap-empty-{i}");
        c.audio_path = None;
        no_audio.push(c);
    }
    let mut with_audio = base.clone();
    with_audio.id = "cap-valid-late".to_owned();
    with_audio.audio_path = Some("/tmp/late.wav".to_owned());
    state.captures = no_audio;
    state.captures.push(with_audio);
    let fx = update_with_effects(&mut state, AppMessage::EnrollSelfVoice);
    assert!(fx.iter().any(|effect| match effect {
        AppEffect::Ai(AiEffect::AiEnrollSelfVoice { candidates, .. }) => {
            candidates.len() == 1
                && candidates[0].0 == "cap-valid-late"
                && candidates[0].1 == "/tmp/late.wav"
        }
        _ => false,
    }));

    // Honest failure surfaces verbatim, never a fake enrollment.
    update(
        &mut state,
        AppMessage::SelfVoiceEnrolled(Err("The samples disagree. Record a new sample.".to_owned())),
    );
    assert_eq!(
        state.self_voice_status.as_deref(),
        Some("The samples disagree. Record a new sample.")
    );
}

#[test]
fn voice_sample_recorder_start_stop_length_check_and_enroll() {
    let mut state = boot();
    let fx = update_with_effects(&mut state, AppMessage::OpenVoiceSampleRecorder);
    assert!(fx.is_empty());
    let sample = state.voice_sample.as_ref().expect("panel open");
    assert!(!sample.recording && !sample.started && !sample.busy);

    // Start: live recorder stem + recording flag.
    let fx = update_with_effects(&mut state, AppMessage::ToggleVoiceSampleRecording);
    assert!(state.voice_sample.as_ref().unwrap().recording);
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaStartVoice { stem })
            if stem.starts_with("voice-sample-")
    )));

    // Stop under 6 s: honest error, no capture, no extraction.
    let before = state.captures.len();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::VoiceRecordingStopped {
            result: Ok(Box::new(RecordedVoiceClip {
                path: "/tmp/voice-sample-1.wav".to_owned(),
                duration_ms: 4_000,
            })),
            discard: false,
        }),
    );
    assert_eq!(
        state.captures.len(),
        before,
        "sample never becomes a capture"
    );
    assert!(!state.voice_sample.as_ref().unwrap().recording);
    assert_eq!(
        state.voice_sample.as_ref().unwrap().error.as_deref(),
        Some("Too short. Capture at least 6 seconds.")
    );
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, AppEffect::Ai(AiEffect::AiEmbedVoiceSample { .. })))
    );

    // Record again and stop at 6.5 s: extraction runs on the sample WAV.
    update_with_effects(&mut state, AppMessage::ToggleVoiceSampleRecording);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::VoiceRecordingStopped {
            result: Ok(Box::new(RecordedVoiceClip {
                path: "/tmp/voice-sample-2.wav".to_owned(),
                duration_ms: 6_500,
            })),
            discard: false,
        }),
    );
    assert!(state.voice_sample.as_ref().unwrap().busy);
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Ai(AiEffect::AiEmbedVoiceSample { path, .. }) if path == "/tmp/voice-sample-2.wav"
    )));

    // Extraction success: honest status + self-profile save (fresh id).
    let fx = update_with_effects(
        &mut state,
        AppMessage::VoiceSampleEmbedded(Ok(vec![9u8; 1024])),
    );
    assert_eq!(
        state.voice_sample.as_ref().unwrap().status.as_deref(),
        Some("Voice sample enrolled.")
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::StoreRememberTapeSpeaker {
            existing_profile_id: None,
            is_self: true,
            ..
        }
    )));

    // Close clears the panel; a busy panel is never abandoned.
    let fx = update_with_effects(&mut state, AppMessage::CloseVoiceSampleRecorder);
    assert!(state.voice_sample.is_none());
    assert!(fx.is_empty());
}

#[test]
fn voice_sample_close_discards_live_recording_and_busy_panel_stays() {
    let mut state = boot();
    update_with_effects(&mut state, AppMessage::OpenVoiceSampleRecorder);
    update_with_effects(&mut state, AppMessage::ToggleVoiceSampleRecording);
    let fx = update_with_effects(&mut state, AppMessage::CloseVoiceSampleRecorder);
    assert!(state.voice_sample.is_none());
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaStopVoice { discard: true })
    )));

    // A running extraction keeps the panel open (no half-finished state).
    update_with_effects(&mut state, AppMessage::OpenVoiceSampleRecorder);
    state.voice_sample.as_mut().unwrap().busy = true;
    let fx = update_with_effects(&mut state, AppMessage::CloseVoiceSampleRecorder);
    assert!(state.voice_sample.as_ref().unwrap().busy);
    assert!(fx.is_empty());
}

// ---- Pass 1.7: speaker models custom ONNX config + readiness ----

#[test]
fn speaker_model_custom_mode_validates_resolves_and_guards_tape_toggle() {
    let dir = std::env::temp_dir().join(format!(
        "essencia-app-speaker-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.subsec_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let seg = dir.join("seg.onnx");
    let emb = dir.join("emb.onnx");
    let bad = dir.join("bad.bin");
    std::fs::write(&seg, b"seg-bytes").expect("write seg");
    std::fs::write(&emb, b"emb-bytes").expect("write emb");
    std::fs::write(&bad, b"bad").expect("write bad");

    let mut state = boot();
    state.tape_diarization_enabled = true;
    let base = state.managed_ai.config.clone();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                custom_diarization_mode: DiarizationModelMode::Custom,
                custom_diarization_seg_model: Some(seg.to_string_lossy().into_owned()),
                custom_diarization_emb_model: Some(emb.to_string_lossy().into_owned()),
                ..base
            },
        ))),
    );
    assert!(state.diarization_models_installed);
    assert_eq!(state.diarization_error, None);
    assert!(state.tape_diarization_enabled);
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig { .. })
    )));
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Ai(AiEffect::AiRefreshManagedStatus { .. })
    )));

    // A configured non-.onnx slot becomes an honest error and turns Identify
    // speakers off (never silently using a broken file).
    let base = state.managed_ai.config.clone();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                custom_diarization_seg_model: Some(bad.to_string_lossy().into_owned()),
                ..base
            },
        ))),
    );
    assert!(!state.diarization_models_installed);
    assert!(!state.tape_diarization_enabled);
    assert!(
        state
            .diarization_error
            .as_deref()
            .is_some_and(|err| err.contains(".onnx")),
        "expected .onnx validation error, got {:?}",
        state.diarization_error
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::StoreSaveTapeDiarizationEnabled { enabled: false }
    )));

    // Draft path apply persists and re-resolves without per-keystroke I/O.
    let base = state.managed_ai.config.clone();
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                custom_diarization_seg_model: None,
                custom_diarization_emb_model: Some(emb.to_string_lossy().into_owned()),
                ..base
            },
        ))),
    );
    let draft = seg.to_string_lossy().into_owned();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::CustomDiarizationSegModel,
            value: draft.clone(),
        }),
    );
    assert!(fx.is_empty());
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftsApplied),
    );
    assert_eq!(
        state
            .managed_ai
            .config
            .custom_diarization_seg_model
            .as_deref(),
        Some(draft.as_str())
    );
    assert!(state.diarization_models_installed);
    assert_eq!(state.diarization_error, None);
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig { .. })
    )));
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Ai(AiEffect::AiRefreshManagedStatus { .. })
    )));

    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn speaker_model_picker_filter_accepts_onnx_paths() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::BrowseCustomModelFileRequested(
            AiCustomPathField::CustomDiarizationEmbModel,
        )),
    );
    assert_eq!(
        state.managed_ai.browsing_custom_path,
        Some(AiCustomPathField::CustomDiarizationEmbModel)
    );
    assert!(fx.contains(&AppEffect::Ai(AiEffect::PickCustomModelFile {
        field: AiCustomPathField::CustomDiarizationEmbModel,
    })));
}
