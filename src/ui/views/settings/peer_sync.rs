//! Settings → Peer Sync tab split into 4 focused Mobile-matched
//! `surface_panel` cards: (1) This device, (2) Pair a device, (3) Paired
//! devices (with animated Pica mascot empty state), and (4) Connection
//! (LAN listener, Linux UFW firewall helper, and media sync switches).

use crate::app::{AppMessage, AppState, PeerSyncMessage};
use crate::ui::components::controls::{
    ButtonVariant, InputExtras, action_button, icon_label_button, labeled_input_advanced, svg_icon,
    toggle_switch,
};
use crate::ui::components::feedback::{
    ai_processing_badge, compact_copy_button, confirmation_banner, copyable_error_banner,
    empty_state_with_mascot,
};
use crate::ui::components::surfaces::{
    card_header, divider_subtle, surface_panel, surface_raised_panel,
};
use crate::ui::icons::{PicaPose, UiIcon};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use crate::ui::views::meta_pair;
use iced::widget::{Column, Row, column, container, svg, svg::Handle as SvgHandle, text};
use iced::{Alignment, Element, Length};

use super::{busy_line, card_description, card_title};

const QR_SIZE: f32 = 200.0;

/// Settled-form wrapper defaulting `mascot_frame` to `0`.
#[allow(dead_code)]
pub(super) fn peer_sync_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    peer_sync_section_with_mascot(state, 0)
}

/// Settings → Peer Sync with animated Pica mascot frame for the empty paired
/// devices state.
pub(super) fn peer_sync_section_with_mascot<'a>(
    state: &'a AppState,
    mascot_frame: u8,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let peer = &state.peer_sync;

    // Card 1 — This device: compact identity + 200px QR + copy button.
    let mut device_body: Vec<Element<'a, AppMessage>> = vec![
        card_header(mode, "This device", None),
        card_description(
            mode,
            "Device-to-device sync · pairing codes carry the vault key — share only with trusted devices.",
        ),
    ];

    if let Some(err) = &peer.error {
        device_body.push(copyable_error_banner(
            mode,
            err,
            AppMessage::CopyToClipboard(err.clone()),
        ));
        device_body.push(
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
        device_body.push(ai_processing_badge(mode, "LOADING"));
    }

    device_body.push(
        meta_pair(
            mode,
            "Device ID".to_owned(),
            if peer.device_id.is_empty() {
                "not loaded yet".to_owned()
            } else {
                peer.device_id.clone()
            },
        )
        .into(),
    );
    device_body.push(
        meta_pair(
            mode,
            "Fingerprint".to_owned(),
            if peer.fingerprint.is_empty() {
                "not loaded yet".to_owned()
            } else {
                peer.fingerprint.clone()
            },
        )
        .into(),
    );
    device_body.push(
        meta_pair(
            mode,
            "Sealed events".to_owned(),
            peer.sealed_event_count.to_string(),
        )
        .into(),
    );
    device_body.push(
        Row::with_children(vec![
            text("Node ID")
                .font(UI_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fixed(110.0))
                .into(),
            text(
                peer.node_id
                    .clone()
                    .unwrap_or_else(|| "not loaded yet".to_owned()),
            )
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_primary))
            .wrapping(iced::widget::text::Wrapping::Glyph)
            .width(Length::Fill)
            .into(),
        ])
        .align_y(Alignment::Start)
        .spacing(spacing::SM)
        .width(Length::Fill)
        .into(),
    );

    if let Some(notice) = &peer.vault_notice {
        device_body.push(
            text(notice.clone())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }

    device_body.push(divider_subtle(mode).into());
    if peer.pairing_code.is_empty() {
        device_body.push(
            text("Pairing code loads with this device's sync identity.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        );
    } else {
        let code_text: Element<'a, AppMessage> = container(
            text(peer.pairing_code.clone())
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_primary))
                .wrapping(iced::widget::text::Wrapping::Glyph)
                .width(Length::Fill),
        )
        .padding(spacing::SM)
        .width(Length::Fill)
        .clip(true)
        .style(styles::surface_raised_panel(mode))
        .into();
        if peer.pairing_qr_svg.is_empty() {
            device_body.push(code_text);
        } else {
            // Keep QR un-tinted so dark-on-light modules remain scannable.
            device_body.push(
                Row::with_children(vec![
                    svg(SvgHandle::from_memory(peer.pairing_qr_svg.clone()))
                        .width(Length::Fixed(QR_SIZE))
                        .height(Length::Fixed(QR_SIZE))
                        .into(),
                    Column::with_children(vec![
                        code_text,
                        text("Scan with the other device's camera.")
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
                .width(Length::Fill)
                .into(),
            );
        }
    }
    device_body.push(
        icon_label_button(
            mode,
            pack,
            UiIcon::Copy,
            "Copy pairing code",
            ButtonVariant::Secondary,
            if peer.pairing_code.is_empty() {
                None
            } else {
                Some(AppMessage::PeerSync(
                    PeerSyncMessage::PeerSyncCopyCodeRequested,
                ))
            },
        )
        .width(Length::Fill)
        .into(),
    );
    if peer.pairing_code_copied {
        device_body.push(
            text("Copied — compare fingerprints on both devices before trusting the pair.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }

    let this_device_card = surface_panel(
        mode,
        Column::with_children(device_body).spacing(spacing::SM),
    )
    .width(Length::Fill);

    // Card 2 — Pair a device: ESSA2 code input + Pair button + vault conflict flow.
    let conflict_open = peer.vault_conflict.is_some();
    let mut pair_body: Vec<Element<'a, AppMessage>> = vec![
        card_header(mode, "Pair a device", None),
        card_description(
            mode,
            "Paste the ESSA2 pairing code from your other device to join its encrypted vault.",
        ),
        container(labeled_input_advanced(
            mode,
            "Pairing code",
            "ESSA2:…",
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
    ];

    if let Some(conflict) = &peer.vault_conflict {
        let mut conflict_rows: Vec<Element<'a, AppMessage>> = vec![
            card_title(mode, "Vault conflict"),
            text(format!(
                "{} ({}) uses a different vault key, and this desktop already holds local data — the two vaults cannot pair directly.",
                conflict.label, conflict.device_id
            ))
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill)
            .into(),
            meta_pair(
                mode,
                "Peer fingerprint".to_owned(),
                conflict.fingerprint.clone(),
            )
            .into(),
            text("Merge re-seals this desktop's log under the peer vault, keeping local records · Erase deletes this workspace first, then pairs.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        ];
        if peer.vault_erase_armed {
            conflict_rows.push(
                text("Erase armed: local captures, tasks, collections, and sync log are permanently deleted · press erase again to confirm, or Cancel.")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.error))
                    .width(Length::Fill)
                    .into(),
            );
        }
        conflict_rows.push(
            Row::with_children(vec![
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
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::SM)
            .wrap()
            .into(),
        );
        pair_body.push(
            surface_raised_panel(
                mode,
                Column::with_children(conflict_rows).spacing(spacing::SM),
            )
            .width(Length::Fill)
            .into(),
        );
    }

    let pair_device_card =
        surface_panel(mode, Column::with_children(pair_body).spacing(spacing::SM))
            .width(Length::Fill);

    // Card 3 — Paired devices: rows with UiIcon::Sync, Unpair confirm, or
    // animated Pica mascot empty state when none are paired.
    let mut paired_body: Vec<Element<'a, AppMessage>> =
        vec![card_header(mode, "Paired devices", None)];
    if peer.paired_devices.is_empty() {
        paired_body.push(empty_state_with_mascot(
            mode,
            PicaPose::Sync,
            mascot_frame,
            "No paired devices",
            "Pair your phone with an ESSA2 code to sync encrypted notes.",
            None,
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
            let sync_icon = svg_icon(
                pack,
                UiIcon::Sync,
                false,
                18.0,
                parse_hex(tokens.text_secondary),
            );
            if confirming {
                paired_body.push(
                    Row::with_children(vec![
                        sync_icon,
                        Column::with_children(detail)
                            .spacing(spacing::XS)
                            .width(Length::Fill)
                            .into(),
                    ])
                    .align_y(Alignment::Start)
                    .spacing(spacing::MD)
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
                        sync_icon,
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

    // Card 4 — Connection: LAN listener, Linux UFW firewall helper, and media
    // sync preferences.
    let mut connection_body: Vec<Element<'a, AppMessage>> = vec![
        card_header(mode, "Connection", None),
        toggle_switch(mode, "Listen on LAN", peer.lan_listening, |_on| {
            AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenToggleRequested)
        })
        .into(),
        text("Listens on LAN while paired and open · syncs seconds after changes · off pauses.")
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill)
            .into(),
    ];
    if peer.lan_listen_pending {
        connection_body.push(busy_line(mode, "Updating the LAN listener…"));
    } else if peer.lan_listening {
        connection_body.push(
            text("Listening on this network · turn off to pause.")
                .font(UI_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        );
    }

    connection_body.push(divider_subtle(mode).into());
    connection_body.push(card_title(mode, "LAN firewall (Linux)"));
    connection_body.push(
        text("Allow UDP from your own LAN subnet only · system authorization prompt — nothing changes until you press Allow.")
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill)
            .into(),
    );
    connection_body.push(
        meta_pair(
            mode,
            "Firewall".to_owned(),
            peer.lan_firewall.kind.label().to_owned(),
        )
        .into(),
    );
    connection_body.push(
        meta_pair(
            mode,
            "LAN subnet".to_owned(),
            peer.lan_firewall
                .lan_cidr
                .clone()
                .unwrap_or_else(|| "not detected".to_owned()),
        )
        .into(),
    );
    if !peer.lan_firewall.detail.is_empty() {
        connection_body.push(
            text(peer.lan_firewall.detail.clone())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        );
    }
    if let Some(preview) = &peer.lan_firewall.command_preview {
        connection_body.push(
            surface_raised_panel(
                mode,
                text(preview.clone())
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill),
            )
            .width(Length::Fill)
            .into(),
        );
    }
    if peer.lan_firewall_applying {
        connection_body.push(ai_processing_badge(mode, "ALLOWING LAN SYNC"));
    }
    connection_body.push(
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
        connection_body.push(
            text("Copied — paste into a terminal if no authorization prompt appears.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }
    if let Some(feedback) = &peer.lan_firewall_feedback {
        connection_body.push(
            text(feedback.clone())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }

    connection_body.push(divider_subtle(mode).into());
    connection_body.push(card_title(mode, "Media sync"));
    connection_body.push(card_description(
        mode,
        "Shared with paired devices · off skips that media next sync.",
    ));
    connection_body.push(
        toggle_switch(mode, "Sync pictures", peer.sync_images, |on| {
            AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncImagesToggled(on))
        })
        .into(),
    );
    connection_body.push(card_description(
        mode,
        "Off keeps pictures local until back on.",
    ));
    connection_body.push(divider_subtle(mode).into());
    connection_body.push(
        toggle_switch(mode, "Sync voice memos", peer.sync_audio, |on| {
            AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncAudioToggled(on))
        })
        .into(),
    );
    connection_body.push(card_description(
        mode,
        "Off keeps recordings local until back on.",
    ));
    connection_body.push(divider_subtle(mode).into());
    connection_body.push(
        toggle_switch(mode, "Allow relay (VPN & 5G)", peer.allow_relay, |on| {
            AppMessage::PeerSync(PeerSyncMessage::PeerSyncAllowRelayToggled(on))
        })
        .into(),
    );
    connection_body.push(card_description(
        mode,
        "Reach peers over VPN or mobile data · off by default · encrypted, paired devices only.",
    ));
    connection_body.push(
        text("Restarts the listener immediately.")
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill)
            .into(),
    );

    let connection_card = surface_panel(
        mode,
        Column::with_children(connection_body).spacing(spacing::SM),
    )
    .width(Length::Fill);

    column![
        this_device_card,
        pair_device_card,
        paired_card,
        connection_card
    ]
    .spacing(spacing::MD)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        PeerSyncEffect, SettingsTab, ThemeMode, boot_with_theme, update, update_with_effects,
    };
    use crate::ui::views::settings::settings;

    #[test]
    fn peer_sync_section_constructs_in_every_theme_and_state() {
        for theme in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(theme);
            state.settings_tab = Some(SettingsTab::PeerSync);
            let _ = settings(&state);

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

            // Mascot frame helper works across all 3 frames.
            state.peer_sync.paired_devices.clear();
            for frame in 0..3u8 {
                let _ = peer_sync_section_with_mascot(&state, frame);
            }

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
        assert!(!state.sync_status.connected);
    }
}
