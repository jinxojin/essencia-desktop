//! Settings destination (Task 4D; split out of `secondary` in Task 4I-2):
//! card-based tabs mirroring Mobile's `Settings*Page.kt` rhythm — sentence-case
//! card titles (`card_title`/`card_description`), `divider_subtle` groupings,
//! and one subject per `surface_panel` card — while preserving every
//! Desktop-specific control: theme pills, Extra dark (OLED), Reduce motion,
//! Clipboard auto-detect, Task due reminders, hotkey/Global shortcut rebinds,
//! SQLite storage with backup/export/import and workspace reset, Peer Sync
//! pairing/LAN/UFW helpers, Essential MCP integration, and About licenses.
//! Load-state preview controls are showcase-only (examples/design_showcase.rs),
//! never rendered here. Styling is delegated to Layer 2 primitives and
//! `styles::*` — no inline style closures. The Extra dark (OLED) and Reduce
//! motion switches are spring-animated pills driven by
//! `MotionState::extra_dark_toggle` / `reduced_motion_toggle`; theme is a
//! Light/Dark pill selector that dispatches `ToggleTheme`.

use crate::app::{AppMessage, AppState, PeerSyncMessage};
use crate::ui::components::controls::{
    ButtonVariant, InputExtras, action_button, labeled_input_advanced, toggle_switch,
};
use crate::ui::components::feedback::{
    ai_processing_badge, compact_copy_button, confirmation_banner, copyable_error_banner,
};
use crate::ui::components::surfaces::{divider_subtle, surface_panel};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use crate::ui::views::{meta_pair, section_label};
use iced::widget::{Column, Row, column, container, svg, svg::Handle as SvgHandle, text};
use iced::{Alignment, Element, Length};

use super::{busy_line, card_description, card_title};

/// Settings → Peer Sync drill-down (Phase B4a / D11), mirrored onto Mobile's
/// `SettingsSyncPage.kt` card rhythm: a "This device" card (device id and
/// fingerprint, the copyable `ESSA1:...` pairing code and QR, paste-to-pair,
/// the Desktop LAN listen, and the Linux UFW helper), a "Paired devices" card
/// (clean list, Sync now, Unpair), and a "Media sync" card carrying Mobile's
/// exact switch copy. Status and errors render from `state.peer_sync` only —
/// visually and functionally separate from the Essential MCP connection panel.
pub(super) fn peer_sync_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let peer = &state.peer_sync;

    // Card 1 — This device: identity, pairing, LAN listen, firewall.
    let mut body: Vec<Element<'a, AppMessage>> = vec![
        card_title(mode, "This device"),
        card_description(
            mode,
            "Device-to-device sync for this workspace, separate from Essential MCP. Pairing codes carry this workspace's vault key — share them only with devices you trust.",
        ),
    ];

    if let Some(err) = &peer.error {
        body.push(copyable_error_banner(
            mode,
            err,
            AppMessage::CopyToClipboard(err.clone()),
        ));
        body.push(
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Dismiss error",
                Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError)),
            )
            .into(),
        );
    }

    if peer.loading {
        body.push(ai_processing_badge(mode, "LOADING"));
    }

    body.push(
        meta_pair(
            mode,
            "DEVICE ID".to_owned(),
            if peer.device_id.is_empty() {
                "not loaded yet".to_owned()
            } else {
                peer.device_id.clone()
            },
        )
        .into(),
    );
    body.push(
        meta_pair(
            mode,
            "FINGERPRINT".to_owned(),
            if peer.fingerprint.is_empty() {
                "not loaded yet".to_owned()
            } else {
                peer.fingerprint.clone()
            },
        )
        .into(),
    );
    body.push(
        meta_pair(
            mode,
            "SEALED EVENTS".to_owned(),
            peer.sealed_event_count.to_string(),
        )
        .into(),
    );
    body.push(
        meta_pair(
            mode,
            "NODE ID".to_owned(),
            peer.node_id
                .clone()
                .unwrap_or_else(|| "not loaded yet".to_owned()),
        )
        .into(),
    );

    if let Some(notice) = &peer.vault_notice {
        body.push(
            text(notice.clone())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }

    body.push(divider_subtle(mode).into());
    if peer.pairing_code.is_empty() {
        body.push(
            text("Pairing code loads with this device's sync identity.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        );
    } else {
        let code_text: Element<'a, AppMessage> = text(peer.pairing_code.clone())
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into();
        if peer.pairing_qr_svg.is_empty() {
            body.push(code_text);
        } else {
            // Scannable QR beside the copyable code: the SVG carries its
            // own dark-on-light modules (services-rendered), so no tint
            // style is applied — a color filter would break scanning.
            // 200px keeps the compact v2 code (~75 modules across)
            // at >=2.5px/module for phone cameras (ADR-0091).
            const QR_SIZE: f32 = 200.0;
            body.push(
                Row::with_children(vec![
                    svg(SvgHandle::from_memory(peer.pairing_qr_svg.clone()))
                        .width(Length::Fixed(QR_SIZE))
                        .height(Length::Fixed(QR_SIZE))
                        .into(),
                    Column::with_children(vec![
                        code_text,
                        text("Scan with the other device's camera to pair instantly.")
                            .font(UI_FONT)
                            .size(typography::SMALL)
                            .color(parse_hex(tokens.text_secondary))
                            .width(Length::Fill)
                            .into(),
                    ])
                    .spacing(spacing::XS)
                    .width(Length::Fill)
                    .into(),
                ])
                .align_y(Alignment::Start)
                .spacing(spacing::MD)
                .into(),
            );
        }
    }
    body.push(
        action_button(
            mode,
            ButtonVariant::Secondary,
            "Copy pairing code",
            if peer.pairing_code.is_empty() {
                None
            } else {
                Some(AppMessage::PeerSync(
                    PeerSyncMessage::PeerSyncCopyCodeRequested,
                ))
            },
        )
        .into(),
    );
    if peer.pairing_code_copied {
        body.push(
            text("Pairing code copied — compare fingerprints on both devices before trusting the pair.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }

    body.push(divider_subtle(mode).into());
    body.push(
        container(labeled_input_advanced(
            mode,
            "PAIRING CODE",
            "ESSA2:...",
            &peer.paste_draft,
            |draft| AppMessage::PeerSync(PeerSyncMessage::PeerSyncPasteDraftChanged(draft)),
            InputExtras {
                hint: None,
                mono: true,
                id: None,
                on_submit: Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequested)),
            },
        ))
        .width(Length::Fill)
        .into(),
    );
    // The single Execute fill on this screen: pairing is the forward
    // action — unless a vault conflict is open, where "Merge & pair"
    // below takes the Execute fill and this button steps back.
    let conflict_open = peer.vault_conflict.is_some();
    body.push(
        action_button(
            mode,
            if conflict_open {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Execute
            },
            if peer.pairing_in_progress {
                "Pairing…"
            } else {
                "Pair device"
            },
            if peer.pairing_in_progress
                || peer.vault_resolving
                || conflict_open
                || peer.paste_draft.trim().is_empty()
            {
                None
            } else {
                Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequested))
            },
        )
        .into(),
    );

    // ADR-0090 vault conflict: both sides hold data under different
    // vault keys. Merge re-seals this desktop's log under the peer
    // vault (records kept); Erase wipes this desktop first. Erase is
    // two-step: the first click arms a warning, the second confirms.
    if let Some(conflict) = &peer.vault_conflict {
        body.push(divider_subtle(mode).into());
        body.push(section_label(mode, "VAULT CONFLICT"));
        body.push(
            text(format!(
                "{} ({}) uses a different vault key, and this desktop already holds local data — the two vaults cannot pair directly.",
                conflict.label, conflict.device_id
            ))
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill)
            .into(),
        );
        body.push(
            meta_pair(
                mode,
                "PEER FINGERPRINT".to_owned(),
                conflict.fingerprint.clone(),
            )
            .into(),
        );
        body.push(
            text("Merge & pair re-seals this desktop's sync log under the other device's vault and keeps every local record here. Erase desktop & pair permanently deletes this desktop's local workspace first, then pairs under the other device's vault.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
        if peer.vault_erase_armed {
            body.push(
                text("Erase armed: this desktop's local captures, tasks, collections, and sync log will be permanently deleted. Press the erase button again to confirm, or Cancel to keep everything.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill)
                    .into(),
            );
        }
        body.push(
            action_button(
                mode,
                ButtonVariant::Execute,
                if peer.vault_resolving {
                    "Merging…"
                } else {
                    "Merge & pair"
                },
                if peer.vault_resolving {
                    None
                } else {
                    Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncVaultMergeRequested,
                    ))
                },
            )
            .into(),
        );
        body.push(
            action_button(
                mode,
                ButtonVariant::Destructive,
                if peer.vault_erase_armed {
                    "Erase desktop & pair — confirm erase"
                } else {
                    "Erase desktop & pair"
                },
                if peer.vault_resolving {
                    None
                } else {
                    Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncVaultEraseRequested,
                    ))
                },
            )
            .into(),
        );
        body.push(
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Cancel",
                if peer.vault_resolving {
                    None
                } else {
                    Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncVaultConflictCancelled,
                    ))
                },
            )
            .into(),
        );
    }

    // LAN listen (Desktop-specific): auto-start while paired, user-pausable.
    body.push(divider_subtle(mode).into());
    body.push(
        toggle_switch(mode, "Listen on LAN", peer.lan_listening, |_on| {
            AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenToggleRequested)
        })
        .into(),
    );
    body.push(
        text("With a paired device, Desktop listens on LAN automatically while open and quietly syncs a few seconds after you make changes; toggling off pauses automatic listening.")
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill)
            .into(),
    );
    if peer.lan_listen_pending {
        body.push(busy_line(mode, "Updating the LAN listener…"));
    } else if peer.lan_listening {
        body.push(
            text("Listening for a peer on this network — turn off to pause automatic listening.")
                .font(UI_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        );
    }

    // LAN FIREWALL (Linux-only, opt-in): a strict incoming firewall can
    // block mDNS (5353/udp) and direct UDP peer sync. The exact `pkexec`
    // command is previewed verbatim; nothing runs until the user presses
    // "Allow LAN sync in firewall", and Copy command is the fallback for
    // sessions without a Polkit agent. Secondary, never Execute: "Pair
    // device" above keeps this screen's single Execute fill.
    body.push(divider_subtle(mode).into());
    body.push(section_label(mode, "LAN FIREWALL (LINUX)"));
    body.push(
        text("If your firewall blocks incoming peer sync, allow UDP from your own LAN subnet only. This changes your system firewall through a system authorization prompt — nothing changes until you press Allow.")
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill)
            .into(),
    );
    body.push(
        meta_pair(
            mode,
            "FIREWALL".to_owned(),
            peer.lan_firewall.kind.label().to_owned(),
        )
        .into(),
    );
    body.push(
        meta_pair(
            mode,
            "LAN SUBNET".to_owned(),
            peer.lan_firewall
                .lan_cidr
                .clone()
                .unwrap_or_else(|| "not detected".to_owned()),
        )
        .into(),
    );
    if !peer.lan_firewall.detail.is_empty() {
        body.push(
            text(peer.lan_firewall.detail.clone())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        );
    }
    if let Some(preview) = &peer.lan_firewall.command_preview {
        body.push(
            text(preview.clone())
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill)
                .into(),
        );
    }
    if peer.lan_firewall_applying {
        body.push(ai_processing_badge(mode, "ALLOWING LAN SYNC"));
    }
    body.push(
        Row::with_children(vec![
            action_button(
                mode,
                ButtonVariant::Secondary,
                if peer.lan_firewall_applying {
                    "Allowing…"
                } else {
                    "Allow LAN sync in firewall"
                },
                if peer.lan_firewall_applying || !peer.lan_firewall.can_apply() {
                    None
                } else {
                    Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncApplyLanFirewallRequested,
                    ))
                },
            )
            .into(),
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Copy command",
                if peer
                    .lan_firewall
                    .command_preview
                    .as_deref()
                    .is_some_and(|preview| !preview.trim().is_empty())
                {
                    Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncCopyLanFirewallCommandRequested,
                    ))
                } else {
                    None
                },
            )
            .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .wrap()
        .into(),
    );
    if peer.lan_firewall_copied {
        body.push(
            text("Firewall command copied — paste it into a terminal on sessions without a system authorization prompt.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }
    if let Some(feedback) = &peer.lan_firewall_feedback {
        body.push(
            text(feedback.clone())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }

    let device_card =
        surface_panel(mode, Column::with_children(body).spacing(spacing::SM)).width(Length::Fill);

    // Card 2 — Paired devices: a clean hairline-divided list, the manual
    // Sync now action, the last-sync readout, and the live status line.
    let mut paired_body: Vec<Element<'a, AppMessage>> = vec![card_title(mode, "Paired devices")];
    if peer.paired_devices.is_empty() {
        paired_body.push(card_description(
            mode,
            "No paired devices yet. Pair this computer with your phone to sync notes and finished processing.",
        ));
    } else {
        for (idx, device) in peer.paired_devices.iter().enumerate() {
            if idx > 0 {
                paired_body.push(divider_subtle(mode).into());
            }
            let mut detail: Vec<Element<'a, AppMessage>> = vec![
                text(device.label.clone())
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::BODY)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill)
                    .into(),
                text(device.device_id.clone())
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill)
                    .into(),
            ];
            if let Some(node_id) = &device.node_id {
                detail.push(
                    text(node_id.clone())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fill)
                        .into(),
                );
            }
            if let Some(server_url) = &device.server_url {
                detail.push(
                    text(server_url.clone())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fill)
                        .into(),
                );
            }
            let unpairing = peer.unpairing_device_id.as_deref() == Some(device.device_id.as_str());
            let confirming =
                peer.pending_unpair_device_id.as_deref() == Some(device.device_id.as_str());
            if confirming {
                paired_body.push(
                    Column::with_children(detail)
                        .spacing(spacing::XS)
                        .width(Length::Fill)
                        .into(),
                );
                paired_body.push(confirmation_banner(
                    mode,
                    format!("Unpair {}?", device.label),
                    "This removes the device from your paired list and stops future syncs with it. Local data on this device stays.",
                    "Unpair",
                    AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairConfirmed(
                        device.device_id.clone(),
                    )),
                    AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairCancelled),
                ));
            } else {
                paired_body.push(
                    Row::with_children(vec![
                        Column::with_children(detail)
                            .spacing(spacing::XS)
                            .width(Length::Fill)
                            .into(),
                        action_button(
                            mode,
                            ButtonVariant::Destructive,
                            if unpairing { "Unpairing…" } else { "Unpair" },
                            if unpairing {
                                None
                            } else {
                                Some(AppMessage::PeerSync(
                                    PeerSyncMessage::PeerSyncUnpairRequested(
                                        device.device_id.clone(),
                                    ),
                                ))
                            },
                        )
                        .into(),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::MD)
                    .into(),
                );
            }
        }
    }
    paired_body.push(divider_subtle(mode).into());
    // Constant label (essencia-design-eng): the busy state is the plain line
    // below and the disabled control, never a text swap. Secondary, never
    // Execute: "Pair device" above keeps this screen's single Execute fill.
    paired_body.push(
        action_button(
            mode,
            ButtonVariant::Secondary,
            "Sync now",
            if peer.syncing || peer.paired_devices.is_empty() {
                None
            } else {
                Some(AppMessage::PeerSync(
                    PeerSyncMessage::PeerSyncSyncNowRequested,
                ))
            },
        )
        .into(),
    );
    if peer.syncing {
        paired_body.push(busy_line(mode, "Syncing…"));
    }
    if let Some(last) = &peer.last_sync {
        paired_body.push(
            Row::with_children(vec![
                Column::with_children(vec![
                    text(last.summary.clone())
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill)
                        .into(),
                    text(format!("Last sync: {}", last.at))
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fill)
                        .into(),
                ])
                .spacing(spacing::XS)
                .width(Length::Fill)
                .into(),
                compact_copy_button(
                    mode,
                    AppMessage::CopyToClipboard(format!("{} ({})", last.summary, last.at)),
                ),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .into(),
        );
    }
    paired_body.push(
        text(peer.status.clone())
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill)
            .into(),
    );
    let paired_card = surface_panel(
        mode,
        Column::with_children(paired_body).spacing(spacing::SM),
    )
    .width(Length::Fill);

    // Card 3 — Media sync: Mobile's exact switch titles and descriptions,
    // with Desktop's restart-the-listener note under the relay row.
    let media_card = surface_panel(
        mode,
        column![
            card_title(mode, "Media sync"),
            card_description(
                mode,
                "Which media kinds travel with peer sync. These preferences are shared with your paired devices and converge automatically; turning one off skips that media in the next sync.",
            ),
            divider_subtle(mode),
            toggle_switch(mode, "Sync pictures", peer.sync_images, |on| {
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncImagesToggled(on))
            }),
            card_description(
                mode,
                "Send and receive picture blobs with paired devices. Turning this off keeps captures and lets synced pictures arrive on the next sync after it is back on.",
            ),
            divider_subtle(mode),
            toggle_switch(mode, "Sync voice memos", peer.sync_audio, |on| {
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncAudioToggled(on))
            }),
            card_description(
                mode,
                "Send and receive voice memo audio with paired devices. Turning this off keeps recordings local until it is back on.",
            ),
            divider_subtle(mode),
            toggle_switch(mode, "Allow relay (VPN & 5G)", peer.allow_relay, |on| {
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncAllowRelayToggled(on))
            }),
            card_description(
                mode,
                "Reach paired devices over the internet when you are on a VPN or mobile data, not just the same Wi-Fi. Off by default; sync stays encrypted and only paired devices can connect.",
            ),
            text("Flipping this restarts the listener so it takes effect right away.")
                .font(UI_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    column![device_card, paired_card, media_card]
        .spacing(spacing::MD)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::SettingsTab;
    use crate::app::{PeerSyncEffect, ThemeMode, boot_with_theme, update, update_with_effects};
    use crate::ui::views::settings::settings;
    #[test]
    fn peer_sync_section_constructs_in_every_theme_and_state() {
        for theme in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(theme);
            // Unloaded placeholder state.
            state.settings_tab = Some(SettingsTab::PeerSync);
            let _ = settings(&state);

            // Loaded with a paired device, an error banner, and a draft:
            // every branch constructs without panicking in any theme.
            state.peer_sync.loaded = true;
            state.peer_sync.device_id = "a1a2a3a4a5a6a7a8".to_owned();
            state.peer_sync.fingerprint = "abcd-ef01".to_owned();
            state.peer_sync.pairing_code = "ESSA1:placeholder".to_owned();
            state.peer_sync.paired_devices = vec![crate::app::PairedDeviceSummary {
                device_id: "b1b2b3b4b5b6b7b8".to_owned(),
                label: "Pixel".to_owned(),
                node_id: Some("node-1".to_owned()),
                server_url: None,
            }];
            state.peer_sync.sealed_event_count = 7;
            state.peer_sync.node_id = Some("node-a".to_owned());
            state.peer_sync.pairing_qr_svg = b"<svg><rect/></svg>".to_vec();
            state.peer_sync.lan_listening = true;
            state.peer_sync.syncing = true;
            state.peer_sync.last_sync = Some(crate::app::PeerSyncLastSync {
                summary: "Synced: 2 applied".to_owned(),
                applied: 2,
                sent: 3,
                blobs_sent: 0,
                blobs_received: 0,
                at: "2026-12-13 10:00:00".to_owned(),
            });
            state.peer_sync.lan_firewall = crate::app::LanFirewallInfoData {
                kind: crate::app::LanFirewallKindData::Ufw,
                lan_cidr: Some("192.168.1.0/24".to_owned()),
                command_preview: Some(
                    "pkexec ufw allow proto udp from 192.168.1.0/24 comment \"Essencia LAN sync\""
                        .to_owned(),
                ),
                pkexec_available: true,
                detail: "UFW detected · LAN subnet 192.168.1.0/24.".to_owned(),
            };
            state.peer_sync.lan_firewall_applying = true;
            state.peer_sync.lan_firewall_copied = true;
            state.peer_sync.lan_firewall_feedback =
                Some("Allowed incoming UDP from 192.168.1.0/24.".to_owned());
            state.peer_sync.vault_notice = Some("Adopted the paired device's vault.".to_owned());
            state.peer_sync.paste_draft = "ESSA1:draft".to_owned();
            state.peer_sync.status = crate::app::domain::peer_sync_status_line(1, 7);
            let _ = settings(&state);

            state.peer_sync.error = Some("invalid pairing code: bad".to_owned());
            state.peer_sync.loading = true;
            state.peer_sync.unpairing_device_id = Some("b1b2b3b4b5b6b7b8".to_owned());
            let _ = settings(&state);
            state.peer_sync.unpairing_device_id = None;
            state.peer_sync.pending_unpair_device_id = Some("b1b2b3b4b5b6b7b8".to_owned());
            let _ = settings(&state);
            state.peer_sync.pending_unpair_device_id = None;
            update(
                &mut state,
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError),
            );
            assert_eq!(state.peer_sync.error, None);
            let _ = settings(&state);

            // The index (which lists the Peer Sync row) also constructs.
            state.settings_tab = None;
            let _ = settings(&state);
        }
    }

    #[test]
    fn peer_sync_tab_emits_load_effect_on_select() {
        let mut state = boot_with_theme(ThemeMode::Light);
        let fx = update_with_effects(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
        );
        assert_eq!(
            fx,
            vec![
                crate::app::AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo),
                crate::app::AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening { on: true })
            ]
        );
        assert_eq!(state.settings_tab, Some(SettingsTab::PeerSync));
        assert!(state.peer_sync.loading);
        // Peer-sync load state never bleeds into MCP status.
        assert!(!state.sync_status.connected);
        assert!(state.mcp_error.is_none());
    }
}
