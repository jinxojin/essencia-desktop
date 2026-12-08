//! Settings destination (Task 4D; split out of `secondary` in Task 4I-2):
//! appearance, local SQLite storage (location, persistence error, Clear
//! workspace), MCP connection/sync status (bound to `state.sync_status`),
//! quiet dev load-state previews, and the about note. All load-state preview
//! controls live here — never in the headers of the main views. Styling is
//! delegated to Layer 2 primitives and `styles::*` — no inline style closures.
//! The Dark mode and nested Extra Dark (OLED) switches and the Reduce motion
//! switch are spring-animated pills driven by `MotionState::theme_toggle` /
//! `extra_dark_toggle` / `reduced_motion_toggle`.

use crate::app::{AiConfigData, AppMessage, AppState, McpAuthState, ThemeMode, ViewLoadState};
use crate::ui::components::controls::{
    ButtonVariant, InputExtras, action_button, animated_toggle_switch,
    animated_toggle_switch_inert, labeled_input_advanced,
};
use crate::ui::components::feedback::{ai_processing_badge, error_banner};
use crate::ui::components::surfaces::{divider_subtle, surface_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::{Column, Row, column, container, text};
use iced::{Alignment, Element, Length, Padding};

use super::{meta_pair, scroll_body, section_label};

/// Local SQLite + FTS5 storage section embedded inside Settings (Phase 5E):
/// the active database location plus the persistence error banner (with its
/// non-destructive dismiss) whenever the store reported a failure.
fn local_storage_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let location = if state.db_location.is_empty() {
        "not opened yet".to_owned()
    } else {
        state.db_location.clone()
    };

    let mut body: Vec<Element<'a, AppMessage>> = vec![
        section_label(mode, "LOCAL STORAGE · SQLITE + FTS5"),
        meta_pair(mode, "DATABASE".to_owned(), location).into(),
        text("Captures, tasks, and collections persist locally; nothing leaves this machine unless Essential MCP is connected.")
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill)
            .into(),
    ];
    if let Some(err) = &state.persistence_error {
        body.push(error_banner(mode, err));
        body.push(
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Dismiss persistence error",
                Some(AppMessage::DismissPersistenceError),
            )
            .into(),
        );
    }

    surface_panel(mode, Column::with_children(body).spacing(spacing::SM))
        .width(Length::Fill)
        .into()
}

/// Local AI section embedded inside Settings (Milestone B2b): editable Gemma
/// 4 E2B / Whisper large-v3-turbo endpoints, the optional `whisper-cli`
/// fallback path, the live health readout (badge while probing), and the
/// `Test local AI` action. Every edit persists via `AiConfigChanged`.
fn local_ai_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let config = &state.ai_config;
    let cli_value = config.whisper_cli_path.as_deref().unwrap_or("");

    let mut body: Vec<Element<'a, AppMessage>> = vec![
        section_label(mode, "LOCAL AI · GEMMA 4 E2B + WHISPER"),
        text("Local-first capture intelligence: Whisper transcribes, Gemma 4 E2B extracts tasks and titles. Nothing leaves this machine.")
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill)
            .into(),
        container(labeled_input_advanced(
            mode,
            "LLM ENDPOINT",
            "http://127.0.0.1:8080/v1",
            &config.llm_base_url,
            |value| AppMessage::AiConfigChanged(AiConfigData {
                llm_base_url: value,
                ..config.clone()
            }),
            InputExtras {
                hint: None,
                mono: true,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
        container(labeled_input_advanced(
            mode,
            "LLM MODEL",
            "gemma-4-e2b",
            &config.llm_model,
            |value| AppMessage::AiConfigChanged(AiConfigData {
                llm_model: value,
                ..config.clone()
            }),
            InputExtras {
                hint: None,
                mono: true,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
        container(labeled_input_advanced(
            mode,
            "WHISPER ENDPOINT",
            "http://127.0.0.1:8178/v1",
            &config.whisper_base_url,
            |value| AppMessage::AiConfigChanged(AiConfigData {
                whisper_base_url: value,
                ..config.clone()
            }),
            InputExtras {
                hint: None,
                mono: true,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
        container(labeled_input_advanced(
            mode,
            "WHISPER MODEL",
            "whisper-large-v3-turbo",
            &config.whisper_model,
            |value| AppMessage::AiConfigChanged(AiConfigData {
                whisper_model: value,
                ..config.clone()
            }),
            InputExtras {
                hint: None,
                mono: true,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
        container(labeled_input_advanced(
            mode,
            "WHISPER CLI PATH (OPTIONAL)",
            "/usr/local/bin/whisper-cli",
            cli_value,
            |value| {
                let path = value.trim().to_owned();
                AppMessage::AiConfigChanged(AiConfigData {
                    whisper_cli_path: (!path.is_empty()).then_some(path),
                    ..config.clone()
                })
            },
            InputExtras {
                hint: None,
                mono: true,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
    ];

    body.push(divider_subtle(mode).into());
    if state.ai_health_checking {
        body.push(ai_processing_badge(mode, "CHECKING LOCAL AI"));
    } else if let Some(health) = &state.ai_health {
        let llm_line = format!(
            "{} · {}",
            if health.llm_ok { "OK" } else { "OFF" },
            health.llm_detail
        );
        let whisper_line = format!(
            "{} · {}",
            if health.whisper_ok { "OK" } else { "OFF" },
            health.whisper_detail
        );
        body.push(meta_pair(mode, "LLM HEALTH".to_owned(), llm_line).into());
        body.push(meta_pair(mode, "WHISPER HEALTH".to_owned(), whisper_line).into());
    } else {
        body.push(
            text("Health not checked yet — run “Test local AI” to probe both endpoints.")
                .font(UI_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        );
    }
    body.push(
        action_button(
            mode,
            ButtonVariant::Execute,
            "Test local AI",
            Some(AppMessage::AiCheckHealthRequested),
        )
        .into(),
    );

    surface_panel(mode, Column::with_children(body).spacing(spacing::SM))
        .width(Length::Fill)
        .into()
}

/// MCP connection & sync section embedded inside Settings.
fn mcp_connection_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let mut body: Vec<Element<'a, AppMessage>> = vec![
        section_label(
            mode,
            format!(
                "MCP CONNECTION · {}",
                state.sync_status.mode_label.to_uppercase()
            ),
        ),
        text(state.sync_status.note.to_owned())
            .font(UI_FONT)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
    ];

    if let Some(err) = &state.mcp_error {
        body.push(error_banner(mode, err));
        body.push(
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Dismiss error",
                Some(AppMessage::McpDismissError),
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
                        ButtonVariant::Execute,
                        "Connect Essential MCP",
                        Some(AppMessage::McpConnectBrowser),
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Secondary,
                        "Manual OAuth URL",
                        Some(AppMessage::McpConnectManual),
                    )
                    .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .into(),
            );
            body.push(divider_subtle(mode).into());

            let mut log_children: Vec<Element<'a, AppMessage>> = vec![section_label(
                mode,
                format!("PENDING LOCAL CHANGES · {}", state.pending_changes.len()),
            )];
            if state.pending_changes.is_empty() {
                log_children.push(
                    text("No local changes recorded yet.")
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_muted))
                        .into(),
                );
            } else {
                log_children.extend(state.pending_changes.iter().map(|change| {
                    meta_pair(
                        mode,
                        format!("#{} · {}", change.seq, change.kind),
                        change.summary.clone(),
                    )
                    .into()
                }));
            }
            body.push(
                Column::with_children(log_children)
                    .spacing(spacing::XS)
                    .into(),
            );
            body.push(divider_subtle(mode).into());
            body.push(
                Row::with_children(vec![
                    action_button(
                        mode,
                        ButtonVariant::Secondary,
                        "Reset sample data",
                        Some(AppMessage::ResetMockData),
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Destructive,
                        "Clear workspace",
                        Some(AppMessage::ClearWorkspace),
                    )
                    .into(),
                    text("Reset restores the pristine local sample space; Clear empties captures, tasks, and collections.")
                        .font(UI_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fill)
                        .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::MD)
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
                    Some(AppMessage::McpCancelAuth),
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
                    |_| AppMessage::McpDismissError,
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
                    AppMessage::McpCallbackDraftChanged,
                    InputExtras {
                        hint: None,
                        mono: true,
                        id: None,
                        on_submit: Some(AppMessage::McpSubmitManualCallback),
                    },
                ))
                .width(Length::Fill)
                .into(),
            );
            body.push(
                Row::with_children(vec![
                    action_button(
                        mode,
                        ButtonVariant::Execute,
                        "Complete sign-in",
                        if state.mcp_callback_draft.trim().is_empty() {
                            None
                        } else {
                            Some(AppMessage::McpSubmitManualCallback)
                        },
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Cancel",
                        Some(AppMessage::McpCancelAuth),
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
                        ButtonVariant::Execute,
                        "Sync now",
                        Some(AppMessage::McpSyncRequested),
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Secondary,
                        "Check health",
                        Some(AppMessage::McpCheckHealth),
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Destructive,
                        "Disconnect",
                        Some(AppMessage::McpDisconnect),
                    )
                    .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .into(),
            );
        }
    }

    surface_panel(mode, Column::with_children(body).spacing(spacing::SM))
        .width(Length::Fill)
        .into()
}

/// Settings: appearance, MCP connection/sync, quiet dev load-state previews,
/// and about note. Settled-form delegation of [`settings_with_motion`].
pub fn settings(state: &AppState) -> Element<'_, AppMessage> {
    settings_with_motion(state, &MotionState::from_state(state))
}

/// Labelled spring-animated pill row (used by Dark mode and Reduce motion).
fn animated_switch_row<'a>(
    mode: ThemeMode,
    label: &'static str,
    is_on: bool,
    progress: f32,
    on_toggle: impl Fn(bool) -> AppMessage + 'a,
) -> Row<'a, AppMessage> {
    let tokens = tokens_for(mode);
    Row::with_children(vec![
        text(label)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
        animated_toggle_switch(mode, is_on, progress, on_toggle),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD)
}

/// Settings with spring-animated appearance switches: the Dark mode pill
/// tracks `motion.theme_toggle`, the nested Extra Dark (OLED) pill tracks
/// `motion.extra_dark_toggle` (interactive under Dark mode, dimmed under
/// Light mode), and the Reduce motion pill tracks `motion.reduced_motion_toggle`,
/// all dispatching the exact same app-core messages as before.
pub fn settings_with_motion<'a>(
    state: &'a AppState,
    motion: &MotionState,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    // Nested under Dark mode: interactive while a dark tier is active;
    // while Light mode is on the row is inert — the switch renders disabled
    // (0.5 alpha, no press handler) and ToggleExtraDark is never dispatched.
    let extra_switch: Element<'a, AppMessage> = if state.theme.is_dark() {
        animated_toggle_switch(
            mode,
            state.extra_dark_preferred,
            motion.extra_dark_toggle.clamped(),
            |_| AppMessage::ToggleExtraDark,
        )
    } else {
        animated_toggle_switch_inert(
            mode,
            state.extra_dark_preferred,
            motion.extra_dark_toggle.clamped(),
        )
    };
    let extra_label_color = if state.theme.is_dark() {
        parse_hex(tokens.text_primary)
    } else {
        styles::with_alpha(parse_hex(tokens.text_primary), 0.5)
    };
    let extra_dark_slot: Element<'a, AppMessage> = container(
        Row::with_children(vec![
            text("Extra Dark (OLED)")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(extra_label_color)
                .width(Length::Fill)
                .into(),
            extra_switch,
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::MD),
    )
    .padding(Padding {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: spacing::MD,
    })
    .into();

    let appearance = surface_panel(
        mode,
        column![
            section_label(mode, "APPEARANCE"),
            animated_switch_row(
                mode,
                "Dark mode",
                state.theme.is_dark(),
                motion.theme_toggle.clamped(),
                |_| AppMessage::ToggleTheme,
            ),
            extra_dark_slot,
            animated_switch_row(
                mode,
                "Reduce motion",
                state.reduced_motion,
                motion.reduced_motion_toggle.clamped(),
                |_| AppMessage::ToggleReducedMotion,
            ),
            text(format!(
                "Current theme: {} · {}",
                match state.theme {
                    ThemeMode::Light => "Light",
                    ThemeMode::Dark => "Dark",
                    ThemeMode::ExtraDark => "Extra Dark (OLED)",
                },
                state.status
            ))
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    let previews = surface_panel(
        mode,
        column![
            section_label(mode, "PREVIEW LOAD STATES (DEV)"),
            Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Loading",
                    Some(AppMessage::SimulateLoading),
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Empty",
                    Some(AppMessage::SimulateEmpty),
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Error",
                    Some(AppMessage::SimulateError(
                        "simulated preview failure".to_owned(),
                    )),
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Dismiss",
                    Some(AppMessage::DismissError),
                )
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::SM),
            text(
                "Preview buttons affect only the view state; use Reset sample data above to restore the sample space.",
            )
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    let note: Element<'_, AppMessage> = match &state.load_state {
        ViewLoadState::Error(message) => error_banner(mode, message),
        _ => text("").into(),
    };
    let about = surface_panel(
        mode,
        column![
            section_label(mode, "ABOUT"),
            text("Essential Space is a local-first companion: captures, derived tasks, and collections stay on this machine until an MCP server is connected.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
            note,
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    scroll_body(
        column![
            appearance,
            local_storage_section(state),
            local_ai_section(state),
            mcp_connection_section(state),
            previews,
            about
        ]
        .spacing(spacing::MD),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, boot_with_theme, update};

    #[test]
    fn settings_surfaces_db_location_and_persistence_error_with_dismiss() {
        let mut state = boot_with_theme(ThemeMode::Light);
        // Before any load: the section renders the honest "not opened yet"
        // placeholder.
        let _ = settings(&state);
        state.db_location = "in-memory".to_owned();
        let _ = settings(&state);

        state.persistence_error = Some("db locked".to_owned());
        let _ = settings(&state);
        update(&mut state, AppMessage::DismissPersistenceError);
        assert!(state.persistence_error.is_none());
        let _ = settings(&state);

        // Persistence failures from the store render the same banner.
        update(
            &mut state,
            AppMessage::PersistenceFailed("write failed".to_owned()),
        );
        assert_eq!(state.persistence_error.as_deref(), Some("write failed"));
        let _ = settings(&state);
    }

    #[test]
    fn settings_clear_workspace_action_empties_the_local_space() {
        let mut state = boot_with_theme(ThemeMode::Light);
        assert!(!state.captures.is_empty());
        update(&mut state, AppMessage::ClearWorkspace);
        assert!(state.captures.is_empty());
        assert!(state.tasks.is_empty());
        assert!(state.collections.is_empty());
        assert!(state.selected_capture.is_none());
        let _ = settings(&state);
        // Reset restores the sample space afterwards.
        update(&mut state, AppMessage::ResetMockData);
        assert!(!state.captures.is_empty());
        let _ = settings(&state);
    }

    #[test]
    fn settings_mcp_section_constructs_with_and_without_pending_changes() {
        let mut state = boot_with_theme(ThemeMode::Light);
        let _ = settings(&state);
        let task_id = state.tasks[0].id.clone();
        update(&mut state, AppMessage::ToggleTaskComplete(task_id));
        update(&mut state, AppMessage::CaptureClipboard);
        let _ = settings(&state);
        update(&mut state, AppMessage::ResetMockData);
        let _ = settings(&state);
    }

    #[test]
    fn settings_constructs_in_every_load_state() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let _ = settings(&state);
        update(&mut state, AppMessage::SimulateLoading);
        let _ = settings(&state);
        update(&mut state, AppMessage::SimulateError("preview".to_owned()));
        let _ = settings(&state);
        update(&mut state, AppMessage::SimulateEmpty);
        let _ = settings(&state);
        update(&mut state, AppMessage::DismissError);
        let _ = settings(&state);
    }

    #[test]
    fn settings_switches_are_spring_animated_for_theme_and_reduced_motion() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = boot_with_theme(mode);
            let mut motion = MotionState::from_state(&state);
            let _ = settings_with_motion(&state, &motion);

            // Dark mode pill slides along the theme spring mid-flight.
            update(&mut state, AppMessage::ToggleTheme);
            motion.sync_targets(&state);
            motion.tick_dt(1.0 / 60.0);
            assert!(motion.theme_toggle.is_animating());
            let _ = settings_with_motion(&state, &motion);

            // Reduce motion pill animates, and enabling it snaps everything.
            update(&mut state, AppMessage::ToggleReducedMotion);
            motion.sync_targets(&state);
            assert!(state.reduced_motion);
            assert!(!motion.is_animating(), "reduced motion snaps all pills");
            assert_eq!(motion.reduced_motion_toggle.value(), 1.0);
            let _ = settings_with_motion(&state, &motion);

            // Settled endpoints rebuild the static layout exactly.
            update(&mut state, AppMessage::ToggleReducedMotion);
            motion.sync_targets(&state);
            for _ in 0..600 {
                motion.tick_dt(1.0 / 60.0);
            }
            assert!(!motion.is_animating());
            let _ = settings_with_motion(&state, &motion);
        }
    }

    #[test]
    fn nested_extra_dark_switch_is_spring_animated_and_inert_in_light() {
        // Under Dark mode the nested switch drives its own spring.
        let mut state = boot_with_theme(ThemeMode::Dark);
        let mut motion = MotionState::from_state(&state);
        let _ = settings_with_motion(&state, &motion);
        update(&mut state, AppMessage::ToggleExtraDark);
        motion.sync_targets(&state);
        assert_eq!(state.theme, ThemeMode::ExtraDark);
        assert_eq!(motion.theme_toggle.target(), 1.0);
        assert_eq!(motion.extra_dark_toggle.target(), 1.0);
        motion.tick_dt(1.0 / 60.0);
        assert!(motion.extra_dark_toggle.is_animating());
        let _ = settings_with_motion(&state, &motion);
        for _ in 0..600 {
            motion.tick_dt(1.0 / 60.0);
        }
        assert_eq!(motion.extra_dark_toggle.value(), 1.0);

        // Under Light mode the row is inert: the preference moves, the
        // theme never flips dark, and the view still constructs dimmed.
        let mut light = boot_with_theme(ThemeMode::Light);
        let mut light_motion = MotionState::from_state(&light);
        update(&mut light, AppMessage::ToggleExtraDark);
        light_motion.sync_targets(&light);
        assert_eq!(light.theme, ThemeMode::Light);
        assert!(light.extra_dark_preferred);
        let _ = settings_with_motion(&light, &light_motion);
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
