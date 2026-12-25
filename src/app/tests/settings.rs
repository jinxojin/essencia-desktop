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
