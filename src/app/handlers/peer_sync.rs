//! Layer 1 — Peer Sync messages.

use super::super::*;

pub(super) fn update(state: &mut AppState, message: PeerSyncMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        PeerSyncMessage::PeerSyncInfoRequested => {
            if !state.peer_sync.loading {
                state.peer_sync.loading = true;
                effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
            }
        }
        PeerSyncMessage::PeerSyncInfoLoaded(result) => {
            state.peer_sync.loading = false;
            match result {
                Ok(info) => {
                    state.peer_sync.loaded = true;
                    state.peer_sync.device_id = info.device_id;
                    state.peer_sync.fingerprint = info.fingerprint;
                    state.peer_sync.pairing_code = info.pairing_code;
                    state.peer_sync.pairing_code_copied = false;
                    state.peer_sync.paired_devices = info.paired_devices;
                    if let Some(armed) = state.peer_sync.pending_unpair_device_id.as_deref()
                        && !state
                            .peer_sync
                            .paired_devices
                            .iter()
                            .any(|device| device.device_id == armed)
                    {
                        state.peer_sync.pending_unpair_device_id = None;
                    }
                    state.peer_sync.sealed_event_count = info.sealed_event_count;
                    state.peer_sync.node_id = info.node_id;
                    state.peer_sync.pairing_qr_svg = info.pairing_qr_svg;
                    state.peer_sync.lan_firewall = info.lan_firewall;
                    state.peer_sync.sync_images = info.sync_images;
                    state.peer_sync.sync_audio = info.sync_audio;
                    state.peer_sync.allow_relay = info.allow_relay;
                    // Auto-listen: paired devices exist, or the Peer Sync tab
                    // is open (pairing QR scan needs a listener) — start it
                    // unless the user paused it. Toggling OFF pauses via the
                    // flag, so it survives later info refreshes.
                    if !state.peer_sync.paired_devices.is_empty()
                        || state.settings_tab == Some(SettingsTab::PeerSync)
                    {
                        auto_start_lan_listen(state, &mut effects);
                    }
                    if !state.peer_sync.lan_firewall_applying {
                        state.peer_sync.lan_firewall_copied = false;
                    }
                    state.peer_sync.status = domain::peer_sync_status_line(
                        state.peer_sync.paired_devices.len(),
                        state.peer_sync.sealed_event_count,
                    );
                    state.peer_sync.error = None;
                }
                Err(err) => {
                    show_error_toast(state, format!("Sync info failed: {err}"));
                    state.peer_sync.error = Some(err);
                }
            }
        }
        PeerSyncMessage::PeerSyncCopyCodeRequested => {
            if state.peer_sync.pairing_code.is_empty() {
                state.peer_sync.error = Some("Pairing code is not loaded yet.".to_owned());
                show_error_toast(state, "Pairing code is not loaded yet.".to_owned());
            } else {
                // The clipboard write itself runs in the UI shell
                // (`crate::ui::update_app` intercepts this message).
                state.peer_sync.pairing_code_copied = true;
                state.peer_sync.error = None;
                state.peer_sync.status =
                    "Pairing code copied — share it only with a device you trust.".to_owned();
                show_info_toast(
                    state,
                    "Copied — compare fingerprints on both devices before trusting the pair."
                        .to_owned(),
                );
            }
        }
        PeerSyncMessage::PeerSyncPasteDraftChanged(draft) => {
            // Editing the draft invalidates any vault-conflict choice
            // made against the previous code.
            if draft != state.peer_sync.paste_draft {
                state.peer_sync.vault_conflict = None;
                state.peer_sync.vault_erase_armed = false;
            }
            state.peer_sync.paste_draft = draft;
        }
        PeerSyncMessage::PeerSyncPairRequested => {
            let code = state.peer_sync.paste_draft.trim().to_owned();
            if code.is_empty() {
                state.peer_sync.error =
                    Some("Paste a pairing code starting with ESSA: first.".to_owned());
                show_error_toast(
                    state,
                    "Paste a pairing code starting with ESSA: first.".to_owned(),
                );
                return effects;
            }
            if state.peer_sync.pairing_in_progress {
                return effects;
            }
            state.peer_sync.pairing_in_progress = true;
            state.peer_sync.error = None;
            state.peer_sync.vault_notice = None;
            state.peer_sync.vault_conflict = None;
            state.peer_sync.vault_erase_armed = false;
            effects.push(AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
                code,
            }));
        }
        PeerSyncMessage::PeerSyncPairFinished(result) => {
            state.peer_sync.pairing_in_progress = false;
            match result {
                Ok(outcome) => {
                    let summary = outcome.device;
                    if outcome.vault_adopted {
                        state.peer_sync.vault_notice = Some(
                            "This device had no local user data yet, so it adopted the paired device's vault."
                                .to_owned(),
                        );
                    }
                    let status = domain::peer_sync_status_line(
                        state
                            .peer_sync
                            .paired_devices
                            .iter()
                            .filter(|d| d.device_id != summary.device_id)
                            .count()
                            + 1,
                        state.peer_sync.sealed_event_count,
                    );
                    if let Some(existing) = state
                        .peer_sync
                        .paired_devices
                        .iter_mut()
                        .find(|d| d.device_id == summary.device_id)
                    {
                        *existing = summary;
                    } else {
                        state.peer_sync.paired_devices.push(summary);
                    }
                    state.peer_sync.paste_draft = String::new();
                    state.peer_sync.error = None;
                    state.peer_sync.vault_conflict = None;
                    state.peer_sync.vault_erase_armed = false;
                    state.peer_sync.loaded = true;
                    state.peer_sync.status = status;
                    // Refresh counts/identity from the store.
                    state.peer_sync.loading = true;
                    effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                }
                Err(err) => {
                    show_error_toast(state, format!("Pairing failed: {err}"));
                    state.peer_sync.error = Some(err);
                }
            }
        }
        // -- ADR-0090 vault conflict resolution ----------------------------
        PeerSyncMessage::PeerSyncVaultConflictDetected(conflict) => {
            state.peer_sync.pairing_in_progress = false;
            state.peer_sync.vault_conflict = Some(conflict);
            state.peer_sync.pair_section_expanded = true;
            state.peer_sync.vault_erase_armed = false;
            state.peer_sync.vault_resolving = false;
            state.peer_sync.error = None;
            state.peer_sync.status =
                "This device's vault differs from the paired device's — choose how to resolve."
                    .to_owned();
        }
        PeerSyncMessage::PeerSyncVaultMergeRequested => {
            if state.peer_sync.vault_conflict.is_none() || state.peer_sync.vault_resolving {
                return effects;
            }
            let code = state.peer_sync.paste_draft.trim().to_owned();
            if code.is_empty() {
                state.peer_sync.error =
                    Some("Paste the pairing code again to merge vaults.".to_owned());
                show_error_toast(
                    state,
                    "Paste the pairing code again to merge vaults.".to_owned(),
                );
                return effects;
            }
            state.peer_sync.vault_resolving = true;
            state.peer_sync.error = None;
            state.peer_sync.status = "Merging vaults — re-sealing this device's log…".to_owned();
            effects.push(AppEffect::PeerSync(
                PeerSyncEffect::StoreMergeAndPairFromCode { code },
            ));
        }
        PeerSyncMessage::PeerSyncVaultEraseRequested => {
            if state.peer_sync.vault_conflict.is_none() || state.peer_sync.vault_resolving {
                return effects;
            }
            // Two-step arm: the first click only raises the warning.
            if !state.peer_sync.vault_erase_armed {
                state.peer_sync.vault_erase_armed = true;
                return effects;
            }
            let code = state.peer_sync.paste_draft.trim().to_owned();
            if code.is_empty() {
                state.peer_sync.error =
                    Some("Paste the pairing code again to erase and pair.".to_owned());
                show_error_toast(
                    state,
                    "Paste the pairing code again to erase and pair.".to_owned(),
                );
                state.peer_sync.vault_erase_armed = false;
                return effects;
            }
            state.peer_sync.vault_resolving = true;
            state.peer_sync.error = None;
            state.peer_sync.status = "Erasing this desktop and pairing…".to_owned();
            effects.push(AppEffect::PeerSync(
                PeerSyncEffect::StoreEraseAndPairFromCode { code },
            ));
        }
        PeerSyncMessage::PeerSyncVaultConflictCancelled => {
            if state.peer_sync.vault_resolving {
                return effects;
            }
            state.peer_sync.vault_conflict = None;
            state.peer_sync.vault_erase_armed = false;
            state.peer_sync.status = domain::peer_sync_status_line(
                state.peer_sync.paired_devices.len(),
                state.peer_sync.sealed_event_count,
            );
        }
        PeerSyncMessage::PeerSyncVaultResolveFinished(result) => {
            state.peer_sync.vault_resolving = false;
            match result {
                Ok(outcome) => {
                    let summary = outcome.device;
                    state.peer_sync.vault_notice = Some(if outcome.erased {
                        "This desktop's local workspace was erased and the paired device's vault was adopted."
                            .to_owned()
                    } else {
                        "This desktop's sync log was re-sealed under the paired device's vault — all local records were kept."
                            .to_owned()
                    });
                    let status = domain::peer_sync_status_line(
                        state
                            .peer_sync
                            .paired_devices
                            .iter()
                            .filter(|d| d.device_id != summary.device_id)
                            .count()
                            + 1,
                        state.peer_sync.sealed_event_count,
                    );
                    if let Some(existing) = state
                        .peer_sync
                        .paired_devices
                        .iter_mut()
                        .find(|d| d.device_id == summary.device_id)
                    {
                        *existing = summary;
                    } else {
                        state.peer_sync.paired_devices.push(summary);
                    }
                    state.peer_sync.paste_draft = String::new();
                    state.peer_sync.error = None;
                    state.peer_sync.vault_conflict = None;
                    state.peer_sync.vault_erase_armed = false;
                    state.peer_sync.loaded = true;
                    state.peer_sync.status = status;
                    // Erase emptied the workspace and merge swapped the
                    // vault identity: reload both from the store.
                    state.peer_sync.loading = true;
                    effects.push(AppEffect::StoreReloadWorkspace);
                    effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                }
                Err(err) => {
                    // The conflict stays up (merge aborts untouched);
                    // a failed erase must be re-armed before retrying.
                    show_error_toast(state, format!("Vault resolution failed: {err}"));
                    state.peer_sync.vault_erase_armed = false;
                    state.peer_sync.error = Some(err);
                }
            }
        }
        PeerSyncMessage::PeerSyncUnpairRequested(device_id) => {
            if state.peer_sync.unpairing_device_id.is_some() {
                return effects;
            }
            state.peer_sync.pending_unpair_device_id = Some(device_id);
            state.peer_sync.error = None;
            debug!("peer-sync unpair confirmation requested");
        }
        PeerSyncMessage::PeerSyncUnpairConfirmed(device_id) => {
            if state.peer_sync.pending_unpair_device_id.as_deref() != Some(device_id.as_str()) {
                return effects;
            }
            state.peer_sync.pending_unpair_device_id = None;
            if state.peer_sync.unpairing_device_id.is_some() {
                return effects;
            }
            state.peer_sync.unpairing_device_id = Some(device_id.clone());
            state.peer_sync.error = None;
            effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreUnpairDevice {
                device_id,
            }));
        }
        PeerSyncMessage::PeerSyncUnpairCancelled => {
            state.peer_sync.pending_unpair_device_id = None;
        }
        PeerSyncMessage::PeerSyncUnpairFinished(result) => match result {
            Ok(device_id) => {
                state
                    .peer_sync
                    .paired_devices
                    .retain(|d| d.device_id != device_id);
                state.peer_sync.pending_unpair_device_id = None;
                state.peer_sync.unpairing_device_id = None;
                state.peer_sync.error = None;
                state.peer_sync.status = domain::peer_sync_status_line(
                    state.peer_sync.paired_devices.len(),
                    state.peer_sync.sealed_event_count,
                );
                state.peer_sync.loading = true;
                effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
            }
            Err(err) => {
                show_error_toast(state, format!("Unpair failed: {err}"));
                state.peer_sync.unpairing_device_id = None;
                state.peer_sync.pending_unpair_device_id = None;
                state.peer_sync.error = Some(err);
            }
        },
        PeerSyncMessage::PeerSyncSyncNowRequested => {
            if state.peer_sync.syncing {
                return effects;
            }
            state.peer_sync.syncing = true;
            state.peer_sync.error = None;
            state.peer_sync.status = "Syncing with paired devices…".to_owned();
            effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreSyncPeersNow));
        }
        PeerSyncMessage::PeerSyncSyncFinished(result) => {
            state.peer_sync.syncing = false;
            match result {
                Ok(outcome) => {
                    state.peer_sync.error = None;
                    state.peer_sync.status = outcome.summary.clone();
                    state.peer_sync.last_sync = Some(PeerSyncLastSync {
                        summary: outcome.summary.clone(),
                        applied: outcome.applied,
                        sent: outcome.events_sent,
                        blobs_sent: outcome.blobs_sent,
                        blobs_received: outcome.blobs_received,
                        at: outcome.at.clone(),
                    });
                    if outcome.workspace_changed {
                        // Inbound events/blobs landed: reload the workspace
                        // so captures reflect peer writes, then refresh the
                        // peer panel counts.
                        effects.push(AppEffect::StoreReloadWorkspace);
                        effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                    }
                }
                Err(err) => {
                    // Sync failures are pinned error toasts (visible on any
                    // tab) on top of the panel-local error copy. Silent
                    // auto-sync failures never reach this arm.
                    show_error_toast(state, format!("Sync failed: {err}"));
                    state.peer_sync.error = Some(err);
                }
            }
        }
        PeerSyncMessage::PeerSyncListenToggleRequested => {
            if state.peer_sync.lan_listen_pending {
                return effects;
            }
            state.peer_sync.lan_listen_pending = true;
            let on = !state.peer_sync.lan_listening;
            // Toggling OFF pauses auto-listen until toggled back on.
            state.peer_sync.lan_paused_by_user = !on;
            effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
                on,
            }));
        }
        PeerSyncMessage::PeerSyncListenFinished(result) => {
            state.peer_sync.lan_listen_pending = false;
            match result {
                Ok(on) => {
                    state.peer_sync.lan_listening = on;
                    state.peer_sync.error = None;
                    state.peer_sync.status = if on {
                        "Listening on LAN for a peer — toggle off to stop.".to_owned()
                    } else {
                        domain::peer_sync_status_line(
                            state.peer_sync.paired_devices.len(),
                            state.peer_sync.sealed_event_count,
                        )
                    };
                }
                Err(err) => {
                    show_error_toast(state, format!("Listening failed: {err}"));
                    state.peer_sync.error = Some(err);
                }
            }
        }
        PeerSyncMessage::PeerSyncListenSessionFinished(result) => {
            // The listener stays up across sessions (auto-listen): a
            // finished session never flips `lan_listening` off — only
            // the user's toggle (or app exit) stops it.
            state.peer_sync.lan_listen_pending = false;
            match result {
                Ok(outcome) => {
                    state.peer_sync.error = None;
                    state.peer_sync.status = outcome.summary.clone();
                    state.peer_sync.last_sync = Some(PeerSyncLastSync {
                        summary: outcome.summary.clone(),
                        applied: outcome.applied,
                        sent: outcome.events_sent,
                        blobs_sent: outcome.blobs_sent,
                        blobs_received: outcome.blobs_received,
                        at: outcome.at.clone(),
                    });
                    if outcome.workspace_changed {
                        effects.push(AppEffect::StoreReloadWorkspace);
                        effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                    }
                }
                Err(err) => {
                    show_error_toast(state, format!("Sync session failed: {err}"));
                    state.peer_sync.error = Some(err);
                }
            }
        }
        PeerSyncMessage::PeerSyncPairRequestReceived(request) => {
            // Vault-authenticated by the transport before this point;
            // a second concurrent request never displaces the first.
            if state.peer_sync.pending_pair_request.is_none() {
                state.peer_sync.pending_pair_request = Some(request);
                state.peer_sync.error = None;
            }
        }
        PeerSyncMessage::PeerSyncPairRequestRespond { accepted } => {
            if state.peer_sync.pending_pair_request.take().is_none() {
                return effects;
            }
            state.peer_sync.status = if accepted {
                "Pairing accepted — waiting for the device to sync…".to_owned()
            } else {
                domain::peer_sync_status_line(
                    state.peer_sync.paired_devices.len(),
                    state.peer_sync.sealed_event_count,
                )
            };
            effects.push(AppEffect::PeerSync(
                PeerSyncEffect::StoreRespondPairRequest { accepted },
            ));
        }
        PeerSyncMessage::PeerSyncPairRequestAccepted(device) => {
            let device_id = device.device_id.clone();
            if let Some(existing) = state
                .peer_sync
                .paired_devices
                .iter_mut()
                .find(|row| row.device_id == device_id)
            {
                *existing = device;
            } else {
                state.peer_sync.paired_devices.push(device);
            }
            if state
                .peer_sync
                .pending_pair_request
                .as_ref()
                .is_some_and(|pending| pending.device_id == device_id)
            {
                state.peer_sync.pending_pair_request = None;
            }
            state.peer_sync.loaded = true;
            state.peer_sync.error = None;
            state.peer_sync.status = domain::peer_sync_status_line(
                state.peer_sync.paired_devices.len(),
                state.peer_sync.sealed_event_count,
            );
            // Authoritative counts/identity refresh from the store.
            state.peer_sync.loading = true;
            effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
        }
        PeerSyncMessage::PeerSyncPairRequestCleared(device_id) => {
            if state
                .peer_sync
                .pending_pair_request
                .as_ref()
                .is_some_and(|pending| pending.device_id == device_id)
            {
                state.peer_sync.pending_pair_request = None;
            }
        }
        PeerSyncMessage::PeerSyncSyncImagesToggled(on) => {
            state.peer_sync.sync_images = on;
            effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreSaveSyncPrefs {
                sync_images: on,
                sync_audio: state.peer_sync.sync_audio,
                allow_relay: state.peer_sync.allow_relay,
            }));
        }
        PeerSyncMessage::PeerSyncSyncAudioToggled(on) => {
            state.peer_sync.sync_audio = on;
            effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreSaveSyncPrefs {
                sync_images: state.peer_sync.sync_images,
                sync_audio: on,
                allow_relay: state.peer_sync.allow_relay,
            }));
        }
        PeerSyncMessage::PeerSyncAllowRelayToggled(on) => {
            let changed = state.peer_sync.allow_relay != on;
            state.peer_sync.allow_relay = on;
            effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreSaveSyncPrefs {
                sync_images: state.peer_sync.sync_images,
                sync_audio: state.peer_sync.sync_audio,
                allow_relay: on,
            }));
            // The relay preset is bound at endpoint-bind time, so a live
            // listener must restart to pick the new `Minimal`/`N0`
            // endpoint up. Store effects chain in emission order: save,
            // then stop, then start (the `Ok(true)` reply re-arms the
            // shell's LAN await). A pending (not yet listening) start
            // binds after this save in the same chain order only when
            // it was already queued ahead — restart only when live.
            if changed && state.peer_sync.lan_listening {
                state.peer_sync.lan_listen_pending = true;
                effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
                    on: false,
                }));
                effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
                    on: true,
                }));
            }
        }
        PeerSyncMessage::PeerSyncSyncPrefsSaved(result) => match result {
            Ok((sync_images, sync_audio, allow_relay)) => {
                state.peer_sync.sync_images = sync_images;
                state.peer_sync.sync_audio = sync_audio;
                state.peer_sync.allow_relay = allow_relay;
            }
            Err(err) => {
                show_error_toast(state, format!("Sync settings could not be saved: {err}"));
                state.peer_sync.error = Some(err);
                // Reload to the persisted truth (optimistic flips revert).
                state.peer_sync.loading = true;
                effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
            }
        },
        PeerSyncMessage::PeerSyncAutoSyncFinished(result) => {
            // Silent debounced auto-sync: success records last_sync and
            // reloads on inbound change; failure (phone offline) never
            // raises an error banner or touches the visible status.
            if let Ok(outcome) = result {
                state.peer_sync.last_sync = Some(PeerSyncLastSync {
                    summary: outcome.summary.clone(),
                    applied: outcome.applied,
                    sent: outcome.events_sent,
                    blobs_sent: outcome.blobs_sent,
                    blobs_received: outcome.blobs_received,
                    at: outcome.at.clone(),
                });
                if outcome.workspace_changed {
                    effects.push(AppEffect::StoreReloadWorkspace);
                    effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                }
            }
        }
        PeerSyncMessage::PeerSyncDismissError => {
            state.peer_sync.error = None;
        }
        PeerSyncMessage::PeerSyncApplyLanFirewallRequested => {
            if state.peer_sync.lan_firewall_applying {
                return effects;
            }
            let probe = &state.peer_sync.lan_firewall;
            if !probe.can_apply() {
                let reason = if !probe.kind.is_supported() {
                    "No supported Linux firewall (UFW or firewalld) was detected on this system."
                } else if probe.lan_cidr.is_none() {
                    "No private LAN subnet was detected, so there is no firewall rule to apply."
                } else {
                    "The firewall command preview is not available yet."
                };
                state.peer_sync.error = Some(reason.to_owned());
                show_error_toast(state, reason.to_owned());
                state.peer_sync.lan_firewall_feedback = None;
                return effects;
            }
            let Some(lan_cidr) = probe.lan_cidr.clone() else {
                return effects;
            };
            let kind = probe.kind;
            state.peer_sync.lan_firewall_applying = true;
            state.peer_sync.lan_firewall_copied = false;
            state.peer_sync.lan_firewall_feedback = None;
            state.peer_sync.error = None;
            state.peer_sync.status =
                "Applying the LAN firewall rule — approve the system prompt…".to_owned();
            effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreApplyLanFirewall {
                kind,
                lan_cidr,
            }));
        }
        PeerSyncMessage::PeerSyncApplyLanFirewallFinished(result) => {
            state.peer_sync.lan_firewall_applying = false;
            match result {
                Ok(summary) => {
                    state.peer_sync.error = None;
                    state.peer_sync.lan_firewall_feedback = Some(summary.clone());
                    state.peer_sync.status = summary;
                }
                Err(err) => {
                    show_error_toast(state, format!("LAN firewall failed: {err}"));
                    state.peer_sync.lan_firewall_feedback = None;
                    state.peer_sync.error = Some(err);
                }
            }
        }
        PeerSyncMessage::PeerSyncCopyLanFirewallCommandRequested => {
            match &state.peer_sync.lan_firewall.command_preview {
                Some(preview) if !preview.trim().is_empty() => {
                    // The clipboard write itself runs in the UI shell
                    // (`crate::ui::update_app` intercepts this message).
                    state.peer_sync.lan_firewall_copied = true;
                    state.peer_sync.lan_firewall_feedback = Some(
                        "Firewall command copied — paste it into a terminal to apply the rule manually."
                            .to_owned(),
                    );
                    state.peer_sync.error = None;
                }
                _ => {
                    state.peer_sync.lan_firewall_copied = false;
                    state.peer_sync.error =
                        Some("No firewall command preview is available to copy yet.".to_owned());
                    show_error_toast(
                        state,
                        "No firewall command preview is available to copy yet.".to_owned(),
                    );
                }
            }
        }
        // -- ADR-0110 (mobile) vault-key recovery & rotation -----------------
        PeerSyncMessage::PeerSyncRecoveryExportPickRequested => {
            if state.peer_sync.recovery_export_in_progress {
                return effects;
            }
            state.peer_sync.recovery_notice = None;
            effects.push(AppEffect::PeerSync(PeerSyncEffect::PickRecoverySaveFile));
        }
        PeerSyncMessage::PeerSyncRecoverySaveFilePicked(result) => match result {
            Ok(path) => {
                state.peer_sync.recovery_export_path = path;
                state.peer_sync.error = None;
            }
            Err(err) => {
                show_error_toast(state, format!("Could not choose the save file: {err}"));
                state.peer_sync.recovery_export_path = None;
                state.peer_sync.error = Some(err);
            }
        },
        PeerSyncMessage::PeerSyncRecoveryPassphraseChanged(passphrase) => {
            state.peer_sync.recovery_passphrase = passphrase;
        }
        PeerSyncMessage::PeerSyncRecoveryConfirmChanged(confirm) => {
            state.peer_sync.recovery_confirm = confirm;
        }
        PeerSyncMessage::PeerSyncRecoveryExportRequested => {
            if state.peer_sync.recovery_export_in_progress {
                return effects;
            }
            let Some(path) = state.peer_sync.recovery_export_path.clone() else {
                let msg = "Choose where to save the .essencia-key file first.".to_owned();
                state.peer_sync.error = Some(msg.clone());
                show_error_toast(state, msg);
                return effects;
            };
            let passphrase = state.peer_sync.recovery_passphrase.clone();
            // ADR-0110 invariant 2: the same floor mobile enforces at seal
            // time — shared estimator, shared constants, honest copy.
            if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
                let msg = format!("Passphrase needs at least {MIN_PASSPHRASE_CHARS} characters.");
                state.peer_sync.error = Some(msg.clone());
                show_error_toast(state, msg);
                return effects;
            }
            let bits = estimate_passphrase_entropy_bits(&passphrase);
            if bits < MIN_ENTROPY_BITS {
                let msg = format!(
                    "Passphrase estimates {bits} bits — the export floor is {MIN_ENTROPY_BITS} bits."
                );
                state.peer_sync.error = Some(msg.clone());
                show_error_toast(state, msg);
                return effects;
            }
            if state.peer_sync.recovery_confirm != passphrase {
                let msg = "Passphrases do not match.".to_owned();
                state.peer_sync.error = Some(msg.clone());
                show_error_toast(state, msg);
                return effects;
            }
            state.peer_sync.recovery_export_in_progress = true;
            state.peer_sync.error = None;
            state.peer_sync.recovery_notice = None;
            state.peer_sync.status = "Sealing the recovery key…".to_owned();
            effects.push(AppEffect::PeerSync(
                PeerSyncEffect::StoreExportRecoveryKey { passphrase, path },
            ));
        }
        PeerSyncMessage::PeerSyncRecoveryExported(result) => {
            state.peer_sync.recovery_export_in_progress = false;
            // The passphrase never outlives its one use (invariant 2).
            state.peer_sync.recovery_passphrase = String::new();
            state.peer_sync.recovery_confirm = String::new();
            match result {
                Ok(summary) => {
                    state.peer_sync.recovery_export_path = None;
                    state.peer_sync.recovery_notice = Some(summary);
                    state.peer_sync.error = None;
                    state.peer_sync.status =
                        "Recovery key exported — store the file offline.".to_owned();
                }
                Err(err) => {
                    show_error_toast(state, format!("Recovery key export failed: {err}"));
                    state.peer_sync.error = Some(err);
                }
            }
        }
        PeerSyncMessage::PeerSyncRecoveryRestorePickRequested => {
            if state.peer_sync.recovery_restore_in_progress
                || state.peer_sync.recovery_choice_in_progress
            {
                return effects;
            }
            state.peer_sync.recovery_notice = None;
            effects.push(AppEffect::PeerSync(PeerSyncEffect::PickRecoveryKeyFile));
        }
        PeerSyncMessage::PeerSyncRecoveryFilePicked(result) => match result {
            Ok(path) => {
                state.peer_sync.recovery_restore_path = path;
                state.peer_sync.recovery_restore_choice = None;
                state.peer_sync.recovery_choice_armed = false;
                state.peer_sync.error = None;
            }
            Err(err) => {
                show_error_toast(state, format!("Could not choose the recovery file: {err}"));
                state.peer_sync.recovery_restore_path = None;
                state.peer_sync.error = Some(err);
            }
        },
        PeerSyncMessage::PeerSyncRecoveryRestoreRequested => {
            if state.peer_sync.recovery_restore_in_progress {
                return effects;
            }
            let Some(path) = state.peer_sync.recovery_restore_path.clone() else {
                let msg = "Choose the .essencia-key file to restore first.".to_owned();
                state.peer_sync.error = Some(msg.clone());
                show_error_toast(state, msg);
                return effects;
            };
            if state.peer_sync.recovery_passphrase.is_empty() {
                let msg = "Enter the recovery passphrase first.".to_owned();
                state.peer_sync.error = Some(msg.clone());
                show_error_toast(state, msg);
                return effects;
            }
            let passphrase = state.peer_sync.recovery_passphrase.clone();
            state.peer_sync.recovery_restore_in_progress = true;
            state.peer_sync.error = None;
            state.peer_sync.recovery_notice = None;
            state.peer_sync.status = "Opening the recovery file…".to_owned();
            effects.push(AppEffect::PeerSync(
                PeerSyncEffect::StoreRestoreRecoveryKey { path, passphrase },
            ));
        }
        PeerSyncMessage::PeerSyncRecoveryRestoreFinished(result) => {
            state.peer_sync.recovery_restore_in_progress = false;
            state.peer_sync.recovery_choice_in_progress = false;
            match result {
                Ok(outcome) => match *outcome {
                    PeerSyncRestoreOutcomeData::Adopted {
                        source_device,
                        created_at,
                    } => {
                        // Pristine workspace: adopted directly; the pairing
                        // code now carries the restored key (reload panel).
                        state.peer_sync.recovery_passphrase = String::new();
                        state.peer_sync.recovery_confirm = String::new();
                        state.peer_sync.recovery_restore_path = None;
                        state.peer_sync.recovery_notice = Some(format!(
                            "Restored the vault key exported by {source_device} on {created_at} — re-pair devices to sync."
                        ));
                        state.peer_sync.error = None;
                        state.peer_sync.loading = true;
                        effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                    }
                    PeerSyncRestoreOutcomeData::NeedsChoice {
                        source_device,
                        created_at,
                        sealed_events,
                    } => {
                        // Invariant 5: nothing is overwritten until the user
                        // chooses merge (re-seal) or erase (wipe & adopt).
                        state.peer_sync.recovery_restore_choice = Some(PeerSyncRestoreChoice {
                            source_device,
                            created_at,
                            sealed_events,
                        });
                        state.peer_sync.recovery_choice_armed = false;
                        state.peer_sync.status =
                            "This desktop holds local data — choose how the restored key applies."
                                .to_owned();
                    }
                    PeerSyncRestoreOutcomeData::Merged { resealed } => {
                        state.peer_sync.recovery_passphrase = String::new();
                        state.peer_sync.recovery_confirm = String::new();
                        state.peer_sync.recovery_restore_path = None;
                        state.peer_sync.recovery_restore_choice = None;
                        state.peer_sync.recovery_choice_armed = false;
                        state.peer_sync.recovery_notice = Some(format!(
                            "Re-sealed {resealed} sealed events under the restored key — all local records were kept."
                        ));
                        state.peer_sync.error = None;
                        state.peer_sync.loading = true;
                        effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                    }
                    PeerSyncRestoreOutcomeData::Erased => {
                        state.peer_sync.recovery_passphrase = String::new();
                        state.peer_sync.recovery_confirm = String::new();
                        state.peer_sync.recovery_restore_path = None;
                        state.peer_sync.recovery_restore_choice = None;
                        state.peer_sync.recovery_choice_armed = false;
                        state.peer_sync.recovery_notice = Some(
                            "Erased this desktop's workspace and adopted the restored key — re-pair devices to sync."
                                .to_owned(),
                        );
                        state.peer_sync.error = None;
                        state.peer_sync.loading = true;
                        effects.push(AppEffect::StoreReloadWorkspace);
                        effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                    }
                },
                Err(err) => {
                    // One honest text covers wrong passphrase and corrupt file
                    // (no oracle). The choice stays up to retry; a failed
                    // erase must be re-armed before retrying.
                    show_error_toast(state, format!("Recovery key restore failed: {err}"));
                    state.peer_sync.recovery_choice_armed = false;
                    state.peer_sync.error = Some(err);
                }
            }
        }
        PeerSyncMessage::PeerSyncRecoveryMergeRequested => {
            if state.peer_sync.recovery_restore_choice.is_none()
                || state.peer_sync.recovery_choice_in_progress
            {
                return effects;
            }
            let Some(path) = state.peer_sync.recovery_restore_path.clone() else {
                let msg = "The recovery file path was lost — pick the file again.".to_owned();
                state.peer_sync.error = Some(msg.clone());
                show_error_toast(state, msg);
                return effects;
            };
            let passphrase = state.peer_sync.recovery_passphrase.clone();
            state.peer_sync.recovery_choice_in_progress = true;
            state.peer_sync.error = None;
            state.peer_sync.status = "Re-sealing this log under the restored key…".to_owned();
            effects.push(AppEffect::PeerSync(
                PeerSyncEffect::StoreRestoreRecoveryChoice {
                    path,
                    passphrase,
                    erase: false,
                },
            ));
        }
        PeerSyncMessage::PeerSyncRecoveryEraseRequested => {
            if state.peer_sync.recovery_restore_choice.is_none()
                || state.peer_sync.recovery_choice_in_progress
            {
                return effects;
            }
            // Two-step arm: the first click only raises the warning.
            if !state.peer_sync.recovery_choice_armed {
                state.peer_sync.recovery_choice_armed = true;
                return effects;
            }
            let Some(path) = state.peer_sync.recovery_restore_path.clone() else {
                let msg = "The recovery file path was lost — pick the file again.".to_owned();
                state.peer_sync.error = Some(msg.clone());
                show_error_toast(state, msg);
                state.peer_sync.recovery_choice_armed = false;
                return effects;
            };
            let passphrase = state.peer_sync.recovery_passphrase.clone();
            state.peer_sync.recovery_choice_in_progress = true;
            state.peer_sync.recovery_choice_armed = false;
            state.peer_sync.error = None;
            state.peer_sync.status =
                "Erasing this desktop and adopting the restored key…".to_owned();
            effects.push(AppEffect::PeerSync(
                PeerSyncEffect::StoreRestoreRecoveryChoice {
                    path,
                    passphrase,
                    erase: true,
                },
            ));
        }
        PeerSyncMessage::PeerSyncRecoveryChoiceCancelled => {
            if state.peer_sync.recovery_choice_in_progress {
                return effects;
            }
            state.peer_sync.recovery_restore_choice = None;
            state.peer_sync.recovery_choice_armed = false;
            state.peer_sync.recovery_passphrase = String::new();
            state.peer_sync.recovery_confirm = String::new();
            state.peer_sync.recovery_restore_path = None;
            state.peer_sync.status = domain::peer_sync_status_line(
                state.peer_sync.paired_devices.len(),
                state.peer_sync.sealed_event_count,
            );
        }
        PeerSyncMessage::PeerSyncRecoveryRotateRequested => {
            if state.peer_sync.recovery_rotate_in_progress {
                return effects;
            }
            // Two-step arm with the honest caveat (invariant 3): the first
            // click only raises the warning, the second click executes.
            if !state.peer_sync.recovery_rotate_armed {
                state.peer_sync.recovery_rotate_armed = true;
                state.peer_sync.error = None;
                return effects;
            }
            state.peer_sync.recovery_rotate_armed = false;
            state.peer_sync.recovery_rotate_in_progress = true;
            state.peer_sync.error = None;
            state.peer_sync.recovery_notice = None;
            state.peer_sync.status = "Rotating the vault key…".to_owned();
            effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreRotateVaultKey));
        }
        PeerSyncMessage::PeerSyncRecoveryRotateCancelled => {
            if state.peer_sync.recovery_rotate_in_progress {
                return effects;
            }
            state.peer_sync.recovery_rotate_armed = false;
            state.peer_sync.error = None;
        }
        PeerSyncMessage::PeerSyncRecoveryRotated(result) => {
            state.peer_sync.recovery_rotate_in_progress = false;
            match result {
                Ok(resealed) => {
                    // Peers pair under the old key: the list is cleared and
                    // the panel reloads with the new pairing code.
                    state.peer_sync.paired_devices.clear();
                    state.peer_sync.pending_unpair_device_id = None;
                    state.peer_sync.unpairing_device_id = None;
                    state.peer_sync.recovery_notice = Some(format!(
                        "Rotated the vault key — re-sealed {resealed} sealed events under the new key. Paired devices were cleared: re-pair, then export a fresh recovery key."
                    ));
                    state.peer_sync.error = None;
                    state.peer_sync.loading = true;
                    effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                }
                Err(err) => {
                    show_error_toast(state, format!("Key rotation failed: {err}"));
                    state.peer_sync.error = Some(err);
                }
            }
        }
        PeerSyncMessage::PeerSyncRecoveryDismissNotice => {
            state.peer_sync.recovery_notice = None;
        }
        PeerSyncMessage::ToggleSection(section) => match section {
            PeerSyncSection::PairDevice => {
                state.peer_sync.pair_section_expanded = !state.peer_sync.pair_section_expanded;
            }
            PeerSyncSection::Details => {
                state.peer_sync.details_expanded = !state.peer_sync.details_expanded;
            }
        },
    }
    effects
}
