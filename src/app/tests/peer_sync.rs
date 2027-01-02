use super::*;

fn sample_peer_info() -> PeerSyncInfoData {
    PeerSyncInfoData {
        device_id: "a1a2a3a4a5a6a7a8".to_owned(),
        fingerprint: "abcd-ef01".to_owned(),
        pairing_code: "ESSA1:secret-payload".to_owned(),
        paired_devices: Vec::new(),
        sealed_event_count: 3,
        node_id: Some("node-a".to_owned()),
        pairing_qr_svg: b"<svg>qr</svg>".to_vec(),
        lan_firewall: LanFirewallInfoData {
            kind: LanFirewallKindData::Ufw,
            lan_cidr: Some("192.168.1.0/24".to_owned()),
            command_preview: Some(
                "pkexec ufw allow proto udp from 192.168.1.0/24 comment \"Essencia LAN sync\""
                    .to_owned(),
            ),
            pkexec_available: true,
            detail: "UFW detected · LAN subnet 192.168.1.0/24.".to_owned(),
        },
        sync_images: true,
        sync_audio: true,
        allow_relay: false,
    }
}

#[test]
fn peer_sync_tab_sits_between_storage_and_about() {
    assert_eq!(SettingsTab::ALL.len(), 7);
    assert_eq!(SettingsTab::ALL[3], SettingsTab::Tape);
    assert_eq!(SettingsTab::ALL[4], SettingsTab::Storage);
    assert_eq!(SettingsTab::ALL[5], SettingsTab::PeerSync);
    assert_eq!(SettingsTab::ALL[6], SettingsTab::About);
    assert_eq!(SettingsTab::LocalModels.label(), "Local Models");
    assert_eq!(SettingsTab::Tape.label(), "Tape");
    assert_eq!(SettingsTab::PeerSync.label(), "Sync");
}

#[test]
fn peer_sync_tab_open_auto_starts_lan_listen_with_no_paired_devices() {
    let mut state = boot();
    assert!(state.peer_sync.paired_devices.is_empty());

    // Opening Settings → Peer Sync with 0 paired devices starts the
    // listener so a phone can scan the pairing QR code immediately.
    let fx = update_with_effects(
        &mut state,
        AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
    );
    assert_eq!(
        fx,
        vec![
            AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo),
            AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening { on: true })
        ]
    );
    assert!(state.peer_sync.lan_listen_pending);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true))),
    );
    assert!(state.peer_sync.lan_listening);
    assert!(!state.peer_sync.lan_listen_pending);

    // A later info refresh with 0 paired devices while on the tab does
    // not re-emit (already listening).
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Ok(Box::new(
            sample_peer_info(),
        )))),
    );
    assert!(fx.is_empty(), "already listening needs no restart: {fx:?}");
    assert!(state.peer_sync.lan_listening);
}

#[test]
fn peer_sync_tab_auto_listen_pause_survives_reopen_and_info_refresh() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true))),
    );
    assert!(state.peer_sync.lan_listening);

    // Toggling Listen on LAN OFF stops the listener and pauses
    // auto-listen until the user toggles it back ON.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenToggleRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: false
        })]
    );
    assert!(state.peer_sync.lan_paused_by_user);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(false))),
    );
    assert!(!state.peer_sync.lan_listening);
    assert!(!state.peer_sync.lan_listen_pending);

    // Reopening the tab does not auto-restart a paused listener.
    let fx = update_with_effects(
        &mut state,
        AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
    );
    assert!(
        fx.is_empty(),
        "paused listener must not restart on reopen: {fx:?}"
    );
    assert!(!state.peer_sync.lan_listen_pending);

    // Refreshing info (even with a paired device) also leaves it paused.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Ok(Box::new(
            sample_peer_info_with_pair(),
        )))),
    );
    assert!(
        fx.is_empty(),
        "paused listener must not restart on refresh: {fx:?}"
    );
    assert!(!state.peer_sync.lan_listening);

    // Toggling it back ON clears the pause and starts the listener.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenToggleRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: true
        })]
    );
    assert!(!state.peer_sync.lan_paused_by_user);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true))),
    );
    assert!(state.peer_sync.lan_listening);
}

#[test]
fn peer_sync_info_loaded_with_paired_device_still_auto_starts_off_tab() {
    let mut state = boot();
    assert_eq!(state.settings_tab, None);

    // Existing boot auto-listen with a paired device stays intact even
    // when the Peer Sync tab is not open.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Ok(Box::new(
            sample_peer_info_with_pair(),
        )))),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: true
        })]
    );
    assert!(state.peer_sync.lan_listen_pending);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true))),
    );
    assert!(state.peer_sync.lan_listening);
}

#[test]
fn peer_sync_load_copy_pair_and_unpair_transitions_stay_off_sync_status() {
    let mut state = boot();
    let sync_before = state.sync_status.clone();

    // Selecting the tab loads info exactly once (and auto-starts the
    // LAN listener so a phone can scan the pairing QR code right away).
    let fx = update_with_effects(
        &mut state,
        AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
    );
    assert_eq!(
        fx,
        vec![
            AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo),
            AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening { on: true })
        ]
    );
    assert!(state.peer_sync.loading);
    assert!(state.peer_sync.lan_listen_pending);
    let fx = update_with_effects(
        &mut state,
        AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
    );
    assert!(fx.is_empty(), "in-flight load is not duplicated");

    // Copy before load: honest peer error, sync status untouched.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncCopyCodeRequested),
    );
    assert_eq!(
        state.peer_sync.error.as_deref(),
        Some("Pairing code is not loaded yet.")
    );
    assert_eq!(state.sync_status, sync_before);

    // Info load populates the panel; status is peer-only copy.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Ok(Box::new(
            sample_peer_info(),
        )))),
    );
    assert!(state.peer_sync.loaded);
    assert!(!state.peer_sync.loading);
    assert_eq!(state.peer_sync.device_id, "a1a2a3a4a5a6a7a8");
    assert_eq!(state.peer_sync.fingerprint, "abcd-ef01");
    assert!(state.peer_sync.status.contains("No paired devices"));
    assert!(state.peer_sync.status.contains("3 sealed events"));
    assert_eq!(state.peer_sync.error, None);
    assert_eq!(state.sync_status, sync_before);

    // Debug must never leak the vault-bearing pairing code or draft.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPasteDraftChanged(
            "ESSA1:draft-secret".to_owned(),
        )),
    );
    let debug = format!("{:?}", state.peer_sync);
    assert!(!debug.contains("secret-payload"));
    assert!(!debug.contains("draft-secret"));
    assert!(debug.contains("[redacted]"));

    // Copy now succeeds and flips only peer feedback.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncCopyCodeRequested),
    );
    assert!(state.peer_sync.pairing_code_copied);
    assert!(state.peer_sync.status.contains("copied"));
    assert_eq!(state.sync_status, sync_before);

    // Empty paste is a peer error with no effect; a real paste emits a
    // trimmed pair effect and marks the request in flight.
    let mut blank = boot();
    update(
        &mut blank,
        AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
    );
    let fx = update_with_effects(
        &mut blank,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequested),
    );
    assert!(fx.is_empty());
    assert!(blank.peer_sync.error.as_deref().unwrap().contains("ESSA"));

    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
            code: "ESSA1:draft-secret".to_owned()
        })]
    );
    assert!(state.peer_sync.pairing_in_progress);

    // Pair reply inserts the device, clears the draft, refreshes info.
    let summary = PairedDeviceSummary {
        device_id: "b1b2b3b4b5b6b7b8".to_owned(),
        label: "Pixel".to_owned(),
        node_id: Some("node-1".to_owned()),
        server_url: None,
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Ok(Box::new(
            PeerSyncPairOutcome {
                device: summary,
                vault_adopted: false,
            },
        )))),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo)]
    );
    assert!(!state.peer_sync.pairing_in_progress);
    assert!(state.peer_sync.paste_draft.is_empty());
    assert_eq!(state.peer_sync.paired_devices.len(), 1);
    assert_eq!(state.sync_status, sync_before);

    // Unpair is two-step: request arms, cancel clears with no effect, and
    // confirm removes the device and refreshes.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairRequested(
            "b1b2b3b4b5b6b7b8".to_owned(),
        )),
    );
    assert!(fx.is_empty(), "unpair request only arms confirmation");
    assert_eq!(
        state.peer_sync.pending_unpair_device_id.as_deref(),
        Some("b1b2b3b4b5b6b7b8")
    );
    assert_eq!(state.peer_sync.unpairing_device_id, None);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairCancelled),
    );
    assert!(fx.is_empty());
    assert_eq!(state.peer_sync.pending_unpair_device_id, None);
    assert_eq!(state.peer_sync.paired_devices.len(), 1);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairConfirmed(
            "b1b2b3b4b5b6b7b8".to_owned(),
        )),
    );
    assert!(fx.is_empty(), "confirm without request is inert");
    assert_eq!(state.peer_sync.paired_devices.len(), 1);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairRequested(
            "b1b2b3b4b5b6b7b8".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairConfirmed(
            "b1b2b3b4b5b6b7b8".to_owned(),
        )),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreUnpairDevice {
            device_id: "b1b2b3b4b5b6b7b8".to_owned()
        })]
    );
    assert_eq!(state.peer_sync.pending_unpair_device_id, None);
    assert_eq!(
        state.peer_sync.unpairing_device_id.as_deref(),
        Some("b1b2b3b4b5b6b7b8")
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairFinished(Ok(
            "b1b2b3b4b5b6b7b8".to_owned(),
        ))),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo)]
    );
    assert!(state.peer_sync.paired_devices.is_empty());
    assert_eq!(state.peer_sync.unpairing_device_id, None);
    assert_eq!(state.sync_status, sync_before);

    // Failures land in the peer channel only.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Err(
            "invalid pairing code: bad".to_owned(),
        ))),
    );
    assert_eq!(
        state.peer_sync.error.as_deref(),
        Some("invalid pairing code: bad")
    );
    assert!(state.persistence_error.is_none());
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError),
    );
    assert_eq!(state.peer_sync.error, None);
    assert_eq!(state.sync_status, sync_before);
}

#[test]
fn peer_sync_vault_conflict_merge_erase_arm_and_cancel_transitions() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPasteDraftChanged(
            "ESSA2:conflict-code".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
            code: "ESSA2:conflict-code".to_owned()
        })]
    );
    assert!(state.peer_sync.pairing_in_progress);

    // Conflict arrives: panel state only, no error banner.
    let conflict = VaultConflictData {
        label: "Pixel".to_owned(),
        device_id: "b1b2b3b4b5b6b7b8".to_owned(),
        fingerprint: "abcd-ef01".to_owned(),
    };
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultConflictDetected(
            conflict.clone(),
        )),
    );
    assert_eq!(state.peer_sync.vault_conflict, Some(conflict.clone()));
    assert!(!state.peer_sync.pairing_in_progress);
    assert!(state.peer_sync.error.is_none());

    // Merge emits the merge effect with the conflicted draft.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultMergeRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(
            PeerSyncEffect::StoreMergeAndPairFromCode {
                code: "ESSA2:conflict-code".to_owned()
            }
        )]
    );
    assert!(state.peer_sync.vault_resolving);

    // A failed merge leaves the conflict up for another choice.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultResolveFinished(Err(
            "vault merge aborted".to_owned(),
        ))),
    );
    assert!(!state.peer_sync.vault_resolving);
    assert_eq!(state.peer_sync.vault_conflict, Some(conflict.clone()));
    assert_eq!(
        state.peer_sync.error.as_deref(),
        Some("vault merge aborted")
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError),
    );

    // Erase is two-step: first click arms only, second executes.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultEraseRequested),
    );
    assert!(fx.is_empty(), "first erase click only arms");
    assert!(state.peer_sync.vault_erase_armed);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultEraseRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(
            PeerSyncEffect::StoreEraseAndPairFromCode {
                code: "ESSA2:conflict-code".to_owned()
            }
        )]
    );

    // Resolution clears the conflict and reloads workspace + panel.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultResolveFinished(Ok(Box::new(
            PeerSyncVaultResolveOutcome {
                device: PairedDeviceSummary {
                    device_id: "b1b2b3b4b5b6b7b8".to_owned(),
                    label: "Pixel".to_owned(),
                    node_id: None,
                    server_url: None,
                },
                erased: true,
            },
        )))),
    );
    assert_eq!(
        fx,
        vec![
            AppEffect::StoreReloadWorkspace,
            AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo)
        ]
    );
    assert!(state.peer_sync.vault_conflict.is_none());
    assert!(!state.peer_sync.vault_erase_armed);
    assert!(state.peer_sync.paste_draft.is_empty());
    assert_eq!(state.peer_sync.paired_devices.len(), 1);
    assert!(
        state
            .peer_sync
            .vault_notice
            .as_deref()
            .unwrap()
            .contains("erased")
    );

    // Cancel dismisses a fresh conflict; editing the draft clears it.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultConflictDetected(
            conflict.clone(),
        )),
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultConflictCancelled),
    );
    assert!(state.peer_sync.vault_conflict.is_none());
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultConflictDetected(conflict)),
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPasteDraftChanged(
            "ESSA2:other".to_owned(),
        )),
    );
    assert!(state.peer_sync.vault_conflict.is_none());
}

fn sample_sync_outcome(workspace_changed: bool) -> PeerSyncSyncOutcome {
    PeerSyncSyncOutcome {
        applied: 2,
        stale: 0,
        failed: 0,
        events_sent: 3,
        batches_sent: 1,
        blobs_sent: 1,
        blobs_received: 1,
        blob_failed: 0,
        peers_contacted: 1,
        peers_failed: 0,
        summary: "Synced with 1 peer(s): 3 sent · 2 applied".to_owned(),
        at: "2026-12-13 10:00:00".to_owned(),
        workspace_changed,
    }
}

#[test]
fn peer_sync_sync_now_and_listen_transitions_stay_off_sync_status() {
    let mut state = boot();
    let sync_before = state.sync_status.clone();
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Ok(Box::new(
            sample_peer_info(),
        )))),
    );
    assert_eq!(state.peer_sync.node_id.as_deref(), Some("node-a"));
    assert!(!state.peer_sync.pairing_qr_svg.is_empty());

    // Sync now: in-flight flag + effect exactly once.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncNowRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreSyncPeersNow)]
    );
    assert!(state.peer_sync.syncing);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncNowRequested),
    );
    assert!(fx.is_empty(), "duplicate sync-now is a no-op");

    // Success with changed workspace: last_sync recorded, reload +
    // info refresh emitted, sync status untouched.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncFinished(Ok(Box::new(
            sample_sync_outcome(true),
        )))),
    );
    assert_eq!(
        fx,
        vec![
            AppEffect::StoreReloadWorkspace,
            AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo)
        ]
    );
    assert!(!state.peer_sync.syncing);
    let last = state
        .peer_sync
        .last_sync
        .as_ref()
        .expect("last sync recorded");
    assert_eq!(last.applied, 2);
    assert_eq!(last.sent, 3);
    assert_eq!(last.blobs_received, 1);
    assert!(last.summary.contains("Synced with 1 peer(s)"));
    assert_eq!(state.sync_status, sync_before);

    // Failure lands only in the peer channel.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncNowRequested),
    );
    assert!(state.peer_sync.syncing);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncFinished(Err(
            "Sync now reached no peers".to_owned(),
        ))),
    );
    assert!(!state.peer_sync.syncing);
    assert_eq!(
        state.peer_sync.error.as_deref(),
        Some("Sync now reached no peers")
    );
    assert_eq!(state.sync_status, sync_before);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError),
    );

    // Listen toggle on -> effect, reply flips state; toggle off again.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenToggleRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: true
        })]
    );
    assert!(state.peer_sync.lan_listen_pending);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true))),
    );
    assert!(state.peer_sync.lan_listening);
    assert!(!state.peer_sync.lan_listen_pending);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenToggleRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: false
        })]
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(false))),
    );
    assert!(!state.peer_sync.lan_listening);

    // A finished listen session records stats; the listener stays
    // up across sessions (auto-listen until toggled off).
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true))),
    );
    assert!(state.peer_sync.lan_listening);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenSessionFinished(Ok(
            Box::new(sample_sync_outcome(false)),
        ))),
    );
    assert!(fx.is_empty(), "unchanged workspace needs no reload");
    assert!(
        state.peer_sync.lan_listening,
        "listener survives the session"
    );
    assert_eq!(
        state
            .peer_sync
            .last_sync
            .as_ref()
            .expect("recorded")
            .applied,
        2
    );
    assert_eq!(state.sync_status, sync_before);

    // Vault adoption feedback surfaces on the peer channel only.
    let summary = PairedDeviceSummary {
        device_id: "c1c2c3c4c5c6c7c8".to_owned(),
        label: "Phone".to_owned(),
        node_id: Some("node-c".to_owned()),
        server_url: None,
    };
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Ok(Box::new(
            PeerSyncPairOutcome {
                device: summary,
                vault_adopted: true,
            },
        )))),
    );
    assert!(
        state
            .peer_sync
            .vault_notice
            .as_deref()
            .is_some_and(|notice| notice.contains("adopted")),
        "adoption notice shown: {:?}",
        state.peer_sync.vault_notice
    );
    assert_eq!(state.sync_status, sync_before);
}

#[test]
fn peer_sync_auto_listen_sync_prefs_and_silent_auto_sync_transitions() {
    let mut state = boot();
    let sync_before = state.sync_status.clone();
    let mut info = sample_peer_info();
    info.paired_devices = vec![PairedDeviceSummary {
        device_id: "b1b2b3b4b5b6b7b8".to_owned(),
        label: "Pixel".to_owned(),
        node_id: Some("node-b".to_owned()),
        server_url: None,
    }];
    info.sync_images = false;

    // Paired info load auto-starts the listener and adopts prefs.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Ok(Box::new(info)))),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: true
        })]
    );
    assert!(state.peer_sync.lan_listen_pending);
    assert!(!state.peer_sync.sync_images);
    assert!(state.peer_sync.sync_audio);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true))),
    );
    assert!(state.peer_sync.lan_listening);

    // Toggling Listen OFF pauses auto-listen: a later info refresh
    // does not restart it.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenToggleRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: false
        })]
    );
    assert!(state.peer_sync.lan_paused_by_user);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(false))),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Ok(Box::new(
            sample_peer_info_with_pair(),
        )))),
    );
    assert!(
        fx.is_empty(),
        "paused listener must not auto-restart: {fx:?}"
    );
    assert!(!state.peer_sync.lan_listening);

    // Sync audio toggle persists the full prefs pair.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncAudioToggled(false)),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreSaveSyncPrefs {
            sync_images: true,
            sync_audio: false,
            allow_relay: false,
        })]
    );
    assert!(!state.peer_sync.sync_audio);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncPrefsSaved(Ok((
            true, false, false,
        )))),
    );
    assert!(state.peer_sync.sync_images && !state.peer_sync.sync_audio);
    assert!(!state.peer_sync.allow_relay, "relay defaults off");

    // Relay toggle while NOT listening: save only, no restart.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncAllowRelayToggled(true)),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreSaveSyncPrefs {
            sync_images: true,
            sync_audio: false,
            allow_relay: true,
        })]
    );
    assert!(state.peer_sync.allow_relay);

    // Relay toggle while listening: save, then a clean stop/start
    // restart (chained in order) so the new preset binds at once.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true))),
    );
    assert!(state.peer_sync.lan_listening);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncAllowRelayToggled(false)),
    );
    assert_eq!(
        fx,
        vec![
            AppEffect::PeerSync(PeerSyncEffect::StoreSaveSyncPrefs {
                sync_images: true,
                sync_audio: false,
                allow_relay: false,
            }),
            AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening { on: false }),
            AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening { on: true }),
        ]
    );
    assert!(state.peer_sync.lan_listen_pending);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(false))),
    );
    assert!(!state.peer_sync.lan_listening);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true))),
    );
    assert!(state.peer_sync.lan_listening && !state.peer_sync.allow_relay);

    // Silent auto-sync failure: no banner, no status change.
    let status_before = state.peer_sync.status.clone();
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncAutoSyncFinished(Err(
            "peer unreachable".to_owned(),
        ))),
    );
    assert!(fx.is_empty());
    assert_eq!(state.peer_sync.error, None);
    assert_eq!(state.peer_sync.status, status_before);
    assert_eq!(state.sync_status, sync_before);

    // Silent auto-sync success with inbound change reloads quietly.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncAutoSyncFinished(Ok(Box::new(
            sample_sync_outcome(true),
        )))),
    );
    assert_eq!(
        fx,
        vec![
            AppEffect::StoreReloadWorkspace,
            AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo)
        ]
    );
    assert_eq!(state.peer_sync.error, None);
}

fn sample_peer_info_with_pair() -> PeerSyncInfoData {
    let mut info = sample_peer_info();
    info.paired_devices = vec![PairedDeviceSummary {
        device_id: "b1b2b3b4b5b6b7b8".to_owned(),
        label: "Pixel".to_owned(),
        node_id: Some("node-b".to_owned()),
        server_url: None,
    }];
    info
}

#[test]
fn peer_sync_pair_request_banner_transitions() {
    let mut state = boot();
    let sync_before = state.sync_status.clone();
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Ok(Box::new(
            sample_peer_info(),
        )))),
    );
    let pending = PendingPairRequest {
        device_id: "d1d2d3d4d5d6d7d8".to_owned(),
        label: "Essencia Mobile".to_owned(),
        node_id: "e".repeat(64),
    };

    // Received: banner state set, no effects, second request does
    // not displace the first.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestReceived(
            pending.clone(),
        )),
    );
    assert!(fx.is_empty());
    assert_eq!(state.peer_sync.pending_pair_request, Some(pending.clone()));
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestReceived(
            PendingPairRequest {
                device_id: "ffffffffffffffff".to_owned(),
                ..pending.clone()
            },
        )),
    );
    assert_eq!(state.peer_sync.pending_pair_request, Some(pending.clone()));

    // Accept: banner clears and the decision effect fires.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestRespond { accepted: true }),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(
            PeerSyncEffect::StoreRespondPairRequest { accepted: true }
        )]
    );
    assert!(state.peer_sync.pending_pair_request.is_none());
    assert!(state.peer_sync.status.contains("Pairing accepted"));

    // Runtime persisted the peer: it joins the paired list and an
    // authoritative info refresh is requested.
    let summary = PairedDeviceSummary {
        device_id: pending.device_id.clone(),
        label: pending.label.clone(),
        node_id: Some(pending.node_id.clone()),
        server_url: None,
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestAccepted(
            summary.clone(),
        )),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo)]
    );
    assert!(state.peer_sync.loading);
    assert!(
        state.peer_sync.paired_devices.contains(&summary),
        "accepted peer listed before refresh lands"
    );

    // Decline path: banner clears, decision effect fires, nothing
    // else changes.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestReceived(
            PendingPairRequest {
                device_id: "e1e2e3e4e5e6e7e8".to_owned(),
                ..pending.clone()
            },
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestRespond { accepted: false }),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(
            PeerSyncEffect::StoreRespondPairRequest { accepted: false }
        )]
    );
    assert!(state.peer_sync.pending_pair_request.is_none());
    assert!(
        !state
            .peer_sync
            .paired_devices
            .iter()
            .any(|row| row.device_id == "e1e2e3e4e5e6e7e8")
    );

    // Respond with nothing pending is a no-op; expiry clear only
    // drops a matching banner.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestRespond { accepted: true }),
    );
    assert!(fx.is_empty());
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestReceived(
            pending.clone(),
        )),
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestCleared(
            "ffffffffffffffff".to_owned(),
        )),
    );
    assert_eq!(state.peer_sync.pending_pair_request, Some(pending.clone()));
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestCleared(
            pending.device_id.clone(),
        )),
    );
    assert!(state.peer_sync.pending_pair_request.is_none());

    assert_eq!(state.sync_status, sync_before, "sync status untouched");
}

#[test]
fn peer_sync_lan_firewall_apply_and_copy_transitions_stay_off_sync_status() {
    let mut state = boot();
    let sync_before = state.sync_status.clone();

    // Loaded probe: UFW + subnet + preview ride the info payload.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Ok(Box::new(
            sample_peer_info(),
        )))),
    );
    assert_eq!(state.peer_sync.lan_firewall.kind, LanFirewallKindData::Ufw);
    assert_eq!(
        state.peer_sync.lan_firewall.lan_cidr.as_deref(),
        Some("192.168.1.0/24")
    );
    assert!(state.peer_sync.lan_firewall.can_apply());
    assert!(state.peer_sync.lan_firewall.command_preview.is_some());

    // Apply: exactly one StoreApplyLanFirewall effect carrying the
    // previewed kind+cidr; duplicate requests are no-ops.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncApplyLanFirewallRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreApplyLanFirewall {
            kind: LanFirewallKindData::Ufw,
            lan_cidr: "192.168.1.0/24".to_owned(),
        })]
    );
    assert!(state.peer_sync.lan_firewall_applying);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncApplyLanFirewallRequested),
    );
    assert!(fx.is_empty(), "duplicate apply is a no-op");

    // Success: feedback + status, applying cleared, sync untouched.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncApplyLanFirewallFinished(Ok(
            "Allowed incoming UDP from 192.168.1.0/24 for LAN sync via UFW (pkexec).".to_owned(),
        ))),
    );
    assert!(!state.peer_sync.lan_firewall_applying);
    assert!(
        state
            .peer_sync
            .lan_firewall_feedback
            .as_deref()
            .is_some_and(|msg| msg.contains("Allowed incoming UDP"))
    );
    assert!(state.peer_sync.status.contains("Allowed incoming UDP"));
    assert_eq!(state.peer_sync.error, None);
    assert_eq!(state.sync_status, sync_before);

    // Copy fallback: marks copied + feedback (the shell writes the
    // clipboard); an empty preview is an honest peer error.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncCopyLanFirewallCommandRequested),
    );
    assert!(state.peer_sync.lan_firewall_copied);
    assert!(
        state
            .peer_sync
            .lan_firewall_feedback
            .as_deref()
            .is_some_and(|msg| msg.contains("copied"))
    );
    assert_eq!(state.sync_status, sync_before);

    // Failure (e.g. Polkit cancel 126) lands in the peer channel only.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncApplyLanFirewallRequested),
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncApplyLanFirewallFinished(Err(
            "Firewall change cancelled (pkexec exit 126).".to_owned(),
        ))),
    );
    assert!(!state.peer_sync.lan_firewall_applying);
    assert_eq!(
        state.peer_sync.error.as_deref(),
        Some("Firewall change cancelled (pkexec exit 126).")
    );
    assert_eq!(state.peer_sync.lan_firewall_feedback, None);
    assert_eq!(state.sync_status, sync_before);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError),
    );

    // No detected firewall: apply and copy are honest errors, no effect.
    let mut bare = boot();
    let fx = update_with_effects(
        &mut bare,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncApplyLanFirewallRequested),
    );
    assert!(fx.is_empty());
    assert!(
        bare.peer_sync
            .error
            .as_deref()
            .is_some_and(|err| err.contains("UFW or firewalld")),
        "honest no-firewall error: {:?}",
        bare.peer_sync.error
    );
    assert!(!bare.peer_sync.lan_firewall_applying);
    update(
        &mut bare,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncCopyLanFirewallCommandRequested),
    );
    assert!(!bare.peer_sync.lan_firewall_copied);
    assert!(
        bare.peer_sync
            .error
            .as_deref()
            .is_some_and(|err| err.contains("No firewall command preview"))
    );
    assert_eq!(bare.sync_status, sync_before);
}

#[test]
fn search_query_always_routes_to_the_local_store() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    assert_eq!(
        fx,
        vec![AppEffect::StoreSearch {
            seq: 1,
            query: "sample".to_owned()
        }]
    );
}

#[test]
fn workspace_loaded_hydrates_local_mode_and_surfaces_store_errors() {
    // Local mode: full hydration including preferences.
    let mut state = boot();
    update(&mut state, AppMessage::HideSidebar);
    let _ = update_with_effects(
        &mut state,
        AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
    );
    assert_eq!(state.captures.len(), 1);
    assert_eq!(state.captures[0].id, "cap-db-1");
    assert_eq!(state.tasks.len(), 1);
    assert_eq!(state.theme, ThemeMode::Dark);
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    assert!(state.reduced_motion);
    assert_eq!(state.db_location, "in-memory");
    assert_eq!(state.load_state, ViewLoadState::Ready);

    // Error path lands in the persistence banner and can be dismissed.
    let _ = update_with_effects(
        &mut state,
        AppMessage::WorkspaceLoaded(Err("db locked".to_owned())),
    );
    assert_eq!(state.persistence_error.as_deref(), Some("db locked"));
    update(&mut state, AppMessage::DismissPersistenceError);
    assert!(state.persistence_error.is_none());
    let _ = update_with_effects(
        &mut state,
        AppMessage::PersistenceFailed("write failed".to_owned()),
    );
    assert_eq!(state.persistence_error.as_deref(), Some("write failed"));
    let fx = update_with_effects(&mut state, AppMessage::DismissPersistenceError);
    assert!(fx.is_empty());
    assert!(state.persistence_error.is_none());
}

#[test]
fn peer_sync_recovery_export_floor_confirm_and_effect_chain() {
    let mut state = boot();
    // Pick request emits the native save dialog effect.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryExportPickRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::PickRecoverySaveFile)]
    );
    // Dialog cancel resets the sheet; a pick arms the passphrase sheet.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoverySaveFilePicked(Ok(None))),
    );
    assert_eq!(state.peer_sync.recovery_export_path, None);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoverySaveFilePicked(Ok(Some(
            "/tmp/x/.essencia-key".to_owned(),
        )))),
    );
    assert_eq!(
        state.peer_sync.recovery_export_path.as_deref(),
        Some("/tmp/x/.essencia-key")
    );

    // Too short → honest floor error, no effect (ADR-0110 invariant 2).
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryPassphraseChanged(
            "short".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryExportRequested),
    );
    assert!(fx.is_empty());
    assert_eq!(
        state.peer_sync.error.as_deref(),
        Some("Passphrase needs at least 12 characters.")
    );
    // Long but weak → estimated-bits floor error.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryPassphraseChanged(
            "aaaaaaaaaaaa".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryExportRequested),
    );
    assert!(fx.is_empty());
    assert!(state.peer_sync.error.as_deref().unwrap().contains("bits"));
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError),
    );

    // Strong but unconfirmed → mismatch error.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryPassphraseChanged(
            "Tr0ub4dor&3-morning".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryExportRequested),
    );
    assert!(fx.is_empty());
    assert_eq!(
        state.peer_sync.error.as_deref(),
        Some("Passphrases do not match.")
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError),
    );

    // Confirmed → seal + write effect carries the draft and the path.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryConfirmChanged(
            "Tr0ub4dor&3-morning".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryExportRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(
            PeerSyncEffect::StoreExportRecoveryKey {
                passphrase: "Tr0ub4dor&3-morning".to_owned(),
                path: "/tmp/x/.essencia-key".to_owned(),
            }
        )]
    );
    assert!(state.peer_sync.recovery_export_in_progress);
    // Success clears the passphrase drafts and reports honestly.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryExported(Ok(
            "wrote .essencia-key to /tmp/x/.essencia-key".to_owned(),
        ))),
    );
    assert!(!state.peer_sync.recovery_export_in_progress);
    assert_eq!(state.peer_sync.recovery_passphrase, "");
    assert_eq!(state.peer_sync.recovery_confirm, "");
    assert_eq!(state.peer_sync.recovery_export_path, None);
    assert!(
        state
            .peer_sync
            .recovery_notice
            .as_ref()
            .unwrap()
            .contains(".essencia-key")
    );
}

#[test]
fn peer_sync_recovery_restore_choice_merge_erase_arm_and_cancel() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRestorePickRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::PickRecoveryKeyFile)]
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryFilePicked(Ok(Some(
            "/tmp/k/.essencia-key".to_owned(),
        )))),
    );
    // Empty passphrase rejected before any effect.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRestoreRequested),
    );
    assert!(fx.is_empty());
    assert_eq!(
        state.peer_sync.error.as_deref(),
        Some("Enter the recovery passphrase first.")
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError),
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryPassphraseChanged(
            "Tr0ub4dor&3-morning".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRestoreRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(
            PeerSyncEffect::StoreRestoreRecoveryKey {
                path: "/tmp/k/.essencia-key".to_owned(),
                passphrase: "Tr0ub4dor&3-morning".to_owned(),
            }
        )]
    );
    assert!(state.peer_sync.recovery_restore_in_progress);

    // Local data → the choice is raised; nothing changed yet (invariant 5).
    let choice = PeerSyncRestoreChoice {
        source_device: "b1b2b3b4b5b6b7b8".to_owned(),
        created_at: "2026-12-28T00:00:00Z".to_owned(),
        sealed_events: 4,
    };
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRestoreFinished(Ok(
            Box::new(PeerSyncRestoreOutcomeData::NeedsChoice {
                source_device: choice.source_device.clone(),
                created_at: choice.created_at.clone(),
                sealed_events: choice.sealed_events,
            }),
        ))),
    );
    assert!(!state.peer_sync.recovery_restore_in_progress);
    assert_eq!(
        state.peer_sync.recovery_restore_choice,
        Some(choice.clone())
    );

    // Merge emits erase:false; success clears the sheet and reloads.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryMergeRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(
            PeerSyncEffect::StoreRestoreRecoveryChoice {
                path: "/tmp/k/.essencia-key".to_owned(),
                passphrase: "Tr0ub4dor&3-morning".to_owned(),
                erase: false,
            }
        )]
    );
    assert!(state.peer_sync.recovery_choice_in_progress);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRestoreFinished(Ok(
            Box::new(PeerSyncRestoreOutcomeData::Merged { resealed: 4 }),
        ))),
    );
    assert!(!state.peer_sync.recovery_choice_in_progress);
    assert_eq!(state.peer_sync.recovery_restore_choice, None);
    assert_eq!(state.peer_sync.recovery_passphrase, "");
    assert_eq!(state.peer_sync.recovery_restore_path, None);
    assert!(
        state
            .peer_sync
            .recovery_notice
            .as_ref()
            .unwrap()
            .contains("Re-sealed 4")
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo)]
    );

    // Erase is two-step: first click arms only, second executes. Merged
    // cleared the sheet, so re-pick the file and re-enter the passphrase
    // before the choice is raised again.
    let rearm_choice = |state: &mut AppState| {
        update(
            state,
            AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryFilePicked(Ok(Some(
                "/tmp/k/.essencia-key".to_owned(),
            )))),
        );
        update(
            state,
            AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryPassphraseChanged(
                "Tr0ub4dor&3-morning".to_owned(),
            )),
        );
        update(
            state,
            AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRestoreFinished(Ok(
                Box::new(PeerSyncRestoreOutcomeData::NeedsChoice {
                    source_device: choice.source_device.clone(),
                    created_at: choice.created_at.clone(),
                    sealed_events: choice.sealed_events,
                }),
            ))),
        );
    };
    rearm_choice(&mut state);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryEraseRequested),
    );
    assert!(fx.is_empty(), "first erase click only arms");
    assert!(state.peer_sync.recovery_choice_armed);
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryEraseRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(
            PeerSyncEffect::StoreRestoreRecoveryChoice {
                path: "/tmp/k/.essencia-key".to_owned(),
                passphrase: "Tr0ub4dor&3-morning".to_owned(),
                erase: true,
            }
        )]
    );
    // Erase success reloads the workspace + panel.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRestoreFinished(Ok(
            Box::new(PeerSyncRestoreOutcomeData::Erased),
        ))),
    );
    assert_eq!(
        fx,
        vec![
            AppEffect::StoreReloadWorkspace,
            AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo),
        ]
    );

    // A failed choice keeps the panel up and re-arms nothing; cancel resets.
    rearm_choice(&mut state);
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRestoreFinished(Err(
            "recovery file is not a valid ESSAKEY1 envelope".to_owned(),
        ))),
    );
    assert!(!state.peer_sync.recovery_choice_armed);
    assert_eq!(
        state.peer_sync.recovery_restore_choice,
        Some(choice.clone())
    );
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryChoiceCancelled),
    );
    assert_eq!(state.peer_sync.recovery_restore_choice, None);
    assert_eq!(state.peer_sync.recovery_restore_path, None);
    assert_eq!(state.peer_sync.recovery_passphrase, "");
}

#[test]
fn peer_sync_recovery_rotate_two_step_and_pair_clear() {
    let mut state = boot();
    state.peer_sync.paired_devices = vec![PairedDeviceSummary {
        device_id: "b1b2b3b4b5b6b7b8".to_owned(),
        label: "Pixel".to_owned(),
        node_id: None,
        server_url: None,
    }];
    // First click only arms the honest-caveat confirm (invariant 3).
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRotateRequested),
    );
    assert!(fx.is_empty());
    assert!(state.peer_sync.recovery_rotate_armed);
    // Cancelling the confirmation disarms without rotating or clearing peers.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRotateCancelled),
    );
    assert!(fx.is_empty());
    assert!(!state.peer_sync.recovery_rotate_armed);
    assert_eq!(state.peer_sync.paired_devices.len(), 1);
    // Re-arm, then the second click rotates.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRotateRequested),
    );
    assert!(state.peer_sync.recovery_rotate_armed);
    // Second click rotates.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRotateRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreRotateVaultKey)]
    );
    assert!(state.peer_sync.recovery_rotate_in_progress);
    assert!(!state.peer_sync.recovery_rotate_armed);
    // Success clears the paired list (peers hold the old key) and reloads
    // the panel with the fresh pairing code.
    let fx = update_with_effects(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRotated(Ok(2))),
    );
    assert!(!state.peer_sync.recovery_rotate_in_progress);
    assert!(state.peer_sync.paired_devices.is_empty());
    assert!(
        state
            .peer_sync
            .recovery_notice
            .as_ref()
            .unwrap()
            .contains("Rotated")
    );
    assert_eq!(
        fx,
        vec![AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo)]
    );
    // Failure keeps the paired list and raises the error banner (re-seed:
    // the success above legitimately cleared it).
    state.peer_sync.paired_devices = vec![PairedDeviceSummary {
        device_id: "b1b2b3b4b5b6b7b8".to_owned(),
        label: "Pixel".to_owned(),
        node_id: None,
        server_url: None,
    }];
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRotated(Err(
            "vault merge aborted".to_owned(),
        ))),
    );
    assert!(!state.peer_sync.paired_devices.is_empty());
    assert_eq!(
        state.peer_sync.error.as_deref(),
        Some("vault merge aborted")
    );
}
