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

use crate::app::{AppMessage, AppState, McpAuthState, McpMessage};
use crate::ui::components::controls::{
    ButtonVariant, InputExtras, action_button, labeled_input_advanced,
};
use crate::ui::components::feedback::{ai_processing_badge, copyable_error_banner};
use crate::ui::components::surfaces::{divider_subtle, surface_panel};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use crate::ui::views::meta_pair;
use iced::widget::{Column, Row, container, text};
use iced::{Alignment, Element, Length};

use super::card_title;

pub(super) fn mcp_connection_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let mut body: Vec<Element<'a, AppMessage>> = vec![
        card_title(mode, "Essential MCP"),
        meta_pair(
            mode,
            "MODE".to_owned(),
            state.sync_status.mode_label.to_owned(),
        )
        .into(),
        text(state.sync_status.note.to_owned())
            .font(UI_FONT)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
    ];

    if let Some(err) = &state.mcp_error {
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
                Some(AppMessage::Mcp(McpMessage::McpDismissError)),
            )
            .into(),
        );
    }

    match &state.mcp_auth {
        McpAuthState::Disconnected => {
            body.push(
                text("Connect via OAuth 2.1 PKCE (mcp.nothing.tech) to prioritize live Essential recordings, notes, and confirmed todos. Tokens stay in your OS keyring.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into(),
            );
            body.push(
                Row::with_children(vec![
                    action_button(
                        mode,
                        ButtonVariant::Primary,
                        "Connect Essential MCP",
                        Some(AppMessage::Mcp(McpMessage::McpConnectBrowser)),
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Secondary,
                        "Manual OAuth URL",
                        Some(AppMessage::Mcp(McpMessage::McpConnectManual)),
                    )
                    .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .into(),
            );
        }
        McpAuthState::StartingOAuth => {
            body.push(
                text("Discovering mcp.nothing.tech metadata & registering public PKCE client…")
                    .font(MONO_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into(),
            );
            body.push(
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Cancel",
                    Some(AppMessage::Mcp(McpMessage::McpCancelAuth)),
                )
                .into(),
            );
        }
        McpAuthState::AwaitingCallback {
            auth_url,
            redirect_uri,
            loopback_active,
        } => {
            let status_hint = if *loopback_active {
                format!(
                    "Browser opened · listening on {redirect_uri}. If you authorized from another device, paste the callback URL below."
                )
            } else {
                "Open the authorization URL below, approve scopes, then paste the redirected callback URL."
                    .to_owned()
            };
            body.push(
                text(status_hint)
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into(),
            );
            body.push(
                container(labeled_input_advanced(
                    mode,
                    "AUTHORIZATION URL (COPY IF NEEDED)",
                    "",
                    auth_url,
                    |_| AppMessage::Mcp(McpMessage::McpDismissError),
                    InputExtras {
                        hint: None,
                        mono: true,
                        id: None,
                        on_submit: None,
                    },
                ))
                .width(Length::Fill)
                .into(),
            );
            body.push(
                container(labeled_input_advanced(
                    mode,
                    "CALLBACK URL",
                    "http://127.0.0.1:49152/callback?code=...&state=...",
                    &state.mcp_callback_draft,
                    |draft| AppMessage::Mcp(McpMessage::McpCallbackDraftChanged(draft)),
                    InputExtras {
                        hint: None,
                        mono: true,
                        id: None,
                        on_submit: Some(AppMessage::Mcp(McpMessage::McpSubmitManualCallback)),
                    },
                ))
                .width(Length::Fill)
                .into(),
            );
            body.push(
                Row::with_children(vec![
                    action_button(
                        mode,
                        ButtonVariant::Primary,
                        "Complete sign-in",
                        if state.mcp_callback_draft.trim().is_empty() {
                            None
                        } else {
                            Some(AppMessage::Mcp(McpMessage::McpSubmitManualCallback))
                        },
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Cancel",
                        Some(AppMessage::Mcp(McpMessage::McpCancelAuth)),
                    )
                    .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .into(),
            );
        }
        McpAuthState::ExchangingCode => {
            body.push(ai_processing_badge(mode, "EXCHANGING CODE"));
            body.push(
                text("Exchanging OAuth code, saving tokens to OS keyring, and syncing Essential Space…")
                    .font(MONO_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into(),
            );
        }
        McpAuthState::Syncing => {
            body.push(ai_processing_badge(mode, "SYNCING"));
            body.push(
                text("Syncing live recordings, notes, and confirmed todos from Essential MCP…")
                    .font(MONO_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into(),
            );
        }
        McpAuthState::Connected {
            server_label,
            granted_scopes,
            health_note,
        } => {
            let scopes_line = if granted_scopes.is_empty() {
                "__default__ only".to_owned()
            } else {
                granted_scopes.join(" · ")
            };
            body.push(meta_pair(mode, "SERVER".to_owned(), server_label.clone()).into());
            body.push(meta_pair(mode, "GRANTED SCOPES".to_owned(), scopes_line).into());
            let caps = state.sync_status.capabilities;
            let todo_caps = match (
                caps.can_read_todos,
                caps.can_write_todos,
                caps.can_delete_todos,
            ) {
                (true, true, true) => "read / write / delete",
                (true, true, false) => "read / write",
                (true, false, _) => "read-only",
                (false, _, _) => "not granted",
            };
            body.push(
                meta_pair(
                    mode,
                    "CAPABILITIES".to_owned(),
                    format!("Recordings & notes: read-only · Todos: {todo_caps}"),
                )
                .into(),
            );
            if let Some(note) = health_note {
                body.push(
                    text(note.clone())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_secondary))
                        .width(Length::Fill)
                        .into(),
                );
            }
            body.push(divider_subtle(mode).into());
            body.push(
                Row::with_children(vec![
                    action_button(
                        mode,
                        ButtonVariant::Primary,
                        "Sync now",
                        Some(AppMessage::Mcp(McpMessage::McpSyncRequested)),
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Secondary,
                        "Check health",
                        Some(AppMessage::Mcp(McpMessage::McpCheckHealth)),
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Destructive,
                        "Disconnect",
                        Some(AppMessage::Mcp(McpMessage::McpDisconnect)),
                    )
                    .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .into(),
            );
        }
    }

    let connection_card =
        surface_panel(mode, Column::with_children(body).spacing(spacing::SM)).width(Length::Fill);

    // Second card (Disconnected only): the pending-changes log, split out of
    // the connection card so the Mobile rhythm keeps one subject per card.
    let mut cards: Vec<Element<'a, AppMessage>> = vec![connection_card.into()];
    if matches!(state.mcp_auth, McpAuthState::Disconnected) {
        let mut pending_body: Vec<Element<'a, AppMessage>> = vec![
            Row::with_children(vec![
                card_title(mode, "Pending local changes"),
                text(state.pending_changes.len().to_string())
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_secondary))
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .into(),
        ];
        if state.pending_changes.is_empty() {
            pending_body.push(
                text("No local changes recorded yet.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill)
                    .into(),
            );
        } else {
            pending_body.push(divider_subtle(mode).into());
            pending_body.extend(state.pending_changes.iter().map(|change| {
                meta_pair(
                    mode,
                    format!("#{} · {}", change.seq, change.kind),
                    change.summary.clone(),
                )
                .into()
            }));
        }
        cards.push(
            surface_panel(
                mode,
                Column::with_children(pending_body).spacing(spacing::SM),
            )
            .width(Length::Fill)
            .into(),
        );
    }

    Column::with_children(cards).spacing(spacing::MD).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{CaptureMessage, ThemeMode, boot_with_theme, update};
    use crate::ui::views::settings::settings;
    #[test]
    fn settings_mcp_section_constructs_with_and_without_pending_changes() {
        let mut state = boot_with_theme(ThemeMode::Light);
        let _ = settings(&state);
        let task_id = state.tasks[0].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleTaskComplete(task_id)),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::CaptureClipboard),
        );
        let _ = settings(&state);
        update(&mut state, AppMessage::ResetMockData);
        let _ = settings(&state);
    }

    #[test]
    fn settings_constructs_across_all_mcp_auth_states() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            for auth in [
                McpAuthState::Disconnected,
                McpAuthState::StartingOAuth,
                McpAuthState::AwaitingCallback {
                    auth_url: "https://mcp.nothing.tech/oauth2/authorize?client_id=test".to_owned(),
                    redirect_uri: "http://127.0.0.1:49152/callback".to_owned(),
                    loopback_active: true,
                },
                McpAuthState::ExchangingCode,
                McpAuthState::Syncing,
                McpAuthState::Connected {
                    server_label: "Essential 1.0".to_owned(),
                    granted_scopes: vec!["records_read".to_owned(), "todos_write".to_owned()],
                    health_note: Some("Essential MCP reachable".to_owned()),
                },
            ] {
                state.mcp_auth = auth;
                let _ = settings(&state);
            }
        }
    }
}
