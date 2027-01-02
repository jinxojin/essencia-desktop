//! Settings → Sync tab organized into calm, progressively disclosed cards:
//! 1. Paired devices (top status card with mascot empty state + primary CTA)
//! 2. Sync options (LAN listener, media sync, and opt-in relay switches)
//! 3. Vault key (ADR-0110 parity: export / restore / rotate as calm action
//!    rows — progressive disclosure: native file dialog first, then the
//!    passphrase sheet; nothing sensitive is shown until the user picks a file)
//! 4. Pairing & network (collapsible Pair device + device & network details)

use crate::app::{
    AppMessage, AppState, MIN_ENTROPY_BITS, MIN_PASSPHRASE_CHARS, PeerSyncLastSync,
    PeerSyncMessage, PeerSyncSection, ThemeMode, estimate_passphrase_entropy_bits,
};
use crate::ui::components::adw;
use crate::ui::components::controls::{
    ButtonVariant, InputExtras, action_button, chip, labeled_input_advanced, svg_icon,
};
use crate::ui::components::feedback::{
    ai_processing_badge, compact_copy_icon_button, confirmation_banner,
};
use crate::ui::icons::{PicaPose, UiIcon};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use crate::ui::views::{meta_pair, section_label};
use chrono::NaiveDateTime;
use iced::widget::{Column, Row, column, container, svg, svg::Handle as SvgHandle, text};
use iced::{Alignment, Element, Length, Padding};

use super::busy_line;

const QR_SIZE: f32 = 160.0;

/// Label/description left column paired with a right-aligned toggle switch.
fn sync_toggle_row<'a>(
    mode: ThemeMode,
    title: &'static str,
    description: Option<&'static str>,
    checked: bool,
    on_toggle: impl Fn(bool) -> AppMessage + 'a,
) -> Element<'a, AppMessage> {
    adw::switch_row(
        mode,
        title,
        description.map(Into::into),
        checked,
        None,
        true,
        on_toggle,
    )
}

/// Aligned label/mono-value property row for `Device & network details`.
fn detail_row<'a>(mode: ThemeMode, label: &'static str, value: String) -> Element<'a, AppMessage> {
    adw::property_row(mode, label, value, true, None, None)
}

/// Calm last-sync summary from the recorded session counts: quiet
/// `Up to date` when nothing moved, otherwise updates and/or files.
fn format_last_sync_summary(last: &PeerSyncLastSync) -> String {
    let updates = last.applied.saturating_add(last.sent);
    let files = last.blobs_sent.saturating_add(last.blobs_received);
    let updates_label = if updates == 1 { "update" } else { "updates" };
    let files_label = if files == 1 { "file" } else { "files" };
    match (updates, files) {
        (0, 0) => "Up to date".to_owned(),
        (n, 0) => format!("Synced · {n} {updates_label}"),
        (0, m) => format!("Synced · {m} {files_label}"),
        (n, m) => format!("Synced · {n} {updates_label}, {m} {files_label}"),
    }
}

/// Render the session wall clock as `YYYY-MM-DD HH:MM`.
fn format_last_sync_stamp(raw: &str) -> String {
    let trimmed = raw.trim();
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(stamp) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return stamp.format("%Y-%m-%d %H:%M").to_string();
        }
    }
    trimmed.to_owned()
}

/// Settings → Sync with animated Pica mascot frame for the empty paired
/// devices state.
pub(super) fn peer_sync_section_with_mascot<'a>(
    state: &'a AppState,
    mascot_frame: u8,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let peer = &state.peer_sync;

    let status_chip = if peer.syncing {
        Some(chip(mode, "Syncing…", true))
    } else if peer.paired_devices.is_empty() {
        None
    } else {
        Some(chip(
            mode,
            format!("{} paired", peer.paired_devices.len()),
            false,
        ))
    };

    // Group 1 — Paired devices (top status group with mascot empty state + CTAs).
    // Peer-sync failures surface as global error toasts (2026-12-28
    // handout): the inline copyable banner + Dismiss block is gone —
    // one honest toast per failed action, no in-tab error chrome.
    let mut paired_rows: Vec<Element<'a, AppMessage>> = Vec::new();

    if peer.paired_devices.is_empty() {
        paired_rows.push(adw::status_page(
            mode,
            PicaPose::Sync,
            mascot_frame,
            "No paired devices",
            "Pair a device to sync encrypted notes.",
            None,
        ));
    } else {
        for device in &peer.paired_devices {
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
                paired_rows.push(
                    container(
                        column![
                            Row::with_children(vec![
                                sync_icon,
                                column![
                                    text(device.label.clone())
                                        .font(UI_FONT_SEMIBOLD)
                                        .size(typography::BODY)
                                        .color(parse_hex(tokens.text_primary))
                                        .width(Length::Fill),
                                    text(device.device_id.clone())
                                        .font(UI_FONT)
                                        .size(typography::SMALL)
                                        .color(parse_hex(tokens.text_secondary))
                                        .width(Length::Fill),
                                ]
                                .spacing(2.0)
                                .width(Length::Fill)
                                .into(),
                            ])
                            .align_y(Alignment::Center)
                            .spacing(spacing::MD),
                            confirmation_banner(
                                mode,
                                format!("Unpair {}?", device.label),
                                "This removes the device from your paired list and stops future syncs with it. Local data on this device stays.",
                                "Unpair",
                                AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairConfirmed(
                                    device.device_id.clone(),
                                )),
                                AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairCancelled),
                            ),
                        ]
                        .spacing(spacing::SM),
                    )
                    .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                    .width(Length::Fill)
                    .into(),
                );
            } else {
                paired_rows.push(adw::action_row(
                    mode,
                    device.label.clone(),
                    Some(device.device_id.clone().into()),
                    Some(sync_icon),
                    Some(
                        action_button(
                            mode,
                            ButtonVariant::Secondary,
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
                    ),
                ));
            }
        }
    }

    let mut paired_actions: Vec<Element<'a, AppMessage>> = Vec::new();
    if peer.paired_devices.is_empty() {
        paired_actions.push(
            action_button(
                mode,
                ButtonVariant::Primary,
                "Pair device",
                Some(AppMessage::PeerSync(PeerSyncMessage::ToggleSection(
                    PeerSyncSection::PairDevice,
                ))),
            )
            .into(),
        );
    } else {
        paired_actions.push(
            action_button(
                mode,
                ButtonVariant::Primary,
                "Sync now",
                if peer.syncing {
                    None
                } else {
                    Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncSyncNowRequested,
                    ))
                },
            )
            .into(),
        );
        paired_actions.push(
            action_button(
                mode,
                ButtonVariant::Secondary,
                "Pair device",
                Some(AppMessage::PeerSync(PeerSyncMessage::ToggleSection(
                    PeerSyncSection::PairDevice,
                ))),
            )
            .into(),
        );
    }
    paired_rows.push(
        container(
            Row::with_children(paired_actions)
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .wrap(),
        )
        .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
        .width(Length::Fill)
        .into(),
    );

    // One status row for the group: busy states swap with the last
    // session line (2026-12-28 handout) — never stack a timestamp row
    // under a busy line, and never split summary from its clock across
    // a hairline divider.
    if peer.loading {
        paired_rows.push(
            container(busy_line(mode, "Loading sync info…"))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
        );
    } else if peer.syncing {
        paired_rows.push(
            container(busy_line(mode, "Syncing…"))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
        );
    } else if let Some(last) = &peer.last_sync {
        paired_rows.push(
            container(
                Row::with_children(vec![
                    text(format_last_sync_summary(last))
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_secondary))
                        .width(Length::Fill)
                        .into(),
                    text(format_last_sync_stamp(&last.at))
                        .font(MONO_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_muted))
                        .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }

    let paired_group =
        adw::preferences_group(mode, "Paired devices", None, status_chip, paired_rows);

    // Group 4 — Pairing & network (expanders for Pair device + Details).
    let pair_expanded = peer.pair_section_expanded || peer.vault_conflict.is_some();
    let mut pair_nested: Vec<Element<'a, AppMessage>> = vec![
        container(
            text("Pairing codes carry your vault key. Share only with trusted devices.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        )
        .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
        .width(Length::Fill)
        .into(),
    ];
    if peer.pairing_code.is_empty() {
        pair_nested.push(
            container(
                text("Pairing code loads with this device's sync identity.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    } else {
        if !peer.pairing_qr_svg.is_empty() {
            // Keep QR un-tinted so dark-on-light modules remain scannable.
            pair_nested.push(
                container(
                    svg(SvgHandle::from_memory(peer.pairing_qr_svg.clone()))
                        .width(Length::Fixed(QR_SIZE))
                        .height(Length::Fixed(QR_SIZE)),
                )
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .center_x(Length::Fill)
                .into(),
            );
        }
        pair_nested.push(adw::property_row(
            mode,
            "ESSA2 pairing code",
            peer.pairing_code.clone(),
            true,
            Some(compact_copy_icon_button(
                mode,
                pack,
                Some(AppMessage::PeerSync(
                    PeerSyncMessage::PeerSyncCopyCodeRequested,
                )),
            )),
            None,
        ));
    }

    let conflict_open = peer.vault_conflict.is_some();
    pair_nested.push(
        container(
            column![
                labeled_input_advanced(
                    mode,
                    "Pairing code",
                    "ESSA2:…",
                    &peer.paste_draft,
                    |draft| AppMessage::PeerSync(PeerSyncMessage::PeerSyncPasteDraftChanged(draft)),
                    InputExtras {
                        hint: None,
                        mono: true,
                        password: false,
                        id: None,
                        on_submit: Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncPairRequested
                        )),
                    },
                ),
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
                ),
            ]
            .spacing(spacing::SM),
        )
        .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
        .width(Length::Fill)
        .into(),
    );

    if let Some(conflict) = &peer.vault_conflict {
        let mut conflict_rows: Vec<Element<'a, AppMessage>> = vec![
            text("Vault conflict")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill)
                .into(),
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
        pair_nested.push(
            container(
                container(Column::with_children(conflict_rows).spacing(spacing::SM))
                    .padding(spacing::MD)
                    .width(Length::Fill)
                    .style(styles::adw_inset_panel_style(mode)),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }

    // Group 2 — Sync options.
    let mut options_rows: Vec<Element<'a, AppMessage>> = vec![sync_toggle_row(
        mode,
        "Listen on LAN",
        Some("Sync automatically on your local network while open."),
        peer.lan_listening,
        |_on| AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenToggleRequested),
    )];
    if peer.lan_listen_pending {
        options_rows.push(
            container(busy_line(mode, "Updating the LAN listener…"))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
        );
    }
    options_rows.push(sync_toggle_row(
        mode,
        "Sync images",
        None,
        peer.sync_images,
        |on| AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncImagesToggled(on)),
    ));
    options_rows.push(sync_toggle_row(
        mode,
        "Sync audio",
        Some("Voice notes and Tapes."),
        peer.sync_audio,
        |on| AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncAudioToggled(on)),
    ));
    options_rows.push(sync_toggle_row(
        mode,
        "Allow relay (VPN & 5G)",
        Some("Encrypted relay for VPN or mobile data."),
        peer.allow_relay,
        |on| AppMessage::PeerSync(PeerSyncMessage::PeerSyncAllowRelayToggled(on)),
    ));
    let options_group = adw::preferences_group(mode, "Sync options", None, None, options_rows);

    // Group 4 — Pairing & network (expanders for Pair device + Device & network details).
    let details_expanded =
        peer.details_expanded || peer.lan_firewall_applying || peer.lan_firewall_feedback.is_some();
    let details_trailing = if !peer.device_id.is_empty() {
        let short: String = peer.device_id.chars().take(8).collect();
        Some(short.into())
    } else {
        Some(peer.lan_firewall.kind.label().into())
    };

    let mut details_nested: Vec<Element<'a, AppMessage>> = vec![
        container(
            column![
                container(section_label(mode, "THIS DEVICE"))
                    .padding([0.0, adw::ROW_PAD_X])
                    .width(Length::Fill),
                detail_row(
                    mode,
                    "Device ID",
                    if peer.device_id.is_empty() {
                        "not loaded yet".to_owned()
                    } else {
                        peer.device_id.clone()
                    },
                ),
            ]
            .spacing(spacing::XS)
            .width(Length::Fill),
        )
        .padding(Padding {
            top: adw::ROW_PAD_Y,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        })
        .width(Length::Fill)
        .into(),
        adw::property_row(
            mode,
            "Fingerprint",
            if peer.fingerprint.is_empty() {
                "not loaded yet".to_owned()
            } else {
                peer.fingerprint.clone()
            },
            true,
            Some(compact_copy_icon_button(
                mode,
                pack,
                (!peer.fingerprint.is_empty())
                    .then(|| AppMessage::CopyToClipboard(peer.fingerprint.clone())),
            )),
            None,
        ),
        detail_row(
            mode,
            "Node ID",
            peer.node_id
                .clone()
                .unwrap_or_else(|| "not loaded yet".to_owned()),
        ),
        detail_row(mode, "Sealed events", peer.sealed_event_count.to_string()),
    ];
    if let Some(notice) = &peer.vault_notice {
        details_nested.push(
            container(
                text(notice.clone())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }

    details_nested.push(
        container(
            column![
                container(
                    column![
                        section_label(mode, "LAN FIREWALL (LINUX)"),
                        text("Allow LAN UDP traffic through your system firewall.")
                            .font(UI_FONT)
                            .size(typography::SMALL)
                            .color(parse_hex(tokens.text_secondary))
                            .width(Length::Fill),
                    ]
                    .spacing(spacing::XS)
                    .width(Length::Fill),
                )
                .padding([0.0, adw::ROW_PAD_X])
                .width(Length::Fill),
                detail_row(mode, "Firewall", peer.lan_firewall.kind.label().to_owned(),),
            ]
            .spacing(spacing::XS)
            .width(Length::Fill),
        )
        .padding(Padding {
            top: adw::ROW_PAD_Y,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        })
        .width(Length::Fill)
        .into(),
    );
    details_nested.push(detail_row(
        mode,
        "LAN subnet",
        peer.lan_firewall
            .lan_cidr
            .clone()
            .unwrap_or_else(|| "not detected".to_owned()),
    ));
    if !peer.lan_firewall.detail.is_empty() {
        details_nested.push(
            container(
                text(peer.lan_firewall.detail.clone())
                    .font(UI_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }
    if let Some(preview) = &peer.lan_firewall.command_preview {
        let can_copy = !preview.trim().is_empty();
        details_nested.push(adw::property_row(
            mode,
            "Command",
            preview.clone(),
            true,
            Some(compact_copy_icon_button(
                mode,
                pack,
                can_copy.then_some(AppMessage::PeerSync(
                    PeerSyncMessage::PeerSyncCopyLanFirewallCommandRequested,
                )),
            )),
            None,
        ));
    }
    let mut fw_footer: Vec<Element<'a, AppMessage>> = Vec::new();
    if peer.lan_firewall_applying {
        fw_footer.push(ai_processing_badge(mode, "ALLOWING LAN SYNC"));
    }
    fw_footer.push(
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
    );
    if peer.lan_firewall_copied {
        fw_footer.push(
            text("Copied — paste into a terminal if no authorization prompt appears.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }
    if let Some(feedback) = &peer.lan_firewall_feedback {
        fw_footer.push(
            text(feedback.clone())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }
    details_nested.push(
        container(Column::with_children(fw_footer).spacing(spacing::SM))
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
    );

    let mut network_rows: Vec<Element<'a, AppMessage>> = Vec::new();
    let details_corners = if pair_expanded {
        network_rows.push(adw::expander_row(
            mode,
            pack,
            "Pair device",
            Some("QR code or ESSA2 pairing code".into()),
            None,
            pair_expanded,
            adw::RowCorners::Top,
            AppMessage::PeerSync(PeerSyncMessage::ToggleSection(PeerSyncSection::PairDevice)),
            pair_nested,
        ));
        adw::RowCorners::Bottom
    } else {
        adw::RowCorners::Both
    };
    network_rows.push(adw::expander_row(
        mode,
        pack,
        "Device & network details",
        None,
        details_trailing,
        details_expanded,
        details_corners,
        AppMessage::PeerSync(PeerSyncMessage::ToggleSection(PeerSyncSection::Details)),
        details_nested,
    ));
    let network_group = adw::preferences_group(mode, "Pairing & network", None, None, network_rows);

    // Group 3 — Vault key (ADR-0110 parity): export / restore / rotate as
    // calm action rows. Progressive disclosure — each flow shows its next
    // step only after the previous one completes; the passphrase sheet
    // appears only after the user picks a file location.
    let recovery_busy = peer.recovery_export_in_progress
        || peer.recovery_restore_in_progress
        || peer.recovery_choice_in_progress
        || peer.recovery_rotate_in_progress;
    let mut recovery_rows: Vec<Element<'a, AppMessage>> = Vec::new();
    if let Some(notice) = &peer.recovery_notice {
        recovery_rows.push(
            container(
                Row::with_children(vec![
                    text(notice.clone())
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_secondary))
                        .width(Length::Fill)
                        .into(),
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Dismiss",
                        Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncRecoveryDismissNotice,
                        )),
                    )
                    .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }

    // Export: native save dialog first, then the passphrase sheet inline
    // beneath the row.
    let export_open = peer.recovery_export_path.is_some();
    recovery_rows.push(adw::action_row(
        mode,
        "Export key",
        Some("Save an encrypted key file offline.".into()),
        None,
        Some(
            action_button(
                mode,
                ButtonVariant::Secondary,
                if peer.recovery_export_in_progress {
                    "Sealing…"
                } else {
                    "Export"
                },
                if recovery_busy || export_open {
                    None
                } else {
                    Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncRecoveryExportPickRequested,
                    ))
                },
            )
            .into(),
        ),
    ));
    if let Some(export_path) = &peer.recovery_export_path {
        let mut export_sheet: Vec<Element<'a, AppMessage>> = vec![
            container(
                text("Not included in regular backups. Store the file offline.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill),
            )
            .width(Length::Fill)
            .into(),
            adw::property_row(mode, "Save to", export_path.clone(), true, None, None),
            labeled_input_advanced(
                mode,
                "Passphrase",
                "at least 12 characters",
                &peer.recovery_passphrase,
                |draft| {
                    AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryPassphraseChanged(draft))
                },
                InputExtras {
                    hint: None,
                    mono: false,
                    password: true,
                    id: None,
                    on_submit: None,
                },
            ),
            labeled_input_advanced(
                mode,
                "Confirm passphrase",
                "repeat it exactly",
                &peer.recovery_confirm,
                |draft| {
                    AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryConfirmChanged(draft))
                },
                InputExtras {
                    hint: None,
                    mono: false,
                    password: true,
                    id: None,
                    on_submit: None,
                },
            ),
        ];
        // Live entropy meter (ADR-0110 invariant 2): the shared estimator
        // and the export floor, never a private guess.
        let chars = peer.recovery_passphrase.chars().count();
        let bits = estimate_passphrase_entropy_bits(&peer.recovery_passphrase);
        let below_floor = chars < MIN_PASSPHRASE_CHARS || bits < MIN_ENTROPY_BITS;
        export_sheet.push(
            container(
                text(if chars == 0 {
                    format!("Estimated strength: {bits} bits · floor {MIN_ENTROPY_BITS} bits")
                } else {
                    format!("Estimated strength: {bits} bits · floor {MIN_ENTROPY_BITS} bits · {chars} characters")
                })
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(if below_floor {
                    tokens.error
                } else {
                    tokens.text_secondary
                }))
                .width(Length::Fill),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
        export_sheet.push(
            Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Execute,
                    if peer.recovery_export_in_progress {
                        "Sealing…"
                    } else {
                        "Seal & save"
                    },
                    if recovery_busy
                        || below_floor
                        || peer.recovery_confirm != peer.recovery_passphrase
                    {
                        None
                    } else {
                        Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncRecoveryExportRequested,
                        ))
                    },
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Cancel",
                    if recovery_busy {
                        None
                    } else {
                        Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncRecoverySaveFilePicked(Ok(None)),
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
        recovery_rows.push(
            container(
                container(Column::with_children(export_sheet).spacing(spacing::SM))
                    .padding(spacing::MD)
                    .width(Length::Fill)
                    .style(styles::adw_inset_panel_style(mode)),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }

    // Restore: native open dialog → passphrase → (choice when this desktop
    // holds local data; ADR-0110 invariant 5 — never a silent overwrite).
    let restore_open =
        peer.recovery_restore_path.is_some() || peer.recovery_restore_choice.is_some();
    recovery_rows.push(adw::action_row(
        mode,
        "Restore key",
        Some("Load a saved key file.".into()),
        None,
        Some(
            action_button(
                mode,
                ButtonVariant::Secondary,
                if peer.recovery_restore_in_progress {
                    "Opening…"
                } else {
                    "Restore"
                },
                if recovery_busy || restore_open {
                    None
                } else {
                    Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncRecoveryRestorePickRequested,
                    ))
                },
            )
            .into(),
        ),
    ));
    if peer.recovery_restore_choice.is_none() && peer.recovery_restore_path.is_some() {
        let mut restore_sheet: Vec<Element<'a, AppMessage>> = vec![
            adw::property_row(
                mode,
                "Restore from",
                peer.recovery_restore_path.clone().unwrap_or_default(),
                true,
                None,
                None,
            ),
            labeled_input_advanced(
                mode,
                "Passphrase",
                "the export passphrase",
                &peer.recovery_passphrase,
                |draft| {
                    AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryPassphraseChanged(draft))
                },
                InputExtras {
                    hint: None,
                    mono: false,
                    password: true,
                    id: None,
                    on_submit: Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncRecoveryRestoreRequested,
                    )),
                },
            ),
        ];
        restore_sheet.push(
            Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Execute,
                    if peer.recovery_restore_in_progress {
                        "Opening…"
                    } else {
                        "Restore"
                    },
                    if recovery_busy || peer.recovery_passphrase.is_empty() {
                        None
                    } else {
                        Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncRecoveryRestoreRequested,
                        ))
                    },
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Cancel",
                    if recovery_busy {
                        None
                    } else {
                        Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncRecoveryFilePicked(Ok(None)),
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
        recovery_rows.push(
            container(
                container(Column::with_children(restore_sheet).spacing(spacing::SM))
                    .padding(spacing::MD)
                    .width(Length::Fill)
                    .style(styles::adw_inset_panel_style(mode)),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    } else if let Some(choice) = &peer.recovery_restore_choice {
        let mut choice_rows: Vec<Element<'a, AppMessage>> = vec![
            text("Restored key needs a decision")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill)
                .into(),
            text(format!(
                "The file was exported by {} on {}. This desktop holds {} sealed events — the restored key never silently replaces a live vault.",
                choice.source_device, choice.created_at, choice.sealed_events
            ))
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill)
            .into(),
            text("Merge re-seals this desktop's log under the restored key, keeping local records · Erase deletes this workspace first, then adopts the restored key.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        ];
        if peer.recovery_choice_armed {
            choice_rows.push(
                text("Erase armed: local captures, tasks, collections, sync log, and pairings are permanently deleted · press erase again to confirm, or Cancel.")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.error))
                    .width(Length::Fill)
                    .into(),
            );
        }
        choice_rows.push(
            Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Execute,
                    if peer.recovery_choice_in_progress {
                        "Merging…"
                    } else {
                        "Merge & adopt"
                    },
                    if peer.recovery_choice_in_progress {
                        None
                    } else {
                        Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncRecoveryMergeRequested,
                        ))
                    },
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Destructive,
                    if peer.recovery_choice_armed {
                        "Erase & adopt — confirm erase"
                    } else {
                        "Erase & adopt"
                    },
                    if peer.recovery_choice_in_progress {
                        None
                    } else {
                        Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncRecoveryEraseRequested,
                        ))
                    },
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Cancel",
                    if peer.recovery_choice_in_progress {
                        None
                    } else {
                        Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncRecoveryChoiceCancelled,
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
        recovery_rows.push(
            container(
                container(Column::with_children(choice_rows).spacing(spacing::SM))
                    .padding(spacing::MD)
                    .width(Length::Fill)
                    .style(styles::adw_inset_panel_style(mode)),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }

    // Rotate: two-step confirm with the honest caveat (ADR-0110 invariant 3).
    if peer.recovery_rotate_armed && !peer.recovery_rotate_in_progress {
        recovery_rows.push(
            container(confirmation_banner(
                mode,
                "Rotate key?",
                "Creates a fresh vault key, re-seals this device's sync log, and unpairs other devices. Earlier sync events remain readable under the old key.",
                "Rotate key",
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRotateRequested),
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRotateCancelled),
            ))
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    } else {
        recovery_rows.push(adw::action_row(
            mode,
            "Rotate key",
            Some("Create a new key and unpair other devices.".into()),
            None,
            Some(
                action_button(
                    mode,
                    ButtonVariant::Secondary,
                    if peer.recovery_rotate_in_progress {
                        "Rotating…"
                    } else {
                        "Rotate"
                    },
                    if recovery_busy {
                        None
                    } else {
                        Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncRecoveryRotateRequested,
                        ))
                    },
                )
                .into(),
            ),
        ));
    }
    if peer.recovery_rotate_in_progress {
        recovery_rows.push(
            container(busy_line(mode, "Rotating the vault key…"))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
        );
    }

    let recovery_group = adw::preferences_group(mode, "Vault key", None, None, recovery_rows);

    let cards: Vec<Element<'a, AppMessage>> =
        vec![paired_group, options_group, recovery_group, network_group];

    Column::with_children(cards)
        .spacing(spacing::LG)
        .width(Length::Fill)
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
            state.peer_sync.pair_section_expanded = true;
            state.peer_sync.details_expanded = true;
            // ADR-0110 recovery states: export sheet, restore sheet, pending
            // choice, and rotate confirm — constructed in every theme.
            state.peer_sync.recovery_export_path = Some("/tmp/x/.essencia-key".to_owned());
            state.peer_sync.recovery_passphrase = "Tr0ub4dor&3-morning".to_owned();
            state.peer_sync.recovery_confirm = "Tr0ub4dor&3-morning".to_owned();
            state.peer_sync.recovery_notice = Some("wrote .essencia-key to /tmp/x".to_owned());
            let _ = settings(&state);
            state.peer_sync.recovery_export_in_progress = true;
            let _ = settings(&state);
            state.peer_sync.recovery_export_in_progress = false;
            state.peer_sync.recovery_restore_path = Some("/tmp/k/.essencia-key".to_owned());
            state.peer_sync.recovery_restore_in_progress = true;
            let _ = settings(&state);
            state.peer_sync.recovery_restore_in_progress = false;
            state.peer_sync.recovery_restore_path = None;
            state.peer_sync.recovery_restore_choice = Some(crate::app::PeerSyncRestoreChoice {
                source_device: "b1b2b3b4b5b6b7b8".to_owned(),
                created_at: "2026-12-28T00:00:00Z".to_owned(),
                sealed_events: 4,
            });
            state.peer_sync.recovery_choice_armed = true;
            let _ = settings(&state);
            state.peer_sync.recovery_choice_armed = false;
            state.peer_sync.recovery_restore_choice = None;
            state.peer_sync.recovery_rotate_armed = true;
            state.peer_sync.recovery_rotate_in_progress = true;
            let _ = settings(&state);
            state.peer_sync.recovery_rotate_armed = false;
            state.peer_sync.recovery_rotate_in_progress = false;
            state.peer_sync.recovery_export_path = None;
            state.peer_sync.recovery_passphrase = String::new();
            state.peer_sync.recovery_confirm = String::new();
            state.peer_sync.recovery_notice = None;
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

    #[test]
    fn last_sync_copy_formats_calm_summary_and_stamp() {
        let mut last = PeerSyncLastSync {
            summary: "LAN listener session: 0 sent · 0 applied · 0 blob(s) sent · 0 received"
                .to_owned(),
            applied: 0,
            sent: 0,
            blobs_sent: 0,
            blobs_received: 0,
            at: "2026-12-13T10:00:00".to_owned(),
        };
        assert_eq!(format_last_sync_summary(&last), "Up to date");
        assert_eq!(format_last_sync_stamp(&last.at), "2026-12-13 10:00");

        last.applied = 1;
        last.sent = 0;
        assert_eq!(format_last_sync_summary(&last), "Synced · 1 update");

        last.applied = 0;
        last.blobs_sent = 1;
        assert_eq!(format_last_sync_summary(&last), "Synced · 1 file");

        last.applied = 1;
        last.blobs_sent = 1;
        assert_eq!(format_last_sync_summary(&last), "Synced · 1 update, 1 file");

        last.applied = 1;
        last.sent = 1;
        last.blobs_sent = 2;
        last.blobs_received = 1;
        assert_eq!(
            format_last_sync_summary(&last),
            "Synced · 2 updates, 3 files"
        );

        last.applied = 2;
        last.sent = 3;
        last.blobs_sent = 0;
        last.blobs_received = 0;
        assert_eq!(format_last_sync_summary(&last), "Synced · 5 updates");

        last.blobs_sent = 1;
        last.blobs_received = 1;
        assert_eq!(
            format_last_sync_summary(&last),
            "Synced · 5 updates, 2 files"
        );

        last.applied = 0;
        last.sent = 0;
        last.blobs_sent = 3;
        last.blobs_received = 1;
        assert_eq!(format_last_sync_summary(&last), "Synced · 4 files");
        assert_eq!(
            format_last_sync_stamp("2026-12-13 10:00:00"),
            "2026-12-13 10:00"
        );
    }
}
