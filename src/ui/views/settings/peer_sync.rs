//! Settings → Sync tab organized into calm, progressively disclosed cards:
//! 1. Paired devices (top status card with mascot empty state + primary CTA)
//! 2. Pair a device (shown only when opened via the Pair a device button or conflict)
//! 3. Sync options (LAN listener, media sync, and opt-in relay switches)
//! 4. Device & network details (collapsible identity + Linux firewall helper)

use crate::app::{AppMessage, AppState, PeerSyncMessage, PeerSyncSection, ThemeMode};
use crate::ui::components::controls::{
    ButtonVariant, InputExtras, action_button, chip, labeled_input_advanced, pill_toggle_switch,
    svg_icon,
};
use crate::ui::components::feedback::{
    ai_processing_badge, compact_copy_icon_button, confirmation_banner, copyable_error_banner,
    empty_state_with_mascot,
};
use crate::ui::components::surfaces::{divider_subtle, surface_raised_panel};
use crate::ui::icons::{PicaPose, UiIcon};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use crate::ui::views::{meta_pair, section_label};
use iced::widget::{Column, Row, container, svg, svg::Handle as SvgHandle, text};
use iced::{Alignment, Element, Length};

use super::{
    busy_line, card_description, card_title, collapsible_card_header, setting_row, settings_card,
    settings_card_header,
};

const QR_SIZE: f32 = 160.0;

/// Label/description left column paired with a right-aligned toggle switch.
fn sync_toggle_row<'a>(
    mode: ThemeMode,
    title: &'static str,
    description: Option<&'static str>,
    checked: bool,
    on_toggle: impl Fn(bool) -> AppMessage + 'a,
) -> Element<'a, AppMessage> {
    setting_row(
        mode,
        title,
        description,
        pill_toggle_switch(mode, checked, on_toggle),
    )
}

/// Aligned label/mono-value row for `Device & network details`.
fn detail_row<'a>(mode: ThemeMode, label: &'static str, value: String) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    Row::with_children(vec![
        text(label)
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fixed(112.0))
            .into(),
        text(value)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_primary))
            .wrapping(iced::widget::text::Wrapping::Glyph)
            .width(Length::Fill)
            .into(),
    ])
    .align_y(Alignment::Start)
    .spacing(spacing::MD)
    .width(Length::Fill)
    .into()
}

/// Settled-form wrapper defaulting `mascot_frame` to `0`.
#[allow(dead_code)]
pub(super) fn peer_sync_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    peer_sync_section_with_mascot(state, 0)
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

    let status_chip_label = if peer.syncing {
        "Syncing…".to_owned()
    } else if peer.paired_devices.is_empty() {
        "Not paired".to_owned()
    } else {
        format!("{} paired", peer.paired_devices.len())
    };
    let status_chip = chip(mode, status_chip_label, peer.syncing);

    // Card 1 — Paired devices (top card: calm status + primary actions).
    let mut paired_body: Vec<Element<'a, AppMessage>> = vec![settings_card_header(
        mode,
        "Paired devices",
        Some(status_chip),
    )];

    if let Some(err) = &peer.error {
        paired_body.push(copyable_error_banner(
            mode,
            err,
            AppMessage::CopyToClipboard(err.clone()),
        ));
        paired_body.push(
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Dismiss error",
                Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError)),
            )
            .into(),
        );
    }

    if peer.paired_devices.is_empty() {
        paired_body.push(empty_state_with_mascot(
            mode,
            PicaPose::Sync,
            mascot_frame,
            "No paired devices",
            "Pair a device to sync encrypted notes.",
            None,
        ));
    } else {
        for (idx, device) in peer.paired_devices.iter().enumerate() {
            if idx > 0 {
                paired_body.push(divider_subtle(mode).into());
            }
            let detail: Vec<Element<'a, AppMessage>> = vec![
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
        Row::with_children(vec![
            action_button(
                mode,
                if peer.paired_devices.is_empty() {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                },
                "Pair a device",
                Some(AppMessage::PeerSync(PeerSyncMessage::ToggleSection(
                    PeerSyncSection::PairDevice,
                ))),
            )
            .into(),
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
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .wrap()
        .into(),
    );

    if peer.loading {
        paired_body.push(busy_line(mode, "Loading sync info…"));
    } else if peer.syncing {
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
                compact_copy_icon_button(
                    mode,
                    pack,
                    Some(AppMessage::CopyToClipboard(format!(
                        "{} ({})",
                        last.summary, last.at
                    ))),
                ),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .into(),
        );
    }

    let paired_card = settings_card(
        mode,
        Column::with_children(paired_body).spacing(spacing::SM),
    );

    // Card 2 — Pair a device (only shown when opened or resolving a conflict,
    // avoiding a stacked duplicate "Pair a device" header beside Card 1).
    let pair_expanded = peer.pair_section_expanded || peer.vault_conflict.is_some();
    let mut pair_body: Vec<Element<'a, AppMessage>> = vec![collapsible_card_header(
        mode,
        pack,
        "Pair a device",
        Some("QR code or ESSA2 pairing code".to_owned()),
        None,
        pair_expanded,
        AppMessage::PeerSync(PeerSyncMessage::ToggleSection(PeerSyncSection::PairDevice)),
    )];

    if pair_expanded {
        pair_body.push(divider_subtle(mode).into());
        pair_body.push(card_description(
            mode,
            "Pairing codes carry your vault key. Share only with trusted devices.",
        ));
        if peer.pairing_code.is_empty() {
            pair_body.push(
                text("Pairing code loads with this device's sync identity.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill)
                    .into(),
            );
        } else {
            if !peer.pairing_qr_svg.is_empty() {
                // Keep QR un-tinted so dark-on-light modules remain scannable.
                pair_body.push(
                    container(
                        svg(SvgHandle::from_memory(peer.pairing_qr_svg.clone()))
                            .width(Length::Fixed(QR_SIZE))
                            .height(Length::Fixed(QR_SIZE)),
                    )
                    .width(Length::Fill)
                    .center_x(Length::Fill)
                    .into(),
                );
            }
            let code_row = surface_raised_panel(
                mode,
                Row::with_children(vec![
                    text(peer.pairing_code.clone())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_primary))
                        .wrapping(iced::widget::text::Wrapping::Glyph)
                        .width(Length::Fill)
                        .into(),
                    compact_copy_icon_button(
                        mode,
                        pack,
                        Some(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncCopyCodeRequested,
                        )),
                    ),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .width(Length::Fill),
            )
            .padding([spacing::XS, spacing::SM])
            .width(Length::Fill)
            .clip(true);
            pair_body.push(code_row.into());
        }

        pair_body.push(divider_subtle(mode).into());
        let conflict_open = peer.vault_conflict.is_some();
        pair_body.push(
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
        );
        pair_body.push(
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
    }

    let pair_device_card =
        settings_card(mode, Column::with_children(pair_body).spacing(spacing::SM));

    // Card 3 — Sync options: 4 right-aligned switches separated by hairlines.
    let mut options_body: Vec<Element<'a, AppMessage>> = vec![
        settings_card_header(mode, "Sync options", None),
        sync_toggle_row(
            mode,
            "Listen on LAN",
            Some("Sync automatically on LAN while open."),
            peer.lan_listening,
            |_on| AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenToggleRequested),
        ),
    ];
    if peer.lan_listen_pending {
        options_body.push(busy_line(mode, "Updating the LAN listener…"));
    }
    options_body.push(divider_subtle(mode).into());
    options_body.push(sync_toggle_row(
        mode,
        "Sync pictures",
        None,
        peer.sync_images,
        |on| AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncImagesToggled(on)),
    ));
    options_body.push(divider_subtle(mode).into());
    options_body.push(sync_toggle_row(
        mode,
        "Sync voice memos",
        None,
        peer.sync_audio,
        |on| AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncAudioToggled(on)),
    ));
    options_body.push(divider_subtle(mode).into());
    options_body.push(sync_toggle_row(
        mode,
        "Allow relay (VPN & 5G)",
        Some("Encrypted relay for VPN or mobile data."),
        peer.allow_relay,
        |on| AppMessage::PeerSync(PeerSyncMessage::PeerSyncAllowRelayToggled(on)),
    ));
    let options_card = settings_card(
        mode,
        Column::with_children(options_body).spacing(spacing::SM),
    );

    // Card 4 — Device & network details (collapsed by default).
    let details_expanded =
        peer.details_expanded || peer.lan_firewall_applying || peer.lan_firewall_feedback.is_some();
    let details_trailing = if !peer.device_id.is_empty() {
        let short: String = peer.device_id.chars().take(8).collect();
        Some(short)
    } else {
        Some(peer.lan_firewall.kind.label().to_owned())
    };
    let mut details_body: Vec<Element<'a, AppMessage>> = vec![collapsible_card_header(
        mode,
        pack,
        "Device & network details",
        None,
        details_trailing,
        details_expanded,
        AppMessage::PeerSync(PeerSyncMessage::ToggleSection(PeerSyncSection::Details)),
    )];

    if details_expanded {
        details_body.push(divider_subtle(mode).into());
        details_body.push(section_label(mode, "THIS DEVICE"));
        details_body.push(detail_row(
            mode,
            "Device ID",
            if peer.device_id.is_empty() {
                "not loaded yet".to_owned()
            } else {
                peer.device_id.clone()
            },
        ));
        details_body.push(detail_row(
            mode,
            "Fingerprint",
            if peer.fingerprint.is_empty() {
                "not loaded yet".to_owned()
            } else {
                peer.fingerprint.clone()
            },
        ));
        details_body.push(detail_row(
            mode,
            "Node ID",
            peer.node_id
                .clone()
                .unwrap_or_else(|| "not loaded yet".to_owned()),
        ));
        details_body.push(detail_row(
            mode,
            "Sealed events",
            peer.sealed_event_count.to_string(),
        ));
        if let Some(notice) = &peer.vault_notice {
            details_body.push(
                text(notice.clone())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into(),
            );
        }

        details_body.push(divider_subtle(mode).into());
        details_body.push(section_label(mode, "LAN FIREWALL (LINUX)"));
        details_body.push(card_description(
            mode,
            "Allow LAN UDP traffic through your system firewall.",
        ));
        details_body.push(detail_row(
            mode,
            "Firewall",
            peer.lan_firewall.kind.label().to_owned(),
        ));
        details_body.push(detail_row(
            mode,
            "LAN subnet",
            peer.lan_firewall
                .lan_cidr
                .clone()
                .unwrap_or_else(|| "not detected".to_owned()),
        ));
        if !peer.lan_firewall.detail.is_empty() {
            details_body.push(
                text(peer.lan_firewall.detail.clone())
                    .font(UI_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill)
                    .into(),
            );
        }
        if let Some(preview) = &peer.lan_firewall.command_preview {
            let can_copy = !preview.trim().is_empty();
            details_body.push(
                surface_raised_panel(
                    mode,
                    Row::with_children(vec![
                        text(preview.clone())
                            .font(MONO_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_primary))
                            .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                            .width(Length::Fill)
                            .into(),
                        compact_copy_icon_button(
                            mode,
                            pack,
                            can_copy.then_some(AppMessage::PeerSync(
                                PeerSyncMessage::PeerSyncCopyLanFirewallCommandRequested,
                            )),
                        ),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::SM)
                    .width(Length::Fill),
                )
                .padding([spacing::XS, spacing::SM])
                .width(Length::Fill)
                .into(),
            );
        }
        if peer.lan_firewall_applying {
            details_body.push(ai_processing_badge(mode, "ALLOWING LAN SYNC"));
        }
        details_body.push(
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
            details_body.push(
                text("Copied — paste into a terminal if no authorization prompt appears.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into(),
            );
        }
        if let Some(feedback) = &peer.lan_firewall_feedback {
            details_body.push(
                text(feedback.clone())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into(),
            );
        }
    }

    let details_card = settings_card(
        mode,
        Column::with_children(details_body).spacing(spacing::SM),
    );

    let mut cards: Vec<Element<'a, AppMessage>> = vec![paired_card.into()];
    if pair_expanded {
        cards.push(pair_device_card.into());
    }
    cards.push(options_card.into());
    cards.push(details_card.into());

    Column::with_children(cards).spacing(spacing::MD).into()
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
