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

use crate::app::ipc_runtime::global_compositor_snippet;
use crate::app::{
    AiConfigData, AiRuntimeMode, AppMessage, AppState, ComputeTarget, EngineRunState, GgufKindData,
    GlobalHotkeyAction, GlobalHotkeyBackend, HotkeyAction, ManagedAiConfigData, McpAuthState,
    ModelPreset, PresetStatusSummary, SettingsTab, ThemeMode, ViewLoadState, WorkspaceView,
};
use crate::ui::components::controls::{
    ButtonVariant, InputExtras, action_button, animated_toggle_switch,
    animated_toggle_switch_inert, clickable_chip, expand_collapse_button, labeled_input_advanced,
    toggle_switch,
};
use crate::ui::components::feedback::{
    ai_processing_badge, compact_copy_button, copyable_error_banner,
};
use crate::ui::components::surfaces::{
    divider_subtle, keycap, keycap_button, list_row_button, surface_panel,
};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::{
    Column, Row, Space, column, container, row, svg, svg::Handle as SvgHandle, text,
};
use iced::{Alignment, Element, Length};
use std::path::Path;

use super::{SIDEBAR_NAV_VIEWS, meta_pair, scroll_body, section_label, view_label};

/// Detail-card section title (Mobile's `SettingsCardTitle`,
/// `SettingsParts.kt`): sentence-case, body SemiBold on `text_primary`. Every
/// Settings card leads with this instead of an ALL-CAPS `section_label`.
fn card_title<'a>(mode: ThemeMode, title: &'static str) -> Element<'a, AppMessage> {
    text(title)
        .font(UI_FONT_SEMIBOLD)
        .size(typography::BODY)
        .color(parse_hex(tokens_for(mode).text_primary))
        .width(Length::Fill)
        .into()
}

/// Detail-card supporting copy (Mobile's `SettingsCardDescription`): full
/// width under the card title in `text_secondary`.
fn card_description<'a>(mode: ThemeMode, body: &'static str) -> Element<'a, AppMessage> {
    text(body)
        .font(UI_FONT)
        .size(typography::SMALL)
        .color(parse_hex(tokens_for(mode).text_secondary))
        .width(Length::Fill)
        .into()
}

/// Plain busy readout while a backup request is in flight. Mobile dropped the
/// yellow pill here (2026-12-15 audit): the disabled controls carry the state,
/// the line only narrates it, and labels never swap.
fn busy_line<'a>(mode: ThemeMode, label: &'static str) -> Element<'a, AppMessage> {
    text(label)
        .font(UI_FONT)
        .size(typography::SMALL)
        .color(parse_hex(tokens_for(mode).text_secondary))
        .width(Length::Fill)
        .into()
}

/// Settings → Storage tab, mirroring Mobile's `SettingsStoragePage.kt` card
/// rhythm: a "On this device" card (database location + persistence error),
/// a "Backup" card (export/import with the media switch), and the Desktop-only
/// "Workspace" card (reset/clear). Every control keeps its exact app-core
/// message.
fn local_storage_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let location = if state.db_location.is_empty() {
        "not opened yet".to_owned()
    } else {
        state.db_location.clone()
    };

    // Card 1 — On this device: the active database location plus the
    // persistence error banner (with its non-destructive dismiss) whenever
    // the store reported a failure.
    let mut device_body: Vec<Element<'a, AppMessage>> = vec![
        card_title(mode, "On this device"),
        card_description(
            mode,
            "Captures, tasks, and collections persist locally; nothing leaves this machine unless Essential MCP is connected.",
        ),
        divider_subtle(mode).into(),
        meta_pair(mode, "Database".to_owned(), location).into(),
    ];
    if let Some(err) = &state.persistence_error {
        device_body.push(copyable_error_banner(
            mode,
            err,
            AppMessage::CopyToClipboard(err.clone()),
        ));
        device_body.push(
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Dismiss persistence error",
                Some(AppMessage::DismissPersistenceError),
            )
            .into(),
        );
    }
    let device_card = surface_panel(
        mode,
        Column::with_children(device_body).spacing(spacing::SM),
    )
    .width(Length::Fill);

    // Card 2 — Backup: one title, one description, the media switch, and the
    // export/import actions with their clean status lines.
    let mut backup_body: Vec<Element<'a, AppMessage>> = vec![
        card_title(mode, "Backup"),
        card_description(
            mode,
            "Export every capture (tags, transcripts, links), task, and collection to a timestamped folder with Markdown notes and a lossless backup.json. With media on below, image and voice files ride along under media/ so an import restores them too. Import merges a backup folder back in — newer local changes win, nothing is deleted.",
        ),
    ];
    if state.export_in_progress {
        backup_body.push(busy_line(mode, "Exporting…"));
    }
    if state.import_in_progress {
        backup_body.push(busy_line(mode, "Importing…"));
    }
    backup_body.push(
        toggle_switch(
            mode,
            "Include images and voice",
            state.backup_include_media,
            AppMessage::BackupIncludeMediaToggled,
        )
        .into(),
    );
    backup_body.push(
        text("Copy image and voice files into the backup folder under media/, named by content hash. Off exports text only — imported notes keep transcripts and captions but have no pictures or playable audio.")
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill)
            .into(),
    );
    backup_body.push(
        action_button(
            mode,
            ButtonVariant::Primary,
            "Export backup",
            if state.export_in_progress || state.import_in_progress {
                None
            } else {
                Some(AppMessage::ExportBackupRequested)
            },
        )
        .into(),
    );
    match &state.last_export_result {
        Some(Ok(outcome)) => {
            let path = outcome.folder.clone();
            backup_body.push(
                Row::with_children(vec![
                    text(path.clone())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill)
                        .into(),
                    compact_copy_button(mode, AppMessage::CopyToClipboard(path)),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .into(),
            );
            backup_body.push(
                text(format!(
                    "Media: {} of {} files exported ({} skipped).",
                    outcome.media_exported, outcome.media_referenced, outcome.media_skipped
                ))
                .font(UI_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
            );
        }
        Some(Err(err)) => {
            backup_body.push(copyable_error_banner(
                mode,
                err,
                AppMessage::CopyToClipboard(err.clone()),
            ));
        }
        None => {}
    }
    backup_body.push(divider_subtle(mode).into());
    backup_body.push(
        container(labeled_input_advanced(
            mode,
            "BACKUP FOLDER OR backup.json PATH",
            "/home/user/exports/essencia-backup-20261212-093000",
            state.backup_import_path.as_str(),
            AppMessage::BackupImportPathChanged,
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
    backup_body.push(
        action_button(
            mode,
            ButtonVariant::Secondary,
            "Import backup",
            if state.import_in_progress
                || state.export_in_progress
                || state.backup_import_path.trim().is_empty()
            {
                None
            } else {
                Some(AppMessage::ImportBackupRequested)
            },
        )
        .into(),
    );
    match &state.last_import_result {
        Some(Ok(outcome)) => {
            backup_body.push(
                text(outcome.summary_line())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill)
                    .into(),
            );
        }
        Some(Err(err)) => {
            backup_body.push(copyable_error_banner(
                mode,
                err,
                AppMessage::CopyToClipboard(err.clone()),
            ));
        }
        None => {}
    }
    let backup_card = surface_panel(
        mode,
        Column::with_children(backup_body).spacing(spacing::SM),
    )
    .width(Length::Fill);

    // Card 3 — Workspace (Desktop-only): the reset/clear pair.
    let workspace_card = surface_panel(
        mode,
        column![
            card_title(mode, "Workspace"),
            card_description(
                mode,
                "Reset restores the pristine local sample space; Clear empties local captures, tasks, and collections.",
            ),
            divider_subtle(mode),
            Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Secondary,
                    "Reset sample data",
                    if state.sync_status.connected {
                        None
                    } else {
                        Some(AppMessage::ResetMockData)
                    },
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Destructive,
                    "Clear workspace",
                    if state.sync_status.connected {
                        None
                    } else {
                        Some(AppMessage::ClearWorkspace)
                    },
                )
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::SM),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    column![device_card, backup_card, workspace_card]
        .spacing(spacing::MD)
        .into()
}

/// Keycap copy for workspace navigation, generated from the canonical
/// sidebar nav list so the hotkey reference can never drift from the
/// dynamic `Ctrl/Cmd+1..=N` mapping in [`crate::ui::keyboard`]. Cached in a
/// `OnceLock` so repeated Settings rebuilds never allocate a new keycap.
fn nav_shortcut_keycap() -> &'static str {
    static KEYCAP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEYCAP
        .get_or_init(|| {
            let digits: Vec<String> = (1..=SIDEBAR_NAV_VIEWS.len())
                .map(|n| n.to_string())
                .collect();
            format!("CTRL+{} / ,", digits.join(" / "))
        })
        .as_str()
}

/// Detail copy listing every sidebar destination label (Settings last,
/// reached via `,`), derived from the same canonical list as the keycap.
fn nav_shortcut_detail() -> &'static str {
    static DETAIL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    DETAIL
        .get_or_init(|| {
            let mut names: Vec<&'static str> = SIDEBAR_NAV_VIEWS
                .iter()
                .map(|view| view_label(*view))
                .collect();
            let last = names.pop().unwrap_or("");
            format!(
                "Jump directly to {}, or {}. Press , for {}.",
                names.join(", "),
                last,
                view_label(WorkspaceView::Settings)
            )
        })
        .as_str()
}

/// Scannable, click-to-rebind hotkey settings (customisable hotkeys slice).
/// Each of the six customisable shortcuts renders its live binding as a
/// clickable keycap: pressing the keycap enters rebind mode
/// ([`AppMessage::BeginHotkeyRebind`]), a Command/Alt combo press then saves
/// it via [`AppMessage::CommitHotkeyCandidate`] (validation + conflict copy
/// live in app-core), `Esc` cancels, and Reset restores the bundled
/// defaults. `CTRL+1–N` and `ESC` stay fixed and are rendered read-only.
/// The GLOBAL SHORTCUTS card (ADR-0007 slice 3) upgrades the old static IPC
/// cheat-sheet into an interactive three-tier surface: a live backend badge,
/// Super-combo click-to-rebind keycaps (feedback copy in app-core), Reset,
/// the Wayland portal Configure button, and the live Tier-3 compositor
/// snippet with Copy plus the opt-in Niri Apply.
fn hotkeys_section<'a>(state: &'a AppState, mode: ThemeMode) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let customisable: [(HotkeyAction, &'static str); 6] = [
        (
            HotkeyAction::EssentialKey,
            "Tap opens the Quick Capture text bar; hold records mic + screen, release to transcribe & process.",
        ),
        (
            HotkeyAction::LongVoice,
            "Toggles hands-free recording for meetings and lectures.",
        ),
        (
            HotkeyAction::PasteIntoCapture,
            "Attaches clipboard screenshot or text inside the open capture bar.",
        ),
        (
            HotkeyAction::Search,
            "Opens instant full-text search across captures and tasks.",
        ),
        (
            HotkeyAction::ToggleSidebar,
            "Switches between docked rail and hover-revealed floating drawer.",
        ),
        (HotkeyAction::Settings, "Opens the Settings workspace."),
    ];

    let mut body: Vec<Element<'a, AppMessage>> = vec![
        card_title(mode, "Shortcuts"),
        text("Click a keycap, then press any Ctrl/Cmd or Alt combo to rebind (on macOS, Cmd in place of Ctrl). Esc cancels; plain keys cannot be bound and Ctrl+1–9 stay reserved for workspace navigation.")
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill)
            .into(),
        divider_subtle(mode).into(),
    ];
    for (idx, (action, detail)) in customisable.into_iter().enumerate() {
        if idx > 0 {
            body.push(divider_subtle(mode).into());
        }
        let rebinding = state.rebinding_hotkey == Some(action);
        let keycap_label = if rebinding {
            "PRESS KEYS...".to_owned()
        } else {
            state.hotkey_bindings.combo(action).label()
        };
        body.push(
            Row::with_children(vec![
                keycap_button(
                    mode,
                    keycap_label,
                    Some(AppMessage::BeginHotkeyRebind(action)),
                    rebinding,
                )
                .into(),
                column![
                    text(action.label())
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::BODY)
                        .color(parse_hex(tokens.text_primary)),
                    text(detail)
                        .font(UI_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted)),
                ]
                .spacing(spacing::XS)
                .width(Length::Fill)
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .into(),
        );
    }
    if let Some(feedback) = &state.hotkey_rebind_feedback {
        body.push(
            text(feedback)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.error))
                .width(Length::Fill)
                .into(),
        );
    }
    body.push(divider_subtle(mode).into());
    body.push(
        Row::with_children(vec![
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Reset to defaults",
                Some(AppMessage::ResetHotkeyBindings),
            )
            .into(),
            text("Restores the original bundled shortcut table.")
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

    // Fixed, non-rebindable reference rows (same badge anatomy as before).
    let fixed_rows: [(&'static str, &'static str, &'static str); 2] = [
        (
            nav_shortcut_keycap(),
            "Workspace Navigation",
            nav_shortcut_detail(),
        ),
        (
            "ESC",
            "Dismiss Overlay",
            "Closes active modal, floating sidebar drawer, or detail inspector.",
        ),
    ];
    for (shortcut, title, detail) in fixed_rows.into_iter() {
        body.push(divider_subtle(mode).into());
        body.push(
            Row::with_children(vec![
                container(keycap(mode, shortcut))
                    .width(Length::Fixed(164.0))
                    .into(),
                column![
                    text(title)
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::BODY)
                        .color(parse_hex(tokens.text_primary)),
                    text(detail)
                        .font(UI_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted)),
                ]
                .spacing(spacing::XS)
                .width(Length::Fill)
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .into(),
        );
    }

    // GLOBAL SHORTCUTS card (ADR-0007 slice 3): live runtime badge, the
    // three OS-level actions as click-to-rebind keycaps (the shell captures
    // Super combos through `CommitGlobalHotkeyRebind`), Reset to defaults,
    // and backend-specific affordances — the portal Configure dialog on
    // Tier 2, and the live-generated compositor snippet + Copy plus the
    // opt-in Niri Apply on Tier 3. All feedback copy lives in app-core's
    // `global_hotkey_rebind_feedback`.
    let status = state.global_hotkey_status.clone();
    let global_rows: [(GlobalHotkeyAction, &'static str); 3] = [
        (
            GlobalHotkeyAction::Capture,
            "Global Quick Capture: screen grab + capture bar from any window.",
        ),
        (
            GlobalHotkeyAction::Voice,
            "Toggle hands-free long voice recording from any window.",
        ),
        (
            GlobalHotkeyAction::Search,
            "Open Spotlight search from any window.",
        ),
    ];
    let mut ipc_body: Vec<Element<'a, AppMessage>> = vec![
        card_title(mode, "Global shortcuts"),
        text("Click a keycap, then press a Super combo (Super + Alt/Shift + a letter) to rebind; Esc cancels. Ctrl combos are rejected — the OS runtime cannot express them.")
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill)
            .into(),
        divider_subtle(mode).into(),
        Row::with_children(vec![
            text("Backend")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .into(),
            text(status.summary().to_uppercase())
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill)
                .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::MD)
        .into(),
    ];
    for (idx, (action, detail)) in global_rows.into_iter().enumerate() {
        if idx > 0 {
            ipc_body.push(divider_subtle(mode).into());
        }
        let rebinding = state.rebinding_global_hotkey == Some(action);
        let keycap_label = if rebinding {
            "PRESS KEYS...".to_owned()
        } else {
            state.global_hotkey_bindings.combo(action).label()
        };
        ipc_body.push(
            Row::with_children(vec![
                keycap_button(
                    mode,
                    keycap_label,
                    Some(AppMessage::BeginGlobalHotkeyRebind(action)),
                    rebinding,
                )
                .into(),
                column![
                    text(action.label())
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::BODY)
                        .color(parse_hex(tokens.text_primary)),
                    text(detail)
                        .font(UI_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted)),
                ]
                .spacing(spacing::XS)
                .width(Length::Fill)
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .into(),
        );
    }
    if let Some(feedback) = &state.global_hotkey_rebind_feedback {
        ipc_body.push(
            text(feedback)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.error))
                .width(Length::Fill)
                .into(),
        );
    }
    ipc_body.push(divider_subtle(mode).into());
    ipc_body.push(
        Row::with_children(vec![
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Reset to defaults",
                Some(AppMessage::ResetGlobalHotkeyBindings),
            )
            .into(),
            text("Restores Super+Alt+E (capture), Super+Alt+R (voice), Super+Alt+K (search).")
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
    ipc_body.push(divider_subtle(mode).into());
    match status.backend {
        GlobalHotkeyBackend::Native => ipc_body.push(
            text("Native OS hotkeys are active — saved rebinds register immediately.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        ),
        GlobalHotkeyBackend::WaylandPortal => ipc_body.push(
            Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Secondary,
                    "Configure Global Shortcuts",
                    Some(AppMessage::OpenGlobalShortcutPortal),
                )
                .into(),
                text("Opens the desktop's own GlobalShortcuts dialog — portal-bound shortcuts stay user-owned.")
                    .font(UI_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill)
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .into(),
        ),
        GlobalHotkeyBackend::CompositorConfig => {
            ipc_body.push(
                text("This compositor drives global binds itself — copy the generated lines into its config, or trigger the CLI from any binds you already have.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into(),
            );
            for (label, command) in [
                ("CAPTURE", "essencia --trigger capture"),
                ("VOICE", "essencia --trigger voice"),
                ("SEARCH", "essencia --trigger search"),
            ] {
                ipc_body.push(meta_pair(mode, label.to_owned(), command.to_owned()).into());
            }
            if let Some(snippet) =
                global_compositor_snippet(&status, &state.global_hotkey_bindings)
            {
                ipc_body.push(
                    Row::with_children(vec![
                        text(snippet.clone())
                            .font(MONO_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_primary))
                            .width(Length::Fill)
                            .into(),
                        compact_copy_button(mode, AppMessage::CopyToClipboard(snippet)),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::SM)
                    .into(),
                );
            }
            if status.detail.as_deref() == Some("niri") {
                ipc_body.push(
                    Row::with_children(vec![
                        action_button(
                            mode,
                            ButtonVariant::Secondary,
                            "Apply to ~/.config/niri/config.kdl",
                            Some(AppMessage::ApplyNiriGlobalHotkeys),
                        )
                        .into(),
                        text("Opt-in: replaces the managed block in your Niri config and keeps a .bak backup.")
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
        }
        GlobalHotkeyBackend::Inactive => ipc_body.push(
            text("Detecting the global hotkey backend...")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        ),
    }

    let in_app_card =
        surface_panel(mode, Column::with_children(body).spacing(spacing::SM)).width(Length::Fill);
    let ipc_card = surface_panel(mode, Column::with_children(ipc_body).spacing(spacing::SM))
        .width(Length::Fill);

    column![in_app_card, ipc_card]
        .spacing(spacing::MD)
        .width(Length::Fill)
        .into()
}

/// Height (px) of the Essential Yellow streaming-download bar and the
/// integer `FillPortion` division count used for its fill distribution.
const DOWNLOAD_BAR_HEIGHT: f32 = 7.0;
const DOWNLOAD_BAR_PORTIONS: u16 = 200;

/// Compact one-line label for a managed engine lifecycle state.
fn engine_state_label(engine: &EngineRunState) -> String {
    match engine {
        EngineRunState::Idle => "idle".to_owned(),
        EngineRunState::Starting => "starting".to_owned(),
        EngineRunState::Running { label, ngl } => format!("running · {label} · ngl {ngl}"),
        EngineRunState::Error(message) => format!("error · {message}"),
    }
}

/// Install-status line for a curated preset: `3 / 3 files · ready` when
/// every artifact is present, `0 / 3 files · 4074 MB` when the download
/// is pending.
/// `engine_missing` (the preset bundles Whisper STT but no engine binary
/// was discovered) is surfaced explicitly — `READY (NO WHISPER)` once the
/// files are on disk, `ENGINE MISSING` while the download is pending —
/// because the same Download action then rebuilds the engine in one step.
fn preset_status_line(summary: &PresetStatusSummary, engine_missing: bool) -> String {
    if summary.ready {
        if engine_missing {
            "READY (NO WHISPER)".to_owned()
        } else {
            format!(
                "{} / {} files · ready",
                summary.installed_files, summary.total_files
            )
        }
    } else if engine_missing {
        format!(
            "{} / {} files · {} MB · ENGINE MISSING",
            summary.installed_files, summary.total_files, summary.total_size_mb
        )
    } else {
        format!(
            "{} / {} files · {} MB",
            summary.installed_files, summary.total_files, summary.total_size_mb
        )
    }
}

/// The four curated package tiers, in card order.
const PRESET_TIERS: [ModelPreset; 4] = [
    ModelPreset::Lite,
    ModelPreset::Balanced,
    ModelPreset::Quality,
    ModelPreset::Custom,
];

/// The three inference targets, in pill order (Mobile's Auto / CPU / GPU).
const COMPUTE_OPTIONS: [(ComputeTarget, &str); 3] = [
    (ComputeTarget::Auto, "Auto (Free VRAM)"),
    (ComputeTarget::CpuRam, "CPU / RAM"),
    (ComputeTarget::GpuVram, "GPU VRAM"),
];

/// Hardware-recommendation badge for a pack row: `Some("RECOMMENDED")` only
/// on the tier the live VRAM/RAM probe suggests (`suggested_preset_id`), so
/// the badge can never drift from the probe.
fn preset_recommendation_badge(
    preset: ModelPreset,
    recommended_id: Option<&str>,
) -> Option<&'static str> {
    (recommended_id == Some(preset.id())).then_some("RECOMMENDED")
}

/// Clean Essential Yellow streaming-model download bar: a token-styled track
/// ([`styles::download_progress_track_style`]) hosting a fill portion child
/// ([`styles::download_progress_fill_style`]) sized via `FillPortion` widths
/// — zero layout hacks, zero inline styles, zero shadows.
fn download_progress_bar(mode: ThemeMode, fraction: f32) -> Element<'static, AppMessage> {
    let filled = ((fraction.clamp(0.0, 1.0) * DOWNLOAD_BAR_PORTIONS as f32).round() as u16)
        .min(DOWNLOAD_BAR_PORTIONS);
    let remaining = DOWNLOAD_BAR_PORTIONS - filled;
    let mut children: Vec<Element<'static, AppMessage>> = Vec::new();
    if filled > 0 {
        children.push(
            container(
                Space::new()
                    .width(Length::Fill)
                    .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT)),
            )
            .width(Length::FillPortion(filled))
            .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT))
            .style(styles::download_progress_fill_style(mode))
            .into(),
        );
    }
    if remaining > 0 {
        children.push(
            container(
                Space::new()
                    .width(Length::Fill)
                    .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT)),
            )
            .width(Length::FillPortion(remaining))
            .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT))
            .into(),
        );
    }
    container(Row::with_children(children))
        .width(Length::Fill)
        .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT))
        .style(styles::download_progress_track_style(mode))
        .into()
}

/// One compact mono caption readout line (hardware and engine summaries).
fn mono_line<'a>(value: String, mode: ThemeMode) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    text(value)
        .font(MONO_FONT)
        .size(typography::CAPTION)
        .color(parse_hex(tokens.text_secondary))
        .width(Length::Fill)
        .into()
}

/// `ok` / `missing` for a discovered engine binary.
fn bin_flag(found: bool) -> &'static str {
    if found { "ok" } else { "missing" }
}

/// Compact hardware + engine summary bound to `state.managed_ai_status`: one
/// memory line, the probe's recommended pack, the engine binaries, the live
/// engine states, and the manual re-probe action. Engine errors get a copy
/// button because iced text is not selectable; `None` renders the honest
/// "Probing hardware…" line instead of stale numbers.
fn hardware_summary<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let mut lines: Vec<Element<'a, AppMessage>> = Vec::new();
    match &state.managed_ai_status {
        Some(status) => {
            let snapshot = &status.snapshot;
            let gpu = if snapshot.free_vram_mb >= 1024 {
                format!(
                    "{} · {:.1} GB VRAM free",
                    snapshot.gpu_summary,
                    snapshot.free_vram_mb as f32 / 1024.0
                )
            } else {
                format!(
                    "{} · {} MB VRAM free",
                    snapshot.gpu_summary, snapshot.free_vram_mb
                )
            };
            lines.push(mono_line(
                format!(
                    "RAM {:.1} / {:.1} GB free · {}",
                    snapshot.available_ram_mb as f32 / 1024.0,
                    snapshot.total_ram_mb as f32 / 1024.0,
                    gpu
                ),
                mode,
            ));
            lines.push(mono_line(
                format!(
                    "Recommended {} · {}",
                    ModelPreset::from_id(&snapshot.suggested_preset_id).label(),
                    snapshot.recommendation_reason
                ),
                mode,
            ));
            lines.push(mono_line(
                format!(
                    "Engines llama: {} · whisper: {}",
                    bin_flag(snapshot.llama_bin_found),
                    bin_flag(snapshot.whisper_bin_found)
                ),
                mode,
            ));
            let engine_line = format!(
                "LLM: {} · Whisper: {}",
                engine_state_label(&snapshot.llm_state),
                engine_state_label(&snapshot.whisper_state)
            );
            let engine_error = matches!(snapshot.llm_state, EngineRunState::Error(_))
                || matches!(snapshot.whisper_state, EngineRunState::Error(_));
            let engine_slot: Element<'a, AppMessage> = if engine_error {
                row![
                    mono_line(engine_line.clone(), mode),
                    compact_copy_button(mode, AppMessage::CopyToClipboard(engine_line)),
                ]
                .align_y(Alignment::Center)
                .into()
            } else {
                mono_line(engine_line, mode)
            };
            lines.push(engine_slot);
        }
        None => lines.push(mono_line("Probing hardware…".to_owned(), mode)),
    }
    lines.push(
        action_button(
            mode,
            ButtonVariant::Ghost,
            "Refresh",
            Some(AppMessage::AiRefreshManagedStatus),
        )
        .into(),
    );
    Column::with_children(lines).spacing(spacing::XS).into()
}

/// Card 1 of the Local AI tab (Mobile `SettingsLocalAiPage.kt`'s leading
/// switch card): the `Managed (Auto-Start)` / `External Server` mode
/// switcher, the "Keep AI engine always on" switch with Mobile's copy, the
/// compute-target pills, and the compact hardware summary. Every edit
/// persists through `AiManagedConfigChanged`; styling stays in `styles::*`.
fn runtime_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai;

    let mut mode_chips: Vec<Element<'a, AppMessage>> = Vec::new();
    for (label, target_mode) in [
        ("Managed (Auto-Start)", AiRuntimeMode::Managed),
        ("External Server", AiRuntimeMode::External),
    ] {
        let mut next = managed.clone();
        next.mode = target_mode;
        mode_chips.push(clickable_chip(
            mode,
            label.to_owned(),
            managed.mode == target_mode,
            AppMessage::AiManagedConfigChanged(Box::new(next)),
        ));
    }

    let warm_config = managed.clone();
    let compute_config = managed.clone();

    surface_panel(
        mode,
        column![
            Row::with_children(mode_chips)
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .wrap(),
            divider_subtle(mode),
            toggle_switch(
                mode,
                "Keep AI engine always on",
                managed.keep_warm,
                move |on| {
                    AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                        keep_warm: on,
                        ..warm_config.clone()
                    }))
                }
            ),
            text("Never unload the models while Essencia is open. Off = unload after 120s idle.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
            divider_subtle(mode),
            section_label(mode, "COMPUTE TARGET"),
            Row::with_children(
                COMPUTE_OPTIONS
                    .iter()
                    .map(|(target, label)| {
                        let mut next = compute_config.clone();
                        next.compute_target = *target;
                        clickable_chip(
                            mode,
                            (*label).to_owned(),
                            managed.compute_target == *target,
                            AppMessage::AiManagedConfigChanged(Box::new(next)),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
            .align_y(Alignment::Center)
            .spacing(spacing::SM)
            .wrap(),
            divider_subtle(mode),
            hardware_summary(state),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill)
    .into()
}

/// Whether the advanced card's own controls differ from their defaults — the
/// desktop mirror of Mobile's `Customised` badge
/// (`SettingsLocalAiPage.kt`). Its scope is exactly what the card holds: an
/// explicit engine binary override, Reasoning turned off on a pack that
/// supports it, or edited external endpoints.
fn engine_config_is_customised(state: &AppState) -> bool {
    let managed = &state.managed_ai;
    if managed.custom_llama_bin.is_some() || managed.custom_whisper_bin.is_some() {
        return true;
    }
    if managed.mode == AiRuntimeMode::External {
        return state.ai_config != AiConfigData::default();
    }
    reasoning_is_editable(managed.preset) && !managed.reasoning
}

/// Card 2 of the Local AI tab: the collapsed-by-default "Engine
/// configuration" card (Mobile's advanced dropdown). The header row carries
/// the title, a mono `Advanced` / `Customised` badge, and the disclosure
/// toggle; expanding reveals Reasoning plus the engine Start/Stop/Test
/// controls and the binary overrides (managed mode) or the endpoint panel
/// with its live health readout (external mode). Collapsed, the card states
/// what is inside rather than hiding it silently.
fn engine_configuration_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let expanded = state.ai_advanced_expanded;
    let external = state.managed_ai.mode == AiRuntimeMode::External;

    let header = Row::with_children(vec![
        text("Engine configuration")
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
        text(if engine_config_is_customised(state) {
            "Customised"
        } else {
            "Advanced"
        })
        .font(MONO_FONT)
        .size(typography::CAPTION)
        .color(parse_hex(tokens.text_secondary))
        .into(),
        expand_collapse_button(
            mode,
            expanded,
            if expanded {
                "Hide engine configuration"
            } else {
                "Show engine configuration"
            },
            AppMessage::ToggleAiAdvancedExpanded,
        ),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD);

    let mut card: Column<'a, AppMessage> = column![header].spacing(spacing::SM);
    if expanded {
        card = card.push(container(divider_subtle(mode)).width(Length::Fill));
        let body: Element<'a, AppMessage> = if external {
            external_ai_body(state)
        } else {
            Column::with_children(managed_engine_body(state))
                .spacing(spacing::SM)
                .into()
        };
        card = card.push(body);
    } else {
        card = card.push(
            text(if external {
                "Collapsed — endpoints, health probe, and Test local AI."
            } else {
                "Collapsed — Reasoning, engine controls, and binary overrides."
            })
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill),
        );
    }
    surface_panel(mode, card).width(Length::Fill).into()
}

/// Read-only Reasoning copy for the Lite pack, verbatim Mobile wording
/// (`SettingsLocalAiPage.kt`): the 0.8B model never runs a reasoning pass, so
/// the card shows a statement instead of a disabled toggle.
const LITE_REASONING_READOUT: &str = "Off — disabled for the Lite (0.8B) pack.";

/// Whether the Reasoning control is live: Standard, Quality, and Custom all
/// support low-effort reasoning (default ON on desktop); Lite forces it off,
/// so its line is read-only rather than merely unchecked.
fn reasoning_is_editable(preset: ModelPreset) -> bool {
    preset != ModelPreset::Lite
}

/// Advanced controls revealed inside the Engine configuration card:
/// Reasoning (default ON for Standard/Quality/Custom, read-only "Off —
/// disabled for the Lite (0.8B) pack." for Lite), the engine
/// Start/Stop/Test controls, and the optional explicit engine binary
/// overrides. The managed error banner stays in the always-visible packs
/// card so a failure is never hidden behind a collapsed card.
fn managed_engine_body<'a>(state: &'a AppState) -> Vec<Element<'a, AppMessage>> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai;
    let mut body: Vec<Element<'a, AppMessage>> = Vec::new();

    if !reasoning_is_editable(managed.preset) {
        body.push(section_label(mode, "REASONING"));
        body.push(
            text(LITE_REASONING_READOUT)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    } else {
        let reasoning_config = managed.clone();
        body.push(
            toggle_switch(mode, "Reasoning", managed.reasoning, move |on| {
                AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                    reasoning: on,
                    ..reasoning_config.clone()
                }))
            })
            .into(),
        );
        body.push(
            text("Low-effort thinking before JSON output. On by default on desktop.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }
    body.push(divider_subtle(mode).into());

    // Engine lifecycle controls + Test: failures (e.g. a llama-server build
    // missing libcudart) stay liftable and liftable-copyable in one click.
    body.push(
        Row::with_children(vec![
            action_button(
                mode,
                ButtonVariant::Primary,
                "Start engine",
                Some(AppMessage::AiStartManagedRequested),
            )
            .into(),
            action_button(
                mode,
                ButtonVariant::Secondary,
                "Stop engine",
                Some(AppMessage::AiStopManagedRequested),
            )
            .into(),
            action_button(
                mode,
                ButtonVariant::Secondary,
                "Test local AI",
                Some(AppMessage::AiCheckHealthRequested),
            )
            .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .wrap()
        .into(),
    );
    body.push(divider_subtle(mode).into());

    body.push(section_label(mode, "ENGINE BINARY OVERRIDES"));
    let llama_value = managed.custom_llama_bin.as_deref().unwrap_or("");
    body.push(
        container(labeled_input_advanced(
            mode,
            "LLAMA-SERVER PATH (OPTIONAL)",
            "/usr/bin/llama-server",
            llama_value,
            |value| {
                let path = value.trim().to_owned();
                let mut next = managed.clone();
                next.custom_llama_bin = (!path.is_empty()).then_some(path);
                AppMessage::AiManagedConfigChanged(Box::new(next))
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
    );
    let whisper_value = managed.custom_whisper_bin.as_deref().unwrap_or("");
    body.push(
        container(labeled_input_advanced(
            mode,
            "WHISPER PATH (OPTIONAL)",
            "/usr/bin/whisper-server",
            whisper_value,
            |value| {
                let path = value.trim().to_owned();
                let mut next = managed.clone();
                next.custom_whisper_bin = (!path.is_empty()).then_some(path);
                AppMessage::AiManagedConfigChanged(Box::new(next))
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
    );
    body
}

/// Download / Delete action for one pack row: `Download` while any package
/// part is missing, `Delete` once the pack, `llama-server`, and Whisper are
/// all present. `None` (no probe yet) renders no action rather than a
/// promise the tab cannot keep.
fn preset_action<'a>(
    mode: ThemeMode,
    preset: ModelPreset,
    entry: Option<&PresetStatusSummary>,
    llama_bin_found: bool,
    whisper_bin_found: bool,
) -> Option<Element<'a, AppMessage>> {
    let entry = entry?;
    if preset_row_needs_download(entry.ready, llama_bin_found, whisper_bin_found) {
        Some(
            action_button(
                mode,
                ButtonVariant::Execute,
                "Download",
                Some(AppMessage::AiDownloadPresetRequested(preset)),
            )
            .into(),
        )
    } else {
        Some(
            action_button(
                mode,
                ButtonVariant::Destructive,
                "Delete",
                Some(AppMessage::AiDeletePresetRequested(preset)),
            )
            .into(),
        )
    }
}

/// Card 3 of the Local AI tab: the model packs. The active-pack pills pick
/// what the engines load; below them one row per curated tier carries the
/// hardware-recommendation badge, its install status/size, and the Download /
/// Delete package action. Custom resolves user-supplied GGUF files instead of
/// curated downloads, so its row shows the readiness line and — while it is
/// the active pack — the path fields with their kind badges. The Essential
/// Yellow streaming bar rides below the rows while a download is running.
fn model_packs_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai;
    let snapshot = state
        .managed_ai_status
        .as_ref()
        .map(|status| &status.snapshot);
    let recommended_id = snapshot.map(|status| status.suggested_preset_id.as_str());
    let llama_bin_found = snapshot.is_some_and(|status| status.llama_bin_found);
    let whisper_bin_found = snapshot.is_some_and(|status| status.whisper_bin_found);

    let active_config = managed.clone();
    let pack_rows = Column::with_children(
        PRESET_TIERS
            .iter()
            .map(|preset| {
                let mut next = active_config.clone();
                next.preset = *preset;
                let summary = snapshot.and_then(|status| {
                    status
                        .presets
                        .iter()
                        .find(|entry| entry.preset_id == preset.id())
                });
                let engine_missing = preset_includes_whisper(*preset) && !whisper_bin_found;
                let status_line = match summary {
                    Some(entry) => preset_status_line(entry, engine_missing),
                    None if *preset == ModelPreset::Custom => custom_model_status_line(
                        managed.custom_llm_model.as_deref(),
                        custom_model_paths_present(
                            Path::new(managed.custom_llm_model.as_deref().unwrap_or("")),
                            managed.custom_mmproj_model.as_deref().map(Path::new),
                        ),
                        managed.custom_whisper_model.as_deref(),
                        managed
                            .custom_whisper_model
                            .as_deref()
                            .is_none_or(|path| Path::new(path).is_file()),
                    ),
                    None => "AWAITING STATUS".to_owned(),
                };

                let mut children: Vec<Element<'a, AppMessage>> = vec![
                    text(preset.label())
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::BODY)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill)
                        .into(),
                ];
                if let Some(badge) = preset_recommendation_badge(*preset, recommended_id) {
                    children.push(
                        text(badge)
                            .font(MONO_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_secondary))
                            .into(),
                    );
                }
                if managed.preset == *preset {
                    children.push(
                        text("IN USE")
                            .font(MONO_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_muted))
                            .into(),
                    );
                }
                children.push(
                    text(status_line)
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_secondary))
                        .into(),
                );
                if *preset != ModelPreset::Custom
                    && let Some(action) =
                        preset_action(mode, *preset, summary, llama_bin_found, whisper_bin_found)
                {
                    children.push(action);
                }

                column![
                    Row::with_children(children)
                        .align_y(Alignment::Center)
                        .spacing(spacing::SM)
                        .wrap(),
                    text(preset.description())
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fill),
                ]
                .spacing(spacing::XS)
                .into()
            })
            .collect::<Vec<Element<'a, AppMessage>>>(),
    )
    .spacing(spacing::SMD);

    let mut card = column![
        section_label(mode, "ACTIVE PACK"),
        Row::with_children(
            PRESET_TIERS
                .iter()
                .map(|preset| {
                    let mut next = active_config.clone();
                    next.preset = *preset;
                    clickable_chip(
                        mode,
                        preset.label().to_owned(),
                        managed.preset == *preset,
                        AppMessage::AiManagedConfigChanged(Box::new(next)),
                    )
                })
                .collect::<Vec<_>>(),
        )
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .wrap(),
        divider_subtle(mode),
        pack_rows,
    ]
    .spacing(spacing::SM);

    // Custom ships nothing curated: its paths are the pack. They appear only
    // while Custom is the active pack, each wired through the same persist
    // path as every other managed edit.
    if managed.preset == ModelPreset::Custom {
        card = card.push(container(divider_subtle(mode)).width(Length::Fill));
        let llm_value = managed.custom_llm_model.as_deref().unwrap_or("");
        card = card.push(
            container(labeled_input_advanced(
                mode,
                "LLM model (.gguf)",
                "/home/user/models/model.gguf",
                llm_value,
                |value| {
                    let path = value.trim().to_owned();
                    let mut next = managed.clone();
                    next.custom_llm_model = (!path.is_empty()).then_some(path);
                    AppMessage::AiManagedConfigChanged(Box::new(next))
                },
                InputExtras {
                    hint: None,
                    mono: true,
                    id: None,
                    on_submit: None,
                },
            ))
            .width(Length::Fill),
        );
        if let Some(badge) = custom_gguf_kind_badge(state.custom_llm_gguf_kind, false) {
            card = card.push(mono_line(badge, mode));
        }
        let mmproj_value = managed.custom_mmproj_model.as_deref().unwrap_or("");
        card = card.push(
            container(labeled_input_advanced(
                mode,
                "Vision projector (.gguf, optional)",
                "/home/user/models/mmproj.gguf",
                mmproj_value,
                |value| {
                    let path = value.trim().to_owned();
                    let mut next = managed.clone();
                    next.custom_mmproj_model = (!path.is_empty()).then_some(path);
                    AppMessage::AiManagedConfigChanged(Box::new(next))
                },
                InputExtras {
                    hint: None,
                    mono: true,
                    id: None,
                    on_submit: None,
                },
            ))
            .width(Length::Fill),
        );
        if let Some(badge) = custom_gguf_kind_badge(state.custom_mmproj_gguf_kind, true) {
            card = card.push(mono_line(badge, mode));
        }
        let stt_value = managed.custom_whisper_model.as_deref().unwrap_or("");
        card = card.push(
            container(labeled_input_advanced(
                mode,
                "STT model (.bin, whisper.cpp GGML, optional)",
                "/home/user/models/whisper.bin",
                stt_value,
                |value| {
                    let path = value.trim().to_owned();
                    let mut next = managed.clone();
                    next.custom_whisper_model = (!path.is_empty()).then_some(path);
                    AppMessage::AiManagedConfigChanged(Box::new(next))
                },
                InputExtras {
                    hint: None,
                    mono: true,
                    id: None,
                    on_submit: None,
                },
            ))
            .width(Length::Fill),
        );
    }

    // Active download progress (poll-driven; the shell ticks it per frame).
    if let Some((label, fraction)) = &state.ai_download_active {
        card = card.push(divider_subtle(mode));
        card = card.push(ai_processing_badge(mode, "DOWNLOADING"));
        card = card.push(
            text(format!("{label} · {}%", (fraction * 100.0).round() as u32))
                .font(MONO_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
        );
        card = card.push(download_progress_bar(mode, *fraction));
        card = card.push(action_button(
            mode,
            ButtonVariant::Ghost,
            "Cancel",
            Some(AppMessage::AiCancelDownloadRequested),
        ));
    }
    if let Some(err) = &state.ai_managed_error {
        card = card.push(copyable_error_banner(
            mode,
            err,
            AppMessage::CopyToClipboard(err.clone()),
        ));
    }

    surface_panel(mode, card).width(Length::Fill).into()
}

/// Pure preset-row action predicate for the unified model+engine package
/// flow: a row offers `Download` while its curated artifacts
/// (`entry_ready` false), the `llama-server` binary, or the Whisper
/// engine binary are missing — so a user who already downloaded the
/// preset can still trigger the missing engine installs with one click —
/// and `Delete` only once the model files, `llama-server`, and Whisper
/// are all present.
fn preset_row_needs_download(
    entry_ready: bool,
    llama_bin_found: bool,
    whisper_bin_found: bool,
) -> bool {
    !entry_ready || !llama_bin_found || !whisper_bin_found
}

/// Whether a curated preset bundles a Whisper STT artifact and therefore
/// needs an engine binary to actually work. Mirrors the curated catalog:
/// `Lite` / `Balanced` / `Quality` each ship a `ArtifactKind::Whisper`
/// model, `Custom` ships nothing.
fn preset_includes_whisper(preset: ModelPreset) -> bool {
    preset != ModelPreset::Custom
}

/// Whether a Custom preset's user-supplied `.gguf` files are present on
/// disk: the LLM model is required, and a configured vision projector
/// must also exist — a blank projector means the model runs text-only.
fn custom_model_paths_present(model: &Path, mmproj: Option<&Path>) -> bool {
    model.is_file() && mmproj.is_none_or(|projector| projector.is_file())
}

/// One-line readiness shown under the preset block when
/// `ModelPreset::Custom` is selected: `SET LLM PATH` until a model path
/// is configured, `READY` when every configured `.gguf` exists on disk,
/// and `FILE NOT FOUND` while a configured path is missing. Once the
/// LLM side is ready, a configured STT `.bin` is reflected as
/// `READY · STT READY` / `READY · STT NOT FOUND`; a blank STT path keeps
/// the plain `READY` (text-only Custom runs without speech-to-text).
/// Mirrors the supervisor's `custom_ready` gate for `llama-server`
/// launch and `resolve_custom_whisper_path` for STT startup.
fn custom_model_status_line(
    llm_path: Option<&str>,
    paths_present: bool,
    stt_path: Option<&str>,
    stt_present: bool,
) -> String {
    let llm = if llm_path.map(str::trim).unwrap_or("").is_empty() {
        "SET LLM PATH"
    } else if paths_present {
        "READY"
    } else {
        "FILE NOT FOUND"
    };
    let stt = if stt_path.map(str::trim).unwrap_or("").is_empty() {
        None
    } else if stt_present {
        Some("STT READY")
    } else {
        Some("STT NOT FOUND")
    };
    match (llm, stt) {
        ("READY", Some(stt)) => format!("READY · {stt}"),
        (llm, _) => llm.to_owned(),
    }
}

/// One-line version readout for Settings → About: the desktop app version
/// beside the shared `essencia-core` version (carried in state from
/// Layer 5's `CORE_VERSION` re-export, never hardcoded here).
fn about_version_line(app_version: &str, core_version: &str) -> String {
    format!("Essencia {app_version} · Core {core_version}")
}

/// Settings → About license index: the direct `Cargo.toml` crates grouped by
/// their SPDX string. `THIRD_PARTY_NOTICES.md` at the repo root stays the
/// version-pinned source of truth (generated from `Cargo.lock`); this card is
/// only the short summary shown in the UI, and the test
/// `about_license_card_matches_the_third_party_notices_file` proves the two
/// never drift.
const OPEN_SOURCE_LICENSE_ROWS: [(&str, &str); 6] = [
    (
        "Essencia · essencia-core · essencia-transport",
        "GPL-3.0-or-later",
    ),
    ("iced · tokio · tracing · tracing-subscriber · ashpd", "MIT"),
    (
        "sqlx · serde · serde_json · chrono · url · base64 · sha2 · qrcode · reqwest · iroh · keyring · arboard",
        "MIT OR Apache-2.0",
    ),
    ("global-hotkey · mdns-sd · uuid", "Apache-2.0 OR MIT"),
    ("cpal", "Apache-2.0"),
    ("Geist · Geist Mono · Doto · Newsreader", "OFL-1.1"),
];

/// What this app itself is under, in one sentence, with the pointer to the
/// full notices file (copyleft first — the user's rights before the credits).
fn open_source_headline() -> String {
    "Essencia is distributed under GPL-3.0-or-later. The full, version-pinned third-party list (including the transitive graph) lives in THIRD_PARTY_NOTICES.md at the repository root, kept in sync with Cargo.lock.".to_owned()
}

/// Mono pointer to the three files a recipient needs for compliance.
fn open_source_reference() -> String {
    "Full list: THIRD_PARTY_NOTICES.md · license text: LICENSE · pinned versions: Cargo.lock"
        .to_owned()
}

/// Kind badge line under a Custom GGUF path field, from the Layer-5 header
/// probe verdict carried in state: `None` (no path set) renders nothing,
/// a slot/kind mismatch names the expected kind, and an unprobeable file
/// reads as invalid instead of silently passing as a model.
fn custom_gguf_kind_badge(kind: Option<GgufKindData>, mmproj_slot: bool) -> Option<String> {
    match kind {
        None => None,
        Some(GgufKindData::Text) => Some(
            if mmproj_slot {
                "TEXT GGUF · EXPECTED VISION / MMPROJ"
            } else {
                "TEXT GGUF"
            }
            .to_owned(),
        ),
        Some(GgufKindData::Vision) => Some(
            if mmproj_slot {
                "VISION GGUF · MMPROJ"
            } else {
                "VISION GGUF · EXPECTED TEXT"
            }
            .to_owned(),
        ),
        Some(GgufKindData::Unknown) => Some("NOT A VALID GGUF".to_owned()),
    }
}

/// External-server mode body (Milestone B2b, preserved for `External`):
/// editable Gemma 4 E2B / Whisper endpoints, the optional `whisper-cli`
/// fallback path, the live health readout (badge while probing), and the
/// `Test local AI` action. Every edit persists via `AiConfigChanged`.
fn external_ai_body<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let config = &state.ai_config;
    let cli_value = config.whisper_cli_path.as_deref().unwrap_or("");

    let mut body: Vec<Element<'a, AppMessage>> = vec![
        container(labeled_input_advanced(
            mode,
            "LLM ENDPOINT",
            "http://127.0.0.1:18080/v1",
            &config.llm_base_url,
            |value| {
                AppMessage::AiConfigChanged(AiConfigData {
                    llm_base_url: value,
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
        container(labeled_input_advanced(
            mode,
            "LLM MODEL",
            "gemma-4-e2b",
            &config.llm_model,
            |value| {
                AppMessage::AiConfigChanged(AiConfigData {
                    llm_model: value,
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
        container(labeled_input_advanced(
            mode,
            "WHISPER ENDPOINT",
            "http://127.0.0.1:18178/v1",
            &config.whisper_base_url,
            |value| {
                AppMessage::AiConfigChanged(AiConfigData {
                    whisper_base_url: value,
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
        container(labeled_input_advanced(
            mode,
            "WHISPER MODEL",
            "whisper-large-v3-turbo",
            &config.whisper_model,
            |value| {
                AppMessage::AiConfigChanged(AiConfigData {
                    whisper_model: value,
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
            ButtonVariant::Secondary,
            "Test local AI",
            Some(AppMessage::AiCheckHealthRequested),
        )
        .into(),
    );

    Column::with_children(body).spacing(spacing::SM).into()
}

/// Settings → Local AI tab, mirroring Mobile `SettingsLocalAiPage.kt`'s
/// three-card hierarchy: (1) runtime behaviour — the Managed/External mode
/// switcher, "Keep AI engine always on", the compute-target pills, and the
/// compact hardware summary; (2) the collapsed-by-default "Engine
/// configuration" advanced card; (3) the model packs card with the Essential
/// Yellow download bar. All status copy binds to `AppState`; styling stays in
/// Layer-2 primitives and `styles::*` — no inline style closures.
fn local_ai_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    column![
        section_label(mode, "LOCAL AI"),
        text("Local-first capture intelligence: Whisper transcribes, the configured local model extracts tasks and titles. Nothing leaves this machine.")
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
        runtime_card(state),
        engine_configuration_card(state),
        model_packs_card(state),
    ]
    .spacing(spacing::MD)
    .into()
}

/// Settings → Peer Sync drill-down (Phase B4a / D11), mirrored onto Mobile's
/// `SettingsSyncPage.kt` card rhythm: a "This device" card (device id and
/// fingerprint, the copyable `ESSA1:...` pairing code and QR, paste-to-pair,
/// the Desktop LAN listen, and the Linux UFW helper), a "Paired devices" card
/// (clean list, Sync now, Unpair), and a "Media sync" card carrying Mobile's
/// exact switch copy. Status and errors render from `state.peer_sync` only —
/// visually and functionally separate from the Essential MCP connection panel.
fn peer_sync_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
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
                Some(AppMessage::PeerSyncDismissError),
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
                Some(AppMessage::PeerSyncCopyCodeRequested)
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
            AppMessage::PeerSyncPasteDraftChanged,
            InputExtras {
                hint: None,
                mono: true,
                id: None,
                on_submit: Some(AppMessage::PeerSyncPairRequested),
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
                Some(AppMessage::PeerSyncPairRequested)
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
                    Some(AppMessage::PeerSyncVaultMergeRequested)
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
                    Some(AppMessage::PeerSyncVaultEraseRequested)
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
                    Some(AppMessage::PeerSyncVaultConflictCancelled)
                },
            )
            .into(),
        );
    }

    // LAN listen (Desktop-specific): auto-start while paired, user-pausable.
    body.push(divider_subtle(mode).into());
    body.push(
        toggle_switch(mode, "Listen on LAN", peer.lan_listening, |_on| {
            AppMessage::PeerSyncListenToggleRequested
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
                    Some(AppMessage::PeerSyncApplyLanFirewallRequested)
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
                    Some(AppMessage::PeerSyncCopyLanFirewallCommandRequested)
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
                            Some(AppMessage::PeerSyncUnpairRequested(
                                device.device_id.clone(),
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
                Some(AppMessage::PeerSyncSyncNowRequested)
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
                AppMessage::PeerSyncSyncImagesToggled(on)
            }),
            card_description(
                mode,
                "Send and receive picture blobs with paired devices. Turning this off keeps captures and lets synced pictures arrive on the next sync after it is back on.",
            ),
            divider_subtle(mode),
            toggle_switch(mode, "Sync voice memos", peer.sync_audio, |on| {
                AppMessage::PeerSyncSyncAudioToggled(on)
            }),
            card_description(
                mode,
                "Send and receive voice memo audio with paired devices. Turning this off keeps recordings local until it is back on.",
            ),
            divider_subtle(mode),
            toggle_switch(mode, "Allow relay (VPN & 5G)", peer.allow_relay, |on| {
                AppMessage::PeerSyncAllowRelayToggled(on)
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

fn mcp_connection_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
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
                        ButtonVariant::Primary,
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
                        ButtonVariant::Primary,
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
                        ButtonVariant::Primary,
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

/// Settings: appearance, MCP connection/sync, and about note. Settled-form
/// delegation of [`settings_with_motion`].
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

/// Settings with spring-animated appearance switches: the Extra dark (OLED)
/// pill tracks `motion.extra_dark_toggle` (interactive under a dark tier,
/// dimmed under Light mode) and the Reduce motion pill tracks
/// `motion.reduced_motion_toggle`, all dispatching the exact same app-core
/// messages as before. Theme itself is a Light/Dark pill selector that
/// dispatches `ToggleTheme` (its spring still drives the Extra dark switch's
/// dark-tier enablement).
pub fn settings_with_motion<'a>(
    state: &'a AppState,
    motion: &MotionState,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    // Extra dark (OLED) switch: interactive while a dark tier is active;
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
    let extra_desc_color = if state.theme.is_dark() {
        parse_hex(tokens.text_secondary)
    } else {
        styles::with_alpha(parse_hex(tokens.text_secondary), 0.5)
    };
    // Mobile's `SettingsSwitchSection` anatomy: title and description stacked
    // in one column, the switch centred against the combined block.
    let extra_dark_row: Element<'a, AppMessage> = Row::with_children(vec![
        column![
            text("Extra dark")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(extra_label_color)
                .width(Length::Fill),
            text("Pure-black OLED variant of Dark. Available while Dark is selected.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(extra_desc_color)
                .width(Length::Fill),
        ]
        .width(Length::Fill)
        .into(),
        extra_switch,
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD)
    .into();

    // Theme selector pills (Mobile `EssenciaPillRow`). Desktop has no System
    // tier, so the two fixed themes are the pills: tapping the other pill
    // dispatches `ToggleTheme`, and tapping the already-selected pill
    // re-selects the Appearance tab — an idempotent no-op in app-core rather
    // than an accidental flip.
    let dark_selected = state.theme.is_dark();
    let theme_pills: Vec<Element<'a, AppMessage>> = [("Light", false), ("Dark", true)]
        .into_iter()
        .map(|(label, wants_dark)| {
            let selected = dark_selected == wants_dark;
            clickable_chip(
                mode,
                label,
                selected,
                if selected {
                    AppMessage::SelectSettingsTab(Some(SettingsTab::Appearance))
                } else {
                    AppMessage::ToggleTheme
                },
            )
        })
        .collect();

    // Bound with an explicit element type: `.into()` inside the column
    // macro cannot infer the target element (E0283).
    let clipboard_switch: Element<'_, AppMessage> = toggle_switch(
        mode,
        "Clipboard auto-detect",
        state.clipboard_suggest_enabled,
        AppMessage::SetClipboardSuggestEnabled,
    )
    .width(Length::Fill)
    .into();

    // Opt-in task due reminders (mobile ADR-0099 parity, ADR-0010): off by
    // default; enabling arms the shell's 30-second reminder timer.
    let reminders_switch: Element<'_, AppMessage> = toggle_switch(
        mode,
        "Task due reminders",
        state.task_reminders_enabled,
        AppMessage::SetTaskRemindersEnabled,
    )
    .width(Length::Fill)
    .into();

    // Card 1 — Theme (Mobile `SettingsAppearancePage.kt`): title, description,
    // the selector pills, a divider, and the Extra dark switch, with the live
    // theme/status readout underneath.
    let theme_card = surface_panel(
        mode,
        column![
            card_title(mode, "Theme"),
            card_description(
                mode,
                "Choose how Essencia looks. Light and Dark are fixed tiers; Extra dark adds the pure-black OLED variant.",
            ),
            Row::with_children(theme_pills)
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .wrap(),
            divider_subtle(mode),
            extra_dark_row,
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

    // Card 2 — Behavior: Desktop-only controls Mobile has no page for, kept
    // functional (Reduce motion stays spring-animated) and grouped into the
    // same card rhythm.
    let behavior_card = surface_panel(
        mode,
        column![
            card_title(mode, "Behavior"),
            card_description(
                mode,
                "Motion and workspace habits on this machine.",
            ),
            divider_subtle(mode),
            animated_switch_row(
                mode,
                "Reduce motion",
                state.reduced_motion,
                motion.reduced_motion_toggle.clamped(),
                |_| AppMessage::ToggleReducedMotion,
            ),
            card_description(
                mode,
                "Cuts slide, spring, and press animations across the workspace.",
            ),
            divider_subtle(mode),
            clipboard_switch,
            card_description(
                mode,
                "Suggests a Quick Capture when new clipboard content looks like a note or screenshot.",
            ),
            divider_subtle(mode),
            reminders_switch,
            card_description(
                mode,
                "Opt-in nudges for tasks with a due date; the shell checks every 30 seconds while open.",
            ),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    let appearance = column![theme_card, behavior_card].spacing(spacing::MD);

    let note: Element<'_, AppMessage> = match &state.load_state {
        ViewLoadState::Error(message) => {
            copyable_error_banner(mode, message, AppMessage::CopyToClipboard(message.clone()))
        }
        _ => text("").into(),
    };
    let about = surface_panel(
        mode,
        column![
            card_title(mode, "Essencia"),
            text(about_version_line(state.app_version, state.core_version))
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
            card_description(
                mode,
                "Essencia is an independent, local-first, GPL-3.0-or-later desktop client: captures, derived tasks, collections, and local AI run on this machine with no cloud requirement or affiliation with Nothing Technology Ltd.",
            ),
            note,
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    // Open-source Licenses card: copyleft statement, the key third-party
    // licenses as mono meta pairs, and a pointer to THIRD_PARTY_NOTICES.md.
    let license_rows: Vec<Element<'_, AppMessage>> = OPEN_SOURCE_LICENSE_ROWS
        .iter()
        .map(|(names, spdx)| meta_pair(mode, (*names).to_owned(), (*spdx).to_owned()).into())
        .collect();
    let licenses = surface_panel(
        mode,
        column![
            card_title(mode, "Open-source licenses"),
            text(open_source_headline())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
            divider_subtle(mode),
        ]
        .extend(license_rows)
        .push(divider_subtle(mode))
        .push(
            text(open_source_reference())
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill),
        )
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    match state.settings_tab {
        None => {
            let mut rows: Vec<Element<'a, AppMessage>> = vec![section_label(mode, "SETTINGS")];
            for (idx, tab) in SettingsTab::ALL.into_iter().enumerate() {
                if idx > 0 {
                    rows.push(divider_subtle(mode).into());
                }
                let subtitle = match tab {
                    SettingsTab::Appearance => {
                        "Theme, Extra dark (OLED), reduced motion, clipboard auto-detect, and task due reminders"
                    }
                    SettingsTab::LocalAi => "Engine mode, compute target, and model packs",
                    SettingsTab::Hotkeys => "Quick Capture tap/hold and workspace shortcuts",
                    SettingsTab::Storage => {
                        "Local SQLite database, reset sample data, and clear workspace"
                    }
                    SettingsTab::PeerSync => {
                        "Pair this device with ESSA pairing codes and manage paired devices"
                    }
                    SettingsTab::Integrations => "Optional Nothing Essential Space MCP connection",
                    SettingsTab::About => "Essencia version info and open-source licenses",
                };
                let row_body = Row::with_children(vec![
                    column![
                        text(tab.label())
                            .font(UI_FONT_SEMIBOLD)
                            .size(typography::BODY)
                            .color(parse_hex(tokens.text_display)),
                        text(subtitle)
                            .font(UI_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_muted)),
                    ]
                    .spacing(spacing::XS)
                    .width(Length::Fill)
                    .into(),
                    text("›")
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::MD)
                        .color(parse_hex(tokens.text_muted))
                        .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::MD);
                rows.push(list_row_button(
                    mode,
                    false,
                    row_body,
                    Some(AppMessage::SelectSettingsTab(Some(tab))),
                ));
            }
            scroll_body(
                surface_panel(mode, Column::with_children(rows).spacing(spacing::SM))
                    .width(Length::Fill),
            )
        }
        Some(tab) => {
            let back_header = Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "← Settings",
                    Some(AppMessage::SelectSettingsTab(None)),
                )
                .into(),
                text(tab.label())
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD);

            let active_content: Element<'a, AppMessage> = match tab {
                SettingsTab::Appearance => {
                    column![back_header, appearance].spacing(spacing::MD).into()
                }
                SettingsTab::LocalAi => column![back_header, local_ai_section(state)]
                    .spacing(spacing::MD)
                    .into(),
                SettingsTab::Hotkeys => column![back_header, hotkeys_section(state, mode)]
                    .spacing(spacing::MD)
                    .into(),
                SettingsTab::Storage => column![back_header, local_storage_section(state)]
                    .spacing(spacing::MD)
                    .into(),
                SettingsTab::PeerSync => column![back_header, peer_sync_section(state)]
                    .spacing(spacing::MD)
                    .into(),
                SettingsTab::Integrations => column![back_header, mcp_connection_section(state)]
                    .spacing(spacing::MD)
                    .into(),
                SettingsTab::About => column![back_header, about, licenses]
                    .spacing(spacing::MD)
                    .into(),
            };
            scroll_body(active_content)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, boot_with_theme, update, update_with_effects};

    #[test]
    fn hotkey_reference_tracks_the_canonical_sidebar_nav_list() {
        // Keycap enumerates exactly one digit per sidebar entry (4 today).
        assert_eq!(
            nav_shortcut_keycap(),
            format!(
                "CTRL+{} / ,",
                (1..=SIDEBAR_NAV_VIEWS.len())
                    .map(|n| n.to_string())
                    .collect::<Vec<String>>()
                    .join(" / ")
            ),
        );
        assert!(nav_shortcut_keycap().contains("4"), "Ctrl+4 must be listed");
        // Detail copy names every sidebar destination plus Settings.
        let detail = nav_shortcut_detail();
        for view in SIDEBAR_NAV_VIEWS.iter() {
            assert!(
                detail.contains(view_label(*view)),
                "hotkey detail must list '{}'",
                view_label(*view)
            );
        }
        assert!(detail.contains(view_label(WorkspaceView::Settings)));
    }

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
            update(&mut state, AppMessage::PeerSyncDismissError);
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
                crate::app::AppEffect::StoreLoadPeerSyncInfo,
                crate::app::AppEffect::StoreSetLanListening { on: true }
            ]
        );
        assert_eq!(state.settings_tab, Some(SettingsTab::PeerSync));
        assert!(state.peer_sync.loading);
        // Peer-sync load state never bleeds into MCP status.
        assert!(!state.sync_status.connected);
        assert!(state.mcp_error.is_none());
        assert!(state.pending_changes.is_empty());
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
    fn clipboard_auto_detect_switch_toggles_state_and_rebuilds_appearance() {
        let mut state = boot_with_theme(ThemeMode::Light);
        update(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::Appearance)),
        );
        assert!(
            state.clipboard_suggest_enabled,
            "switch renders on by default"
        );
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
        update(&mut state, AppMessage::SetClipboardSuggestEnabled(false));
        assert!(!state.clipboard_suggest_enabled);
        assert!(
            state.clipboard_preview.is_none(),
            "off clears the suggestion banner"
        );
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
        update(&mut state, AppMessage::SetClipboardSuggestEnabled(true));
        assert!(state.clipboard_suggest_enabled);
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
    }

    #[test]
    fn task_due_reminders_switch_defaults_off_toggles_and_rebuilds_appearance() {
        let mut state = boot_with_theme(ThemeMode::Light);
        update(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::Appearance)),
        );
        assert!(
            !state.task_reminders_enabled,
            "reminders are opt-in, so the switch renders off"
        );
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
        update(&mut state, AppMessage::SetTaskRemindersEnabled(true));
        assert!(state.task_reminders_enabled);
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
        update(&mut state, AppMessage::SetTaskRemindersEnabled(false));
        assert!(!state.task_reminders_enabled);
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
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

    #[test]
    fn preset_row_download_rule_covers_missing_engine_bins() {
        // Download while any package part is missing; Delete only when
        // the preset artifacts, `llama-server`, AND the Whisper binary
        // are all present.
        assert!(preset_row_needs_download(false, false, false));
        assert!(preset_row_needs_download(false, true, true));
        assert!(preset_row_needs_download(true, false, true));
        assert!(preset_row_needs_download(true, true, false));
        assert!(!preset_row_needs_download(true, true, true));
    }

    #[test]
    fn preset_status_line_surfaces_missing_whisper_engine() {
        let ready = PresetStatusSummary {
            preset_id: "balanced".to_owned(),
            label: "Balanced".to_owned(),
            description: String::new(),
            installed_files: 3,
            total_files: 3,
            total_size_mb: 4_074,
            installed_size_bytes: 4_074_000_000,
            ready: true,
        };
        let pending = PresetStatusSummary {
            ready: false,
            installed_files: 1,
            installed_size_bytes: 0,
            ..ready.clone()
        };
        assert_eq!(preset_status_line(&ready, false), "3 / 3 files · ready");
        assert_eq!(preset_status_line(&ready, true), "READY (NO WHISPER)");
        assert_eq!(preset_status_line(&pending, false), "1 / 3 files · 4074 MB");
        assert_eq!(
            preset_status_line(&pending, true),
            "1 / 3 files · 4074 MB · ENGINE MISSING"
        );
        assert!(preset_includes_whisper(ModelPreset::Lite));
        assert!(preset_includes_whisper(ModelPreset::Quality));
        assert!(!preset_includes_whisper(ModelPreset::Custom));
    }

    fn managed_snapshot_fixture() -> crate::app::ManagedAiSnapshot {
        crate::app::ManagedAiSnapshot {
            total_ram_mb: 32_768,
            available_ram_mb: 24_000,
            gpu_summary: "NVIDIA RTX 4070".to_owned(),
            free_vram_mb: 8_192,
            tier_label: "Quality".to_owned(),
            suggested_preset_id: "quality".to_owned(),
            recommendation_reason: "8 GB+ free VRAM detected".to_owned(),
            llama_bin_found: true,
            whisper_bin_found: false,
            llm_state: EngineRunState::Running {
                label: "gemma-4-e2b-it-q4_k_m.gguf".to_owned(),
                ngl: 99,
            },
            whisper_state: EngineRunState::Idle,
            presets: vec![
                PresetStatusSummary {
                    preset_id: "lite".to_owned(),
                    label: "Lite".to_owned(),
                    description: "Qwen 3.5 0.8B Q6_K + Whisper base".to_owned(),
                    installed_files: 3,
                    total_files: 3,
                    total_size_mb: 863,
                    installed_size_bytes: 863_000_000,
                    ready: true,
                },
                PresetStatusSummary {
                    preset_id: "balanced".to_owned(),
                    label: "Balanced".to_owned(),
                    description: "Gemma 4 E2B Q4_K_M + vision + Whisper turbo".to_owned(),
                    installed_files: 0,
                    total_files: 3,
                    total_size_mb: 4_074,
                    installed_size_bytes: 0,
                    ready: false,
                },
                PresetStatusSummary {
                    preset_id: "quality".to_owned(),
                    label: "Quality".to_owned(),
                    description: "Gemma 4 E2B Q8_K_M quant + vision + Whisper turbo Q8".to_owned(),
                    installed_files: 1,
                    total_files: 3,
                    total_size_mb: 5_540,
                    installed_size_bytes: 1_200_000_000,
                    ready: false,
                },
            ],
            custom_ready: false,
        }
    }

    #[test]
    fn settings_managed_mode_renders_hardware_download_progress_and_presets() {
        for theme in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(theme);
            state.managed_ai = ManagedAiConfigData {
                mode: AiRuntimeMode::Managed,
                preset: ModelPreset::Balanced,
                compute_target: ComputeTarget::Auto,
                keep_warm: true,
                ..ManagedAiConfigData::default()
            };
            state.managed_ai_status = Some(crate::app::ManagedAiStatusData {
                snapshot: managed_snapshot_fixture(),
            });
            state.ai_download_active = Some(("gemma-4-e2b-it-q4_k_m.gguf".to_owned(), 0.42));
            // Collapsed advanced card first, then expanded: both render.
            let _ = settings(&state);
            update(&mut state, AppMessage::ToggleAiAdvancedExpanded);
            let _ = settings(&state);

            // The managed error banner renders alongside the readout.
            state.ai_managed_error = Some("download failed: connection reset".to_owned());
            let _ = settings(&state);
            update(&mut state, AppMessage::AiCancelDownloadRequested);
            let _ = settings(&state);

            // Probe-incomplete state still constructs (Probing hardware… path).
            state.managed_ai_status = None;
            state.ai_managed_error = None;
            let _ = settings(&state);
            state.managed_ai_status = Some(crate::app::ManagedAiStatusData {
                snapshot: managed_snapshot_fixture(),
            });

            // Selector controls dispatch through the app core exactly as the
            // chips/toggle wire them.
            let base = state.managed_ai.clone();
            update(
                &mut state,
                AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                    compute_target: ComputeTarget::GpuVram,
                    ..base
                })),
            );
            assert_eq!(state.managed_ai.compute_target, ComputeTarget::GpuVram);
            let base = state.managed_ai.clone();
            update(
                &mut state,
                AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                    keep_warm: false,
                    ..base
                })),
            );
            assert!(!state.managed_ai.keep_warm);
            let base = state.managed_ai.clone();
            update(
                &mut state,
                AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                    preset: ModelPreset::Quality,
                    ..base
                })),
            );
            assert_eq!(state.managed_ai.preset, ModelPreset::Quality);
            let _ = settings(&state);

            // Downloading a preset surfaces the live progress bar immediately.
            update(
                &mut state,
                AppMessage::AiDownloadPresetRequested(ModelPreset::Balanced),
            );
            assert!(state.ai_download_active.is_some());
            let _ = settings(&state);
        }
    }

    #[test]
    fn settings_external_mode_renders_endpoints_health_and_test_action() {
        for theme in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(theme);
            let base = state.managed_ai.clone();
            update(
                &mut state,
                AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                    mode: AiRuntimeMode::External,
                    ..base
                })),
            );
            assert_eq!(state.managed_ai.mode, AiRuntimeMode::External);
            // Collapsed first (the endpoint panel is inside the advanced
            // card), then expanded so endpoints and Test actually render.
            let _ = settings(&state);
            update(&mut state, AppMessage::ToggleAiAdvancedExpanded);
            assert!(state.ai_advanced_expanded);
            let _ = settings(&state);

            // Badge while probing, health readout after a probe, and the
            // quiet "not checked yet" copy all render in external mode.
            state.ai_health_checking = true;
            let _ = settings(&state);
            state.ai_health_checking = false;
            state.ai_health = Some(crate::app::AiHealthData {
                llm_ok: true,
                llm_detail: "1 model · gemma-4-e2b".to_owned(),
                whisper_ok: false,
                whisper_detail: "connection refused".to_owned(),
            });
            let _ = settings(&state);
            state.ai_health = None;
            let _ = settings(&state);
        }
    }

    #[test]
    fn settings_submenu_constructs_every_tab_in_all_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            assert_eq!(state.settings_tab, None);
            let _ = settings(&state);
            for tab in SettingsTab::ALL {
                update(&mut state, AppMessage::SelectSettingsTab(Some(tab)));
                assert_eq!(state.settings_tab, Some(tab));
                let _ = settings(&state);
            }
            update(&mut state, AppMessage::SelectSettingsTab(None));
            assert_eq!(state.settings_tab, None);
        }
    }

    #[test]
    fn settings_storage_export_block_constructs_in_every_export_state() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            update(
                &mut state,
                AppMessage::SelectSettingsTab(Some(SettingsTab::Storage)),
            );
            // Idle: no request yet, button enabled.
            assert!(!state.export_in_progress);
            assert!(state.last_export_result.is_none());
            let _ = settings(&state);
            // Exporting: badge renders and the button goes inert.
            update_with_effects(&mut state, AppMessage::ExportBackupRequested);
            assert!(state.export_in_progress);
            let _ = settings(&state);
            // Succeeded: exported path row + copy button.
            update(
                &mut state,
                AppMessage::ExportBackupFinished(Ok(crate::app::BackupExportOutcome {
                    folder:
                        "/home/user/.local/share/essencia/exports/essencia-backup-20261209-101500"
                            .to_owned(),
                    media_referenced: 2,
                    media_exported: 2,
                    media_skipped: 0,
                })),
            );
            // Import block renders in its idle state too.
            let _ = settings(&state);
            assert!(!state.export_in_progress);
            let _ = settings(&state);
            // Failed: copyable error banner instead of a path row.
            update_with_effects(&mut state, AppMessage::ExportBackupRequested);
            update(
                &mut state,
                AppMessage::ExportBackupFinished(Err(
                    "create export folder failed: permission denied".to_owned(),
                )),
            );
            let _ = settings(&state);
        }
    }

    #[test]
    fn preset_recommendation_badge_marks_only_the_probed_tier() {
        // No hardware probe yet: no pack row is badged.
        for preset in PRESET_TIERS {
            assert_eq!(preset_recommendation_badge(preset, None), None);
        }
        // The VRAM/RAM probe suggests "balanced": exactly one row is badged,
        // keyed on the catalog id rather than the display label.
        for preset in PRESET_TIERS {
            let expected = (preset.id() == "balanced").then_some("RECOMMENDED");
            assert_eq!(
                preset_recommendation_badge(preset, Some("balanced")),
                expected,
                "{preset:?} badge must track the probe, never the label"
            );
        }
        assert_eq!(
            preset_recommendation_badge(ModelPreset::Lite, Some("")),
            None
        );
    }

    #[test]
    fn engine_configuration_card_starts_collapsed_and_toggles_in_place() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::LocalAi);
            // Mobile parity: the advanced card leads collapsed.
            assert!(!state.ai_advanced_expanded);
            let config = state.managed_ai.clone();
            let _ = settings(&state);

            update(&mut state, AppMessage::ToggleAiAdvancedExpanded);
            assert!(state.ai_advanced_expanded);
            assert_eq!(state.managed_ai, config, "disclosure never edits config");
            let _ = settings(&state);

            update(&mut state, AppMessage::ToggleAiAdvancedExpanded);
            assert!(!state.ai_advanced_expanded);
            let _ = settings(&state);
        }
    }

    #[test]
    fn engine_configuration_badge_reports_customised_only_for_off_default_tuning() {
        let mut state = boot_with_theme(ThemeMode::Light);
        // Managed defaults (Reasoning ON, no binary overrides) read "Advanced".
        assert!(!engine_config_is_customised(&state));

        // Reasoning off on a pack that supports it is a deliberate change.
        state.managed_ai.reasoning = false;
        assert!(engine_config_is_customised(&state));

        // Lite always runs Reasoning off: that is its fixed behaviour, not a
        // user customisation, so the badge stays "Advanced".
        state.managed_ai.preset = ModelPreset::Lite;
        assert!(!engine_config_is_customised(&state));

        state.managed_ai.preset = ModelPreset::Quality;
        state.managed_ai.reasoning = true;
        assert!(!engine_config_is_customised(&state));

        // An explicit engine binary override is customised in either mode.
        state.managed_ai.custom_llama_bin = Some("/opt/llama-server".to_owned());
        assert!(engine_config_is_customised(&state));
        state.managed_ai.custom_llama_bin = None;
        state.managed_ai.custom_whisper_bin = Some("/opt/whisper-server".to_owned());
        assert!(engine_config_is_customised(&state));
        state.managed_ai.custom_whisper_bin = None;
        assert!(!engine_config_is_customised(&state));

        // External mode badges its own endpoint edits.
        state.managed_ai.mode = AiRuntimeMode::External;
        assert!(!engine_config_is_customised(&state));
        state.ai_config.llm_model = "custom-gguf".to_owned();
        assert!(engine_config_is_customised(&state));
    }

    #[test]
    fn reasoning_is_read_only_for_lite_and_editable_for_every_other_pack() {
        assert!(!reasoning_is_editable(ModelPreset::Lite));
        assert_eq!(
            LITE_REASONING_READOUT,
            "Off — disabled for the Lite (0.8B) pack."
        );
        for preset in [
            ModelPreset::Balanced,
            ModelPreset::Quality,
            ModelPreset::Custom,
        ] {
            assert!(
                reasoning_is_editable(preset),
                "{preset:?} supports reasoning"
            );
        }

        // Both branches render in every theme: Standard shows the live toggle
        // (default ON), Lite shows the read-only line.
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::LocalAi);
            update(&mut state, AppMessage::ToggleAiAdvancedExpanded);

            state.managed_ai.preset = ModelPreset::Balanced;
            state.managed_ai.reasoning = true;
            assert!(!engine_config_is_customised(&state), "Standard defaults ON");
            let _ = settings(&state);

            state.managed_ai.preset = ModelPreset::Lite;
            state.managed_ai.reasoning = false;
            assert!(
                !engine_config_is_customised(&state),
                "Lite's forced-off reasoning is not a customisation"
            );
            let _ = settings(&state);
        }
    }

    #[test]
    fn custom_gguf_kind_badge_names_slot_mismatches_and_invalid_files() {
        // No path configured: no badge line at all.
        assert_eq!(custom_gguf_kind_badge(None, false), None);
        assert_eq!(custom_gguf_kind_badge(None, true), None);
        // Correct slots badge plainly.
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Text), false).as_deref(),
            Some("TEXT GGUF")
        );
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Vision), true).as_deref(),
            Some("VISION GGUF · MMPROJ")
        );
        // Swapped files name the expected kind instead of passing silently.
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Vision), false).as_deref(),
            Some("VISION GGUF · EXPECTED TEXT")
        );
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Text), true).as_deref(),
            Some("TEXT GGUF · EXPECTED VISION / MMPROJ")
        );
        // Unprobeable files are invalid, never a silent pass.
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Unknown), false).as_deref(),
            Some("NOT A VALID GGUF")
        );
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Unknown), true).as_deref(),
            Some("NOT A VALID GGUF")
        );
    }

    #[test]
    fn about_version_line_pairs_app_and_core_versions() {
        assert_eq!(
            about_version_line("0.1.0", "1.0.0"),
            "Essencia 0.1.0 · Core 1.0.0"
        );
        // The boot state's carried versions feed the same line (parity
        // with Layer 5's CORE_VERSION is asserted in the app core tests).
        let state = boot_with_theme(crate::app::ThemeMode::Light);
        assert_eq!(
            about_version_line(state.app_version, state.core_version),
            format!("Essencia {} · Core 1.0.0", env!("CARGO_PKG_VERSION"))
        );
        // Settings (About tab included) still constructs cleanly.
        let _ = settings(&state);
    }

    #[test]
    fn about_license_card_matches_the_third_party_notices_file() {
        // The Settings → About card is only an index; THIRD_PARTY_NOTICES.md is
        // the version-pinned source of truth. Embedded at compile time so a
        // missing or renamed notices file fails the test, not just the card.
        let notices = include_str!("../../../THIRD_PARTY_NOTICES.md");
        assert!(
            notices.contains("GPL-3.0-or-later"),
            "notices must state Essencia's own license"
        );

        let headline = open_source_headline();
        assert!(headline.contains("GPL-3.0-or-later"));
        assert!(headline.contains("THIRD_PARTY_NOTICES.md"));
        assert!(open_source_reference().contains("THIRD_PARTY_NOTICES.md"));

        // Copyleft first, then the permissive groups.
        assert_eq!(
            OPEN_SOURCE_LICENSE_ROWS[0].0,
            "Essencia · essencia-core · essencia-transport"
        );
        assert_eq!(OPEN_SOURCE_LICENSE_ROWS[0].1, "GPL-3.0-or-later");

        // Every crate and SPDX string the card shows is documented upstream,
        // so the card can never advertise a license the notices file lacks.
        for (names, spdx) in OPEN_SOURCE_LICENSE_ROWS.iter() {
            assert!(
                notices.contains(spdx),
                "notices must document the SPDX string '{spdx}'"
            );
            for crate_name in names.split(" · ") {
                assert!(
                    notices.contains(crate_name),
                    "notices must document '{crate_name}'"
                );
            }
        }

        // The About tab with the licenses card renders cleanly in every mode.
        for mode in [
            crate::app::ThemeMode::Light,
            crate::app::ThemeMode::Dark,
            crate::app::ThemeMode::ExtraDark,
        ] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::About);
            let _ = settings(&state);
        }
    }

    #[test]
    fn custom_model_status_line_reports_ready_set_path_and_missing() {
        assert_eq!(
            custom_model_status_line(None, false, None, false),
            "SET LLM PATH"
        );
        assert_eq!(
            custom_model_status_line(Some("  "), false, None, false),
            "SET LLM PATH"
        );
        assert_eq!(
            custom_model_status_line(Some("/models/m.gguf"), true, None, false),
            "READY"
        );
        assert_eq!(
            custom_model_status_line(Some("/models/m.gguf"), true, Some("  "), true),
            "READY"
        );
        assert_eq!(
            custom_model_status_line(Some("/models/m.gguf"), true, Some("/models/w.bin"), true),
            "READY · STT READY"
        );
        assert_eq!(
            custom_model_status_line(Some("/models/m.gguf"), true, Some("/models/w.bin"), false),
            "READY · STT NOT FOUND"
        );
        assert_eq!(
            custom_model_status_line(Some("/models/m.gguf"), false, Some("/models/w.bin"), true),
            "FILE NOT FOUND"
        );
    }

    #[test]
    fn custom_model_paths_present_requires_model_and_optional_mmproj() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.subsec_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "essencia-custom-fields-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let model = dir.join("model.gguf");
        let mmproj = dir.join("mmproj.gguf");
        std::fs::write(&model, b"gguf").expect("write model");
        std::fs::write(&mmproj, b"mmproj").expect("write mmproj");
        assert!(custom_model_paths_present(&model, None));
        assert!(custom_model_paths_present(&model, Some(&mmproj)));
        assert!(!custom_model_paths_present(&dir.join("missing.gguf"), None));
        assert!(!custom_model_paths_present(
            &model,
            Some(&dir.join("gone.gguf"))
        ));
        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }

    #[test]
    fn settings_custom_preset_renders_model_fields_and_status() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            let base = state.managed_ai.clone();
            update(
                &mut state,
                AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                    preset: ModelPreset::Custom,
                    custom_llm_model: Some("/home/user/models/custom.gguf".to_owned()),
                    ..base
                })),
            );
            assert_eq!(state.managed_ai.preset, ModelPreset::Custom);
            assert_eq!(
                state.managed_ai.custom_llm_model.as_deref(),
                Some("/home/user/models/custom.gguf")
            );
            state.managed_ai_status = Some(crate::app::ManagedAiStatusData {
                snapshot: managed_snapshot_fixture(),
            });
            let _ = settings(&state);

            // Vision wiring: the optional projector persists alongside the
            // model path through the same message.
            let base = state.managed_ai.clone();
            update(
                &mut state,
                AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                    custom_mmproj_model: Some("/home/user/models/mmproj.gguf".to_owned()),
                    ..base
                })),
            );
            assert_eq!(
                state.managed_ai.custom_mmproj_model.as_deref(),
                Some("/home/user/models/mmproj.gguf")
            );
            let _ = settings(&state);

            // STT wiring: the optional whisper.cpp GGML `.bin` persists
            // alongside the model paths through the same message.
            let base = state.managed_ai.clone();
            update(
                &mut state,
                AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                    custom_whisper_model: Some("/home/user/models/whisper.bin".to_owned()),
                    ..base
                })),
            );
            assert_eq!(
                state.managed_ai.custom_whisper_model.as_deref(),
                Some("/home/user/models/whisper.bin")
            );
            let _ = settings(&state);

            // Cleared paths keep the block constructing (SET LLM PATH state).
            let base = state.managed_ai.clone();
            update(
                &mut state,
                AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                    custom_llm_model: None,
                    custom_mmproj_model: None,
                    custom_whisper_model: None,
                    ..base
                })),
            );
            let _ = settings(&state);
        }
    }

    #[test]
    fn hotkey_section_renders_live_bindings_rebind_mode_and_feedback() {
        let mut state = boot_with_theme(ThemeMode::Light);
        // Defaults render the bundled keycaps.
        state.settings_tab = Some(SettingsTab::Hotkeys);
        let _ = settings(&state);
        assert_eq!(state.hotkey_bindings.search.label(), "CTRL+K");

        // Click-to-rebind: the keycap dispatches BeginHotkeyRebind.
        update(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::Search),
        );
        assert_eq!(state.rebinding_hotkey, Some(HotkeyAction::Search));
        let _ = settings(&state); // "PRESS KEYS..." row builds without panic

        // A combo owned by another action shows conflict copy and the row
        // stays in capture mode.
        update(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::ToggleSidebar),
        );
        update(
            &mut state,
            AppMessage::HotkeyCandidate {
                combo: crate::app::HotkeyCombo {
                    command: true,
                    alt: false,
                    super_key: false,
                    shift: false,
                    key: "k".to_owned(),
                },
            },
        );
        let feedback = state
            .hotkey_rebind_feedback
            .clone()
            .expect("conflict feedback");
        assert!(feedback.contains("Spotlight Search"));
        assert_eq!(
            state.rebinding_hotkey,
            Some(HotkeyAction::ToggleSidebar),
            "a rejected combo keeps capture mode open"
        );
        let _ = settings(&state);

        // A valid combo saves and the section re-renders with the new keycap.
        update(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::Search),
        );
        update(
            &mut state,
            AppMessage::HotkeyCandidate {
                combo: crate::app::HotkeyCombo {
                    command: true,
                    alt: false,
                    super_key: false,
                    shift: false,
                    key: "j".to_owned(),
                },
            },
        );
        assert_eq!(state.hotkey_bindings.search.label(), "CTRL+J");
        assert_eq!(state.rebinding_hotkey, None);
        let _ = settings(&state);
    }

    #[test]
    fn hotkey_reset_and_escape_cancel_round_trip_through_the_view() {
        let mut state = boot_with_theme(ThemeMode::Light);
        state.settings_tab = Some(SettingsTab::Hotkeys);
        update(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::ToggleSidebar),
        );
        update(
            &mut state,
            AppMessage::HotkeyCandidate {
                combo: crate::app::HotkeyCombo {
                    command: false,
                    alt: true,
                    super_key: false,
                    shift: false,
                    key: "b".to_owned(),
                },
            },
        );
        assert!(state.hotkey_bindings.sidebar.alt);
        let _ = settings(&state);

        // Esc from the keyboard mapper cancels capture mode.
        update(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.rebinding_hotkey, None);

        // Reset restores the bundled table.
        update(&mut state, AppMessage::ResetHotkeyBindings);
        assert_eq!(state.hotkey_bindings, crate::app::HotkeyBindings::default());
        let _ = settings(&state);
    }

    #[test]
    fn global_shortcuts_card_renders_across_all_backend_tiers() {
        // Every detected backend renders — and the rebind-capture state
        // renders over it — without ever panicking on missing detail/snippet
        // data (Tier 3 cosmic has no bind format; Tier 3 niri adds Apply).
        let statuses = [
            crate::app::GlobalHotkeyStatus::default(),
            crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::Native,
                detail: None,
            },
            crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::WaylandPortal,
                detail: None,
            },
            crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::CompositorConfig,
                detail: Some("niri".to_owned()),
            },
            crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::CompositorConfig,
                detail: Some("hyprland".to_owned()),
            },
            crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::CompositorConfig,
                detail: Some("cosmic".to_owned()),
            },
        ];
        for status in statuses {
            for rebinding in [None, Some(GlobalHotkeyAction::Capture)] {
                let mut state = boot_with_theme(ThemeMode::Dark);
                state.settings_tab = Some(SettingsTab::Hotkeys);
                state.global_hotkey_status = status.clone();
                state.rebinding_global_hotkey = rebinding;
                state.global_hotkey_rebind_feedback = Some(
                    "SUPER+ALT+R is already bound to Global Voice Recording - pick another combo."
                        .to_owned(),
                );
                let _ = settings(&state);
            }
        }
    }

    #[test]
    fn global_rebind_flow_conflicts_rejects_ctrl_saves_and_resets() {
        let mut state = boot_with_theme(ThemeMode::Light);
        state.settings_tab = Some(SettingsTab::Hotkeys);
        update(
            &mut state,
            AppMessage::BeginGlobalHotkeyRebind(GlobalHotkeyAction::Capture),
        );
        assert_eq!(
            state.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Capture)
        );
        let _ = settings(&state);

        // Conflict with the Search default: capture stays open, copy names both sides.
        let _ = update_with_effects(
            &mut state,
            AppMessage::CommitGlobalHotkeyRebind {
                combo: crate::app::HotkeyCombo {
                    command: false,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: "k".to_owned(),
                },
            },
        );
        let feedback = state
            .global_hotkey_rebind_feedback
            .clone()
            .expect("conflict copy");
        assert!(feedback.contains("SUPER+ALT+K"));
        assert!(feedback.contains("Global Search"));
        assert_eq!(
            state.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Capture)
        );

        // Ctrl-bearing combos are rejected by the runtime contract.
        let _ = update_with_effects(
            &mut state,
            AppMessage::CommitGlobalHotkeyRebind {
                combo: crate::app::HotkeyCombo {
                    command: true,
                    super_key: true,
                    alt: false,
                    shift: false,
                    key: "e".to_owned(),
                },
            },
        );
        assert_eq!(
            state.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Capture)
        );

        // A free Super+Alt+T saves, clears capture, and persists the table.
        let effects = update_with_effects(
            &mut state,
            AppMessage::CommitGlobalHotkeyRebind {
                combo: crate::app::HotkeyCombo {
                    command: false,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: "t".to_owned(),
                },
            },
        );
        assert_eq!(state.global_hotkey_bindings.capture.key, "t");
        assert_eq!(state.rebinding_global_hotkey, None);
        assert!(state.global_hotkey_rebind_feedback.is_none());
        assert!(matches!(
            effects.as_slice(),
            [crate::app::AppEffect::StoreSaveGlobalHotkeys { .. }]
        ));

        // Reset restores the bundled table.
        update(&mut state, AppMessage::ResetGlobalHotkeyBindings);
        assert_eq!(
            state.global_hotkey_bindings,
            crate::app::GlobalHotkeyBindings::default()
        );
        let _ = settings(&state);
    }

    #[test]
    fn portal_and_niri_messages_emit_hotkey_family_effects() {
        let mut state = boot_with_theme(ThemeMode::Light);
        assert_eq!(
            update_with_effects(&mut state, AppMessage::OpenGlobalShortcutPortal),
            vec![crate::app::AppEffect::OpenGlobalShortcutPortal]
        );
        let effects = update_with_effects(&mut state, AppMessage::ApplyNiriGlobalHotkeys);
        assert_eq!(effects.len(), 1);
        assert!(effects[0].is_hotkey());
        match &effects[0] {
            crate::app::AppEffect::ApplyNiriGlobalHotkeys { bindings } => {
                assert_eq!(
                    *bindings,
                    crate::app::GlobalHotkeyBindings::default().encode()
                );
            }
            other => panic!("expected the Niri apply effect, got {other:?}"),
        }
    }
}
