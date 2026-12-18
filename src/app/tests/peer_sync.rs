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
fn peer_sync_tab_sits_between_storage_and_integrations() {
    assert_eq!(SettingsTab::ALL.len(), 7);
    assert_eq!(SettingsTab::ALL[3], SettingsTab::Storage);
    assert_eq!(SettingsTab::ALL[4], SettingsTab::PeerSync);
    assert_eq!(SettingsTab::ALL[5], SettingsTab::Integrations);
    assert_eq!(SettingsTab::PeerSync.label(), "Peer Sync");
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
fn peer_sync_load_copy_pair_and_unpair_transitions_stay_off_mcp_status() {
    let mut state = boot();
    let mcp_before = state.sync_status.clone();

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

    // Copy before load: honest peer error, MCP untouched.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncCopyCodeRequested),
    );
    assert_eq!(
        state.peer_sync.error.as_deref(),
        Some("Pairing code is not loaded yet.")
    );
    assert_eq!(state.sync_status, mcp_before);
    assert!(state.mcp_error.is_none());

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
    assert_eq!(state.sync_status, mcp_before);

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
    assert_eq!(state.sync_status, mcp_before);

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
    assert_eq!(state.sync_status, mcp_before);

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
    assert_eq!(state.sync_status, mcp_before);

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
    assert!(state.mcp_error.is_none());
    assert!(state.persistence_error.is_none());
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError),
    );
    assert_eq!(state.peer_sync.error, None);
    assert_eq!(state.sync_status, mcp_before);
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
fn peer_sync_sync_now_and_listen_transitions_stay_off_mcp_status() {
    let mut state = boot();
    let mcp_before = state.sync_status.clone();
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
    // info refresh emitted, MCP status untouched.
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
    assert_eq!(state.sync_status, mcp_before);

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
    assert_eq!(state.sync_status, mcp_before);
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
    assert_eq!(state.sync_status, mcp_before);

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
    assert_eq!(state.sync_status, mcp_before);
    assert!(state.mcp_error.is_none());
}

#[test]
fn peer_sync_auto_listen_sync_prefs_and_silent_auto_sync_transitions() {
    let mut state = boot();
    let mcp_before = state.sync_status.clone();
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

    // Sync pictures toggle persists the full prefs pair.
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
    assert_eq!(state.sync_status, mcp_before);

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
    let mcp_before = state.sync_status.clone();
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

    assert_eq!(state.sync_status, mcp_before, "MCP status untouched");
}

#[test]
fn peer_sync_lan_firewall_apply_and_copy_transitions_stay_off_mcp_status() {
    let mut state = boot();
    let mcp_before = state.sync_status.clone();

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

    // Success: feedback + status, applying cleared, MCP untouched.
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
    assert_eq!(state.sync_status, mcp_before);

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
    assert_eq!(state.sync_status, mcp_before);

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
    assert_eq!(state.sync_status, mcp_before);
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
    assert_eq!(bare.sync_status, mcp_before);
}

#[test]
fn mcp_connect_sync_detail_suggestion_and_disconnect_flow() {
    let mut state = boot();
    let start_fx = update_with_effects(&mut state, AppMessage::Mcp(McpMessage::McpConnectManual));
    assert_eq!(state.mcp_auth, McpAuthState::StartingOAuth);
    assert_eq!(
        start_fx,
        vec![AppEffect::Mcp(McpEffect::McpStartOAuth {
            open_browser: false
        })]
    );

    let collections_before = state.collections.len();
    assert!(collections_before > 0, "mock boots with sample collections");
    let sync = McpSyncData {
        captures: vec![Capture {
            id: "rec-1".to_owned(),
            kind: CaptureKind::Voice,
            title: "Weekly standup".to_owned(),
            summary: "Discussed MCP client".to_owned(),
            body: String::new(),
            audio_duration: Some("03:20".to_owned()),
            image_caption: None,
            image_asset: None,
            audio_path: None,
            transcript: None,
            ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
            ai_discarded_image: false,
            tags: Vec::new(),
            links: Vec::new(),
            collection_ids: Vec::new(),
            related_ids: Vec::new(),
            created_label: "2026-12-07 10:00".to_owned(),
            created_at: Some("2026-12-07T10:00:00".to_owned()),
            deleted_at: None,
        }],
        tasks: vec![SpaceTask {
            id: "todo-1".to_owned(),
            title: "Ship Essential MCP".to_owned(),
            due_label: "Tomorrow".to_owned(),
            status: TaskStatus::Upcoming,
            capture_id: Some("rec-1".to_owned()),
            priority: Some("HIGH".to_owned()),
            updated_at: Some("2026-12-07T10:00:00Z".to_owned()),
            due_at: None,
        }],
        granted_scopes: vec![
            "search_read".to_owned(),
            "records_read".to_owned(),
            "todos_read".to_owned(),
            "todos_write".to_owned(),
        ],
        server_label: "Essential 1.0".to_owned(),
        capabilities: WorkspaceCapabilities {
            local_full: false,
            read_only: false,
            can_search_remote: true,
            can_read_records: true,
            can_read_notes: false,
            can_read_todos: true,
            can_write_todos: true,
            can_delete_todos: false,
            can_create_capture: false,
            can_delete_capture: false,
        },
        warnings: vec!["recordings: upstream device gate".to_owned()],
    };
    let _ = update_with_effects(
        &mut state,
        AppMessage::Mcp(McpMessage::McpWorkspaceSynced(Ok(Box::new(sync)))),
    );
    assert!(state.sync_status.connected);
    assert!(
        state
            .mcp_error
            .as_deref()
            .is_some_and(|e| e.contains("upstream device gate"))
    );
    assert_eq!(state.captures.len(), 1);
    assert_eq!(
        state.collections.len(),
        collections_before,
        "C6: a workspace sync must never clear local collections"
    );

    // Selecting a live recording lazily fetches its full summary/suggestions.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("rec-1".to_owned())),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Mcp(McpEffect::McpFetchDetail {
            capture_id: "rec-1".to_owned(),
            kind: CaptureKind::Voice,
        })]
    );

    // Deleting captures is refused honestly in Essential MCP v1.0.
    let _ = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteCapture("rec-1".to_owned())),
    );
    assert_eq!(state.captures.len(), 1);
    assert!(state.mcp_error.is_some());

    // Disconnecting is two-step: request arms, cancel clears with no effect,
    // and confirm restores local mode cleanly.
    let disc_fx = update_with_effects(
        &mut state,
        AppMessage::Mcp(McpMessage::McpDisconnectRequested),
    );
    assert!(
        disc_fx.is_empty(),
        "disconnect request only arms confirmation"
    );
    assert!(state.confirming_mcp_disconnect);
    let disc_fx = update_with_effects(
        &mut state,
        AppMessage::Mcp(McpMessage::McpDisconnectCancelled),
    );
    assert!(disc_fx.is_empty());
    assert!(!state.confirming_mcp_disconnect);
    let disc_fx = update_with_effects(
        &mut state,
        AppMessage::Mcp(McpMessage::McpDisconnectConfirmed),
    );
    assert!(disc_fx.is_empty(), "confirm without request is inert");
    update(
        &mut state,
        AppMessage::Mcp(McpMessage::McpDisconnectRequested),
    );
    let disc_fx = update_with_effects(
        &mut state,
        AppMessage::Mcp(McpMessage::McpDisconnectConfirmed),
    );
    assert_eq!(disc_fx, vec![AppEffect::Mcp(McpEffect::McpDisconnect)]);
    assert!(!state.confirming_mcp_disconnect);
    let _ = update_with_effects(
        &mut state,
        AppMessage::Mcp(McpMessage::McpDisconnected(Ok(()))),
    );
    assert!(!state.sync_status.connected);
    assert_eq!(state.mcp_auth, McpAuthState::Disconnected);
}

#[test]
fn mcp_search_drops_stale_sequence_numbers() {
    let mut state = boot();
    state.sync_status.connected = true;
    state.sync_status.capabilities.can_search_remote = true;

    let fx1 = update_with_effects(
        &mut state,
        AppMessage::SearchQueryChanged("alpha".to_owned()),
    );
    let fx2 = update_with_effects(
        &mut state,
        AppMessage::SearchQueryChanged("beta".to_owned()),
    );
    assert_eq!(
        fx1,
        vec![AppEffect::Mcp(McpEffect::McpSearchRemote {
            seq: 1,
            query: "alpha".to_owned()
        })]
    );
    assert_eq!(
        fx2,
        vec![AppEffect::Mcp(McpEffect::McpSearchRemote {
            seq: 2,
            query: "beta".to_owned()
        })]
    );

    // Stale seq=1 response must be ignored.
    let _ = update_with_effects(
        &mut state,
        AppMessage::Mcp(McpMessage::McpSearchCompleted {
            seq: 1,
            query: "alpha".to_owned(),
            result: Ok((Vec::new(), Vec::new())),
        }),
    );
    assert!(state.search_overlay.mcp_search_captures.is_none());

    // Matching seq=2 response is accepted.
    let _ = update_with_effects(
        &mut state,
        AppMessage::Mcp(McpMessage::McpSearchCompleted {
            seq: 2,
            query: "beta".to_owned(),
            result: Ok((Vec::new(), Vec::new())),
        }),
    );
    assert!(state.search_overlay.mcp_search_captures.is_some());
}

#[test]
fn search_effect_prefers_mcp_when_connected_and_store_when_offline() {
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
    // Connected: MCP remote search wins and no local effect is emitted.
    state.sync_status.connected = true;
    state.sync_status.capabilities.can_search_remote = true;
    let fx = update_with_effects(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Mcp(McpEffect::McpSearchRemote {
            seq: 2,
            query: "sample".to_owned()
        })]
    );
}

#[test]
fn workspace_loaded_hydrates_local_mode_but_never_overwrites_live_mcp() {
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

    // Connected: live MCP captures/tasks are preserved untouched.
    let mut connected = boot();
    connected.sync_status.connected = true;
    connected.captures = vec![capture("rec-live-1", "Live recording")];
    connected.tasks = vec![SpaceTask {
        id: "todo-live-1".to_owned(),
        title: "Live todo".to_owned(),
        due_label: "Tomorrow".to_owned(),
        status: TaskStatus::Upcoming,
        capture_id: None,
        priority: Some("HIGH".to_owned()),
        updated_at: Some("2026-12-07T10:00:00Z".to_owned()),
        due_at: None,
    }];
    let captures_before = connected.captures.clone();
    let tasks_before = connected.tasks.clone();
    let _ = update_with_effects(
        &mut connected,
        AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
    );
    assert_eq!(connected.captures, captures_before);
    assert_eq!(connected.tasks, tasks_before);

    // Error path lands in the persistence banner and can be dismissed.
    let _ = update_with_effects(
        &mut connected,
        AppMessage::WorkspaceLoaded(Err("db locked".to_owned())),
    );
    assert_eq!(connected.persistence_error.as_deref(), Some("db locked"));
    update(&mut connected, AppMessage::DismissPersistenceError);
    assert!(connected.persistence_error.is_none());
    let _ = update_with_effects(
        &mut connected,
        AppMessage::PersistenceFailed("write failed".to_owned()),
    );
    assert_eq!(connected.persistence_error.as_deref(), Some("write failed"));
    let fx = update_with_effects(&mut connected, AppMessage::DismissPersistenceError);
    assert!(fx.is_empty());
    assert!(connected.persistence_error.is_none());
}

#[test]
fn mcp_disconnect_resets_only_mcp_state_and_never_sample_data() {
    let mut state = boot();
    state.sync_status.connected = true;
    state.captures = vec![capture("rec-live-1", "Live recording")];
    let fx = update_with_effects(
        &mut state,
        AppMessage::Mcp(McpMessage::McpDisconnected(Ok(()))),
    );
    assert_eq!(fx, vec![AppEffect::StoreReloadWorkspace]);
    assert!(!state.sync_status.connected);
    assert_eq!(state.status, INITIAL_STATUS);
    // The store reload reply then restores honest local hydration.
}

#[test]
fn mcp_workspace_sync_keeps_local_events_and_collections() {
    let mut state = boot();
    let events_before = state.events.len();
    let collections_before = state.collections.len();
    assert!(events_before > 0 && collections_before > 0);
    update(
        &mut state,
        AppMessage::Mcp(McpMessage::McpWorkspaceSynced(Ok(Box::new(
            crate::app::McpSyncData {
                captures: Vec::new(),
                tasks: Vec::new(),
                granted_scopes: Vec::new(),
                server_label: "sync-test".to_owned(),
                capabilities: Default::default(),
                warnings: Vec::new(),
            },
        )))),
    );
    assert_eq!(
        state.events.len(),
        events_before,
        "events must survive sync"
    );
    assert_eq!(
        state.collections.len(),
        collections_before,
        "local collections must survive sync"
    );
}
