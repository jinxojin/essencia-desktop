//! Integration tests across the 5-layer boundaries: pure app state drives
//! theme selection, boundary stub types stay inert, layer isolation is
//! enforced by source inspection, MCP sync stays honestly offline, and the
//! Essential Space mock flows work end-to-end.

use essencia::app::{
    self, AppMessage, AppState, CaptureKind, CaptureMessage, ThemeMode, ViewLoadState,
    WorkspaceView, boot, boot_with_theme, captures_in_collection, library_filtered_captures,
    open_task_count, search_captures, search_tasks, selected_capture, update,
};
use essencia::database::DatabaseConfig;
use essencia::integrations::{IntegrationRegistry, sample_captures, sync_info};
use essencia::platform::PlatformTarget;
use essencia::services::{
    OfflineMcpAdapter, ServiceRegistry, ServiceTaskStatus, SpaceService, SyncAdapter,
};
use essencia::ui::theme::{DARK_TOKENS, EXTRA_DARK_TOKENS, LIGHT_TOKENS, palette_for, theme_for};

#[test]
fn app_state_transitions_drive_theme_selection() {
    let mut state = boot();
    assert_eq!(
        theme_for(state.theme).palette(),
        palette_for(ThemeMode::Light)
    );

    update(&mut state, AppMessage::ToggleTheme);
    assert_eq!(state.theme, ThemeMode::Dark);
    assert_eq!(
        theme_for(state.theme).palette(),
        palette_for(ThemeMode::Dark)
    );

    // Nested Extra Dark tier under Dark mode.
    update(&mut state, AppMessage::ToggleExtraDark);
    assert_eq!(state.theme, ThemeMode::ExtraDark);
    assert_eq!(
        theme_for(state.theme).palette(),
        palette_for(ThemeMode::ExtraDark)
    );

    assert_eq!(
        theme_for(ThemeMode::Light).palette().primary,
        essencia::ui::theme::parse_hex(LIGHT_TOKENS.accent)
    );
    assert_eq!(
        theme_for(ThemeMode::Dark).palette().primary,
        essencia::ui::theme::parse_hex(DARK_TOKENS.accent)
    );
    assert_eq!(
        theme_for(ThemeMode::ExtraDark).palette().primary,
        essencia::ui::theme::parse_hex(EXTRA_DARK_TOKENS.accent)
    );
}

#[test]
fn extra_dark_preference_selects_the_dark_tier_from_light() {
    let mut state = boot();
    state.extra_dark_preferred = true;
    update(&mut state, AppMessage::ToggleTheme);
    assert_eq!(state.theme, ThemeMode::ExtraDark);
    // The OLED tier keeps the shared signal accent and defines the
    // Essential Yellow tokens like every other palette.
    assert_eq!(EXTRA_DARK_TOKENS.accent, LIGHT_TOKENS.accent);
    assert!(!EXTRA_DARK_TOKENS.essential_yellow.is_empty());
    assert!(!DARK_TOKENS.essential_yellow.is_empty());
    assert!(!LIGHT_TOKENS.essential_yellow.is_empty());
}

#[test]
fn boundary_stubs_are_inert() {
    assert_eq!(DatabaseConfig::PLACEHOLDER.filename, "essencia.db");
    assert_eq!(IntegrationRegistry::new(), IntegrationRegistry::default());
    assert!(IntegrationRegistry::new().enabled.is_empty());
    assert_eq!(ServiceRegistry::new(), ServiceRegistry);
    assert!(!PlatformTarget::detect().os.is_empty());
}

fn read_source(rel: &str) -> String {
    std::fs::read_to_string(format!("{}/{}", env!("CARGO_MANIFEST_DIR"), rel))
        .unwrap_or_else(|err| panic!("cannot read {rel}: {err}"))
}

/// Remove `//` and `//!` doc/comment lines so isolation checks inspect real
/// code only.
fn strip_comment_lines(source: &str) -> String {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn app_layer_stays_pure_rust() {
    for rel in [
        "src/app/mod.rs",
        "src/app/domain.rs",
        "src/app/mcp_runtime.rs",
        "src/app/store_runtime.rs",
        "src/app/ai_runtime.rs",
        "src/app/ipc_runtime.rs",
        "src/app/lan_listener.rs",
        "src/app/queries.rs",
        "src/app/reminders.rs",
        "src/app/handlers/mod.rs",
        "src/app/handlers/captures.rs",
        "src/app/handlers/ai.rs",
        "src/app/handlers/peer_sync.rs",
        "src/app/handlers/mcp.rs",
        "src/app/handlers/hotkeys.rs",
        "src/app/handlers/backup.rs",
        "src/app/tests/mod.rs",
        "src/app/tests/captures.rs",
        "src/app/tests/ai.rs",
        "src/app/tests/peer_sync.rs",
        "src/app/tests/settings.rs",
    ] {
        let source = strip_comment_lines(&read_source(rel));
        assert!(
            !source.contains("use iced") && !source.contains("iced::"),
            "{rel} must not import iced"
        );
        assert!(
            !source.contains("crate::integrations"),
            "{rel} must not import the integrations layer"
        );
        assert!(
            !source.contains("crate::database"),
            "{rel} must not import the database layer"
        );
        assert!(
            !source.contains("crate::platform"),
            "{rel} must not import the platform layer (media goes through crate::services)"
        );
        assert!(
            !source.contains("crate::ui"),
            "{rel} must not import the UI layer"
        );
        assert!(
            !source.contains("reqwest::")
                && !source.contains("keyring::")
                && !source.contains("sqlx::"),
            "{rel} must not touch HTTP, keyring, or sqlx directly"
        );
    }
}

#[test]
fn database_layer_never_imports_upper_layers() {
    for rel in [
        "src/database/mod.rs",
        "src/database/queries.rs",
        "src/database/fts.rs",
    ] {
        let source = strip_comment_lines(&read_source(rel));
        assert!(
            !source.contains("use iced") && !source.contains("iced::"),
            "{rel} must not import iced"
        );
        assert!(
            !source.contains("crate::ui"),
            "{rel} must not import the UI layer"
        );
        assert!(
            !source.contains("crate::app"),
            "{rel} must not import the app layer"
        );
        assert!(
            !source.contains("crate::services"),
            "{rel} must not import the services layer"
        );
        assert!(
            !source.contains("crate::integrations"),
            "{rel} must not import the integrations layer"
        );
    }
}

#[test]
fn platform_layer_never_imports_upper_layers() {
    for rel in [
        "src/platform/mod.rs",
        "src/platform/screenshot.rs",
        "src/platform/audio.rs",
        "src/platform/clipboard.rs",
        "src/platform/hardware.rs",
        "src/platform/global_hotkeys.rs",
    ] {
        let source = strip_comment_lines(&read_source(rel));
        assert!(
            !source.contains("use iced") && !source.contains("iced::"),
            "{rel} must not import iced"
        );
        assert!(
            !source.contains("crate::ui"),
            "{rel} must not import the UI layer"
        );
        assert!(
            !source.contains("crate::app"),
            "{rel} must not import the app layer"
        );
        assert!(
            !source.contains("crate::services"),
            "{rel} must not import the services layer"
        );
        assert!(
            !source.contains("crate::database"),
            "{rel} must not import the database layer"
        );
        assert!(
            !source.contains("crate::integrations"),
            "{rel} must not import the integrations layer"
        );
    }
}

#[test]
fn services_and_integrations_layers_stay_one_way() {
    for rel in [
        "src/services/mod.rs",
        "src/services/ai.rs",
        "src/services/ai_catalog.rs",
        "src/services/ai_supervisor/mod.rs",
        "src/services/ai_supervisor/llama_installer.rs",
        "src/services/ai_supervisor/whisper_installer.rs",
        "src/services/media.rs",
        "src/services/blobs.rs",
        "src/services/mcp.rs",
        "src/services/store.rs",
        "src/services/peer_sync.rs",
        "src/services/datetime.rs",
        "src/services/core.rs",
        "src/services/export.rs",
        "src/services/backup.rs",
    ] {
        let services = strip_comment_lines(&read_source(rel));
        assert!(!services.contains("use iced") && !services.contains("iced::"));
        assert!(!services.contains("crate::ui"));
        assert!(!services.contains("crate::app"));
    }
    let services_root = strip_comment_lines(&read_source("src/services/mod.rs"));
    assert!(
        services_root.contains("crate::integrations"),
        "services may delegate downward to integrations"
    );
    // The Layer-3 media facade delegates screen/clipboard/audio capture down
    // to crate::platform — the app layer only ever reaches media through the
    // opaque AiRuntime, never platform directly.
    let media_facade = strip_comment_lines(&read_source("src/services/media.rs"));
    assert!(
        media_facade.contains("crate::platform"),
        "services/media.rs must delegate capture to the platform layer"
    );
    assert!(
        !media_facade.contains("crate::database") && !media_facade.contains("crate::integrations"),
        "services/media.rs may import ONLY crate::platform"
    );

    for rel in [
        "src/integrations/mod.rs",
        "src/integrations/mock.rs",
        "src/integrations/peer_sync.rs",
        "src/integrations/peer_transport.rs",
        "src/integrations/ai/mod.rs",
        "src/integrations/ai/whisper.rs",
        "src/integrations/ai/llm.rs",
        "src/integrations/ai/catalog.rs",
        "src/integrations/ai/downloader.rs",
        "src/integrations/mcp/mod.rs",
        "src/integrations/mcp/types.rs",
        "src/integrations/mcp/keyring.rs",
        "src/integrations/mcp/oauth.rs",
        "src/integrations/mcp/client.rs",
    ] {
        let source = strip_comment_lines(&read_source(rel));
        assert!(!source.contains("use iced") && !source.contains("iced::"));
        assert!(!source.contains("crate::ui"));
        assert!(!source.contains("crate::app"));
        assert!(!source.contains("crate::services"));
        assert!(!source.contains("crate::database"));
    }
    // The Milestone-C catalog/downloader modules take models/bin dirs as
    // parameters and must not reach up into the platform layer either.
    for rel in [
        "src/integrations/ai/catalog.rs",
        "src/integrations/ai/downloader.rs",
    ] {
        let source = strip_comment_lines(&read_source(rel));
        assert!(
            !source.contains("crate::platform"),
            "{rel} must not import the platform layer"
        );
    }
}

#[test]
fn ui_layer_touches_only_app_and_iced() {
    for rel in [
        "src/ui/mod.rs",
        "src/ui/keyboard.rs",
        "src/ui/views/mod.rs",
        "src/ui/views/sidebar.rs",
        "src/ui/views/for_you.rs",
        "src/ui/views/library.rs",
        "src/ui/views/inspector.rs",
        "src/ui/views/trash.rs",
        "src/ui/views/collections.rs",
        "src/ui/views/modals.rs",
        "src/ui/views/settings/mod.rs",
        "src/ui/views/settings/appearance.rs",
        "src/ui/views/settings/local_ai.rs",
        "src/ui/views/settings/hotkeys.rs",
        "src/ui/views/settings/storage.rs",
        "src/ui/views/settings/peer_sync.rs",
        "src/ui/views/settings/integrations.rs",
        "src/ui/views/settings/about.rs",
        "src/ui/views/media.rs",
        "src/ui/components/surfaces.rs",
        "src/ui/components/controls.rs",
        "src/ui/components/feedback.rs",
        "src/ui/components/state.rs",
        "src/ui/components/mod.rs",
        "src/ui/theme/mod.rs",
        "src/ui/theme/styles.rs",
        "src/ui/theme/fonts.rs",
        "src/ui/motion/mod.rs",
    ] {
        let source = strip_comment_lines(&read_source(rel));
        assert!(
            !source.contains("crate::integrations"),
            "{rel} must not import the integrations layer"
        );
        assert!(
            !source.contains("crate::database"),
            "{rel} must not import the database layer"
        );
        assert!(
            !source.contains("crate::services"),
            "{rel} must not import the services layer"
        );
        assert!(
            !source.contains("reqwest::")
                && !source.contains("keyring::")
                && !source.contains("sqlx::"),
            "{rel} must not import network, keyring, or database crates"
        );
    }
}

#[test]
fn offline_sync_metadata_is_honest() {
    let info = sync_info();
    assert!(!info.connected);
    assert_eq!(info.mode_label, "LOCAL · MCP OFFLINE");
    assert!(info.note.contains("No Essential Space MCP server"));
    assert!(info.note.contains("synthetic"));
}

#[test]
fn mock_sample_data_is_synthetic_and_covers_all_kinds() {
    let captures = sample_captures();
    assert_eq!(captures.len(), 28);
    for (kind, expected) in [("note", 8), ("voice", 6), ("screenshot", 7), ("web", 7)] {
        assert_eq!(
            captures.iter().filter(|c| c.kind == kind).count(),
            expected,
            "sample {kind} count"
        );
    }
    assert_eq!(
        captures
            .iter()
            .filter(|c| c.audio_duration.is_some())
            .count(),
        6
    );
    assert!(captures.iter().any(|c| c.image_caption.is_some()));
    assert!(captures.iter().any(|c| !c.links.is_empty()));
    assert!(
        captures
            .iter()
            .filter(|c| c.kind == "web")
            .all(|c| c.links.iter().any(|l| l.domain == "example.com"))
    );
    assert!(captures.iter().any(|c| !c.collection_ids.is_empty()));
    assert!(captures.iter().any(|c| !c.related_ids.is_empty()));
    let image_keys: Vec<&str> = captures
        .iter()
        .filter_map(|c| c.image_asset.as_deref())
        .collect();
    assert_eq!(image_keys.len(), 9, "captures carrying sample images");
    for key in [
        "calendar_invite",
        "code_snippet",
        "espresso_recipe",
        "benchmark_chart",
        "desk_blueprint",
    ] {
        assert!(image_keys.contains(&key), "missing sample image key: {key}");
    }
    assert!(
        captures
            .iter()
            .all(|c| c.title.contains("Sample") || c.title.contains("sample"))
    );

    assert_eq!(essencia::integrations::sample_tasks().len(), 12);
    assert_eq!(essencia::integrations::sample_events().len(), 6);
    let collections = essencia::integrations::sample_collections();
    assert_eq!(collections.len(), 5);
    assert_eq!(collections.iter().filter(|c| c.kind == "manual").count(), 3);
    assert_eq!(collections.iter().filter(|c| c.kind == "smart").count(), 2);
    assert!(collections.iter().all(|c| c.name.contains("Sample")));
    assert!(
        collections
            .iter()
            .all(|c| (c.kind == "smart") == c.rule.is_some())
    );
}

#[test]
fn space_service_delegates_sample_data_to_app_state() {
    let service = SpaceService::new();
    let state = boot();
    assert_eq!(state.captures.len(), service.captures().len());
    assert_eq!(state.tasks.len(), service.tasks().len());
    assert_eq!(state.events.len(), service.events().len());
    assert_eq!(state.collections.len(), service.collections().len());
    assert_eq!(
        open_task_count(&state),
        service
            .tasks()
            .iter()
            .filter(|t| t.status != ServiceTaskStatus::Completed)
            .count()
    );
}

#[test]
fn sync_adapter_boundary_is_pluggable_and_sequenced() {
    let mut service = SpaceService::new();
    let a = service.record_change("quick-capture", "Added sample note".to_owned());
    let b = service.record_change("task-toggle", "Completed sample task".to_owned());
    assert_eq!(a.seq, 1);
    assert_eq!(b.seq, 2);
    assert_eq!(service.pending_changes().len(), 2);
    assert!(!service.sync_status().connected);

    let mut adapter: Box<dyn SyncAdapter> = Box::new(OfflineMcpAdapter::default());
    let record = adapter.record_change("search", "Query recorded".to_owned());
    assert_eq!(record.seq, 1);
    assert!(!adapter.status().connected);
    adapter.reset();
    assert!(adapter.pending_changes().is_empty());
}

#[test]
fn end_to_end_essential_space_flow() {
    let mut state = boot();

    // Quick capture.
    update(&mut state, AppMessage::SelectNav(WorkspaceView::ForYou));
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Sample idea".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureBodyChanged(
            "Generic synthetic body".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert_eq!(state.captures.len(), 29);
    assert_eq!(state.captures.last().unwrap().kind, CaptureKind::Note);

    // Clipboard capture.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CaptureClipboard),
    );
    assert_eq!(state.captures.len(), 30);
    assert!(state.clipboard_preview.is_none());

    // Task toggle.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleTaskComplete("task-1".to_owned())),
    );
    assert_eq!(open_task_count(&state), 7);

    // Collection create + membership toggle.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CreateCollection("Sample pile".to_owned())),
    );
    let collection_id = state.collections.last().unwrap().id.clone();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleCollectionMembership {
            capture_id: "cap-note-1".to_owned(),
            collection_id: collection_id.clone(),
        }),
    );
    assert!(
        captures_in_collection(&state, &collection_id)
            .iter()
            .any(|c| c.id == "cap-note-1")
    );

    // Search + inspector selection.
    update(
        &mut state,
        AppMessage::SearchQueryChanged("voice".to_owned()),
    );
    assert!(!search_captures(&state, "voice").is_empty());
    assert!(!search_tasks(&state, "sample").is_empty());
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-web-1".to_owned())),
    );
    assert_eq!(
        selected_capture(&state).map(|c| c.id.as_str()),
        Some("cap-web-1")
    );

    // Delete a capture.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteCapture("cap-shot-1".to_owned())),
    );
    assert_eq!(state.captures.len(), 29);

    // Every mutating action recorded a pending change; sync stays offline.
    assert!(!state.pending_changes.is_empty());
    assert!(!state.sync_status.connected);
    assert_eq!(state.sync_status.mode_label, "LOCAL · MCP OFFLINE");
    assert_eq!(
        state.pending_changes.len(),
        state.service.pending_changes().len()
    );

    // Reset restores pristine sample data and empties the pending queue.
    let pristine: AppState = boot();
    update(&mut state, AppMessage::ResetMockData);
    assert_eq!(state.captures, pristine.captures);
    assert_eq!(state.tasks, pristine.tasks);
    assert_eq!(state.collections, pristine.collections);
    assert!(state.pending_changes.is_empty());
    assert_eq!(state.service, SpaceService::new());
    assert_eq!(state, pristine);
}

#[test]
fn view_load_state_simulations_round_trip() {
    let mut state = boot_with_theme(ThemeMode::Dark);
    update(&mut state, AppMessage::SimulateLoading);
    assert_eq!(state.load_state, ViewLoadState::Loading);
    update(
        &mut state,
        AppMessage::SimulateError("mock failure".to_owned()),
    );
    assert_eq!(
        state.load_state,
        ViewLoadState::Error("mock failure".to_owned())
    );
    update(&mut state, AppMessage::DismissError);
    assert_eq!(state.load_state, ViewLoadState::Ready);
    update(&mut state, AppMessage::SimulateEmpty);
    assert_eq!(state.load_state, ViewLoadState::Empty);
    assert_eq!(state.theme, ThemeMode::Dark);
}

#[test]
fn initial_status_is_honest_about_local_offline_space() {
    let state = boot();
    assert_eq!(state.status, app::INITIAL_STATUS);
    assert!(state.status.contains("MCP offline"));
    assert!(state.status.contains("synthetic"));
}

#[test]
fn search_typing_never_pollutes_pending_sync_mutations() {
    let mut state = boot();
    for query in ["voice", "sample", ""] {
        update(&mut state, AppMessage::SearchQueryChanged(query.to_owned()));
    }
    assert!(state.pending_changes.is_empty());
    assert_eq!(
        state.pending_changes.len(),
        state.service.pending_changes().len()
    );
}

#[test]
fn library_filter_helper_narrows_grid_from_pure_state() {
    let mut state = boot();
    assert_eq!(
        library_filtered_captures(&state).len(),
        state.captures.len()
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectLibraryFilter(Some(
            CaptureKind::Screenshot,
        ))),
    );
    let shots = library_filtered_captures(&state);
    assert_eq!(shots.len(), 7);
    assert_eq!(shots[0].kind, CaptureKind::Screenshot);
}

/// Recursively list every `.rs` file under a repo-relative directory,
/// sorted, so new files are covered automatically (no hardcoded-list blind
/// spot). Paths are normalized to forward slashes.
fn list_rs_files(rel_dir: &str) -> Vec<String> {
    let root = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), rel_dir);
    let mut files = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(&root)];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)
            .unwrap_or_else(|err| panic!("cannot read {}: {err}", dir.display()))
        {
            let entry = entry.unwrap_or_else(|err| panic!("dir entry error: {err}"));
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let rel = path
                    .strip_prefix(env!("CARGO_MANIFEST_DIR"))
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push(rel);
            }
        }
    }
    files.sort();
    files
}

/// ADR-0008 layer gate: the shared `essencia-core` crate is reachable only
/// from the services (L5) and integrations (L4) layers — plus, since the
/// Phase A3 amendment (ADR-0008 §Amendment), the single pure-derivation
/// entry point `essencia_core::derive` from the app (L1) layer. `ui`,
/// `database`, `platform`, and the crate roots must never import it.
#[test]
fn essencia_core_is_reachable_only_from_services_integrations_and_app_derive() {
    let files = list_rs_files("src");
    let sweep_total = files.len();
    assert!(
        sweep_total >= 40,
        "source sweep found only {sweep_total} files"
    );
    let mut scanned = 0;
    let mut app_derive_users = 0;
    for rel in files {
        if rel.starts_with("src/services/") || rel.starts_with("src/integrations/") {
            continue;
        }
        let source = strip_comment_lines(&read_source(&rel));
        if rel.starts_with("src/app/") {
            // Narrow Phase A3 exception: app may reach ONLY the pure
            // derivation module, in the spelled-out `essencia_core::derive`
            // form. Any other core module leaks domain/sync types into L1.
            let rest = source.replace("essencia_core::derive", "");
            assert!(
                !rest.contains("essencia_core"),
                "{rel} may import ONLY `essencia_core::derive` — every other \
                 essencia_core module stays forbidden (ADR-0008 Phase A3 amendment)"
            );
            if source.contains("essencia_core::derive") {
                app_derive_users += 1;
            }
        } else {
            assert!(
                !source.contains("essencia_core"),
                "{rel} must not import the shared essencia-core crate — only \
                 src/services and src/integrations may (ADR-0008 layer gate), \
                 and src/app only `essencia_core::derive` (Phase A3)"
            );
        }
        scanned += 1;
    }
    assert!(scanned >= 30, "isolation sweep covered {scanned} files");
    assert!(
        app_derive_users >= 1,
        "src/app/ must actually consume essencia_core::derive (Phase A3 wiring)"
    );
}

/// ADR-0009 layer gate: `essencia-transport` (framing/blobs codecs) is
/// reachable only from services (L5) and integrations (L4); the `iroh` /
/// `mdns-sd` networking crates only from integrations (L4) — covering
/// `src/integrations/peer_transport.rs`; `qrcode` only from services
/// (L5, QR rendering in `PeerSyncService`). `app`, `ui`, `database`, and
/// `platform` must never name any of them.
#[test]
fn essencia_transport_iroh_and_qrcode_stay_layer_isolated() {
    let files = list_rs_files("src");
    let mut transport_users = 0;
    let mut network_users = 0;
    let mut qr_users = 0;
    for rel in &files {
        let source = strip_comment_lines(&read_source(rel));
        let uses_transport =
            source.contains("essencia_transport::") || source.contains("use essencia_transport");
        let uses_network = source.contains("iroh::")
            || source.contains("use iroh")
            || source.contains("mdns_sd::")
            || source.contains("use mdns_sd");
        let uses_qr = source.contains("qrcode::");
        if uses_transport {
            transport_users += 1;
            assert!(
                rel.starts_with("src/services/") || rel.starts_with("src/integrations/"),
                "{rel} must not import essencia_transport — only services/integrations may (ADR-0009)"
            );
        }
        if uses_network {
            network_users += 1;
            assert!(
                rel.starts_with("src/integrations/"),
                "{rel} must not import iroh/mdns_sd — only integrations may (ADR-0009)"
            );
        }
        if uses_qr {
            qr_users += 1;
            assert!(
                rel.starts_with("src/services/"),
                "{rel} must not import qrcode — only services may (ADR-0009)"
            );
        }
    }
    assert!(
        files.len() >= 40,
        "source sweep found only {} files",
        files.len()
    );
    assert!(
        transport_users >= 2,
        "essencia_transport must be consumed by services + integrations transport (found {transport_users})"
    );
    assert!(
        network_users >= 1,
        "iroh/mdns_sd must be consumed by the integrations transport (found {network_users})"
    );
    assert!(
        qr_users >= 1,
        "qrcode must be consumed by the services QR renderer (found {qr_users})"
    );
    // The wire constants live in the Layer-4 transport, verbatim.
    let transport = strip_comment_lines(&read_source("src/integrations/peer_transport.rs"));
    assert!(
        transport.contains("essencia-sync/v1"),
        "peer_transport.rs must speak ALPN essencia-sync/v1"
    );
    assert!(
        transport.contains("_essencia-sync._tcp.local."),
        "peer_transport.rs must advertise _essencia-sync._tcp.local."
    );
    assert!(
        transport.contains("essencia-pair/v1"),
        "peer_transport.rs must register the essencia-pair/v1 ALPN"
    );
}

/// Step 5 parity sweep: `CORE_VERSION` reaches the UI only through Layer 5
/// (`services::core`) into app state, and the Layer-5 GGUF probe classifies
/// the Custom slots without the UI ever naming the services layer.
#[test]
fn core_version_and_gguf_probe_parity_across_layers() {
    use essencia::app::{GgufKindData, ToastTone};
    use essencia::services::ai_catalog::{GgufKind, probe_gguf_header};

    // CORE_VERSION parity: upstream constant == Layer-5 re-export == the
    // value carried in boot app state (what Settings → About renders).
    assert_eq!(essencia::services::core::CORE_VERSION, "1.0.0");
    let state = boot();
    assert_eq!(state.core_version, essencia::services::core::CORE_VERSION);
    assert_eq!(state.app_version, env!("CARGO_PKG_VERSION"));

    // GGUF probe parity through the public Layer-5 surface.
    let mut text_bytes = Vec::new();
    text_bytes.extend_from_slice(b"GGUF");
    text_bytes.extend_from_slice(&3u32.to_le_bytes());
    text_bytes.extend_from_slice(&1u64.to_le_bytes());
    text_bytes.extend_from_slice(&0u64.to_le_bytes());
    let name = "token_embd.weight";
    text_bytes.extend_from_slice(&(name.len() as u64).to_le_bytes());
    text_bytes.extend_from_slice(name.as_bytes());
    text_bytes.extend_from_slice(&0u32.to_le_bytes());
    text_bytes.extend_from_slice(&0u32.to_le_bytes());
    text_bytes.extend_from_slice(&0u64.to_le_bytes());
    assert_eq!(
        probe_gguf_header(&text_bytes),
        essencia::services::GgufProbe::Text
    );
    assert_eq!(
        GgufKindData::from(GgufKind::Text),
        GgufKindData::Text,
        "app mirror matches the Layer-5 verdict"
    );
    assert_eq!(
        probe_gguf_header(b"not a gguf"),
        essencia::services::GgufProbe::Unknown
    );

    // Toast state is pure app data: errors pin, info does not.
    let mut toast_state = boot();
    essencia::app::show_error_toast(&mut toast_state, "sync failed".to_owned());
    let toast = toast_state.toast.clone().expect("error toast showing");
    assert!(toast.is_pinned());
    assert_eq!(toast.tone, ToastTone::Error);
}

fn hex_color_literals(source: &str) -> Vec<String> {
    source
        .match_indices('#')
        .filter_map(|(idx, _)| {
            let rest = &source[idx + 1..];
            let hex_len = rest.chars().take_while(|c| c.is_ascii_hexdigit()).count();
            (hex_len == 6 || hex_len == 8).then(|| source[idx..idx + 1 + hex_len].to_owned())
        })
        .collect()
}

fn inline_style_closures(source: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    let mut line = 1;
    let mut from = 0;
    while let Some(idx) = source[from..].find(".style(") {
        let abs = from + idx;
        line += source[from..abs].matches('\n').count();
        let after = &source[abs + ".style(".len()..];
        if after.trim_start().starts_with('|') {
            hits.push(line);
        }
        from = abs + ".style(".len();
    }
    hits
}

fn display_font_sizes_below_28(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut bad = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        if !line.contains("DISPLAY_FONT") {
            continue;
        }
        let lo = n.saturating_sub(3);
        let hi = (n + 3).min(lines.len());
        for window in &lines[lo..hi] {
            let mut from = 0;
            while let Some(idx) = window[from..].find(".size(") {
                let rest = &window[from + idx + ".size(".len()..];
                let digits: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if let Ok(size) = digits.parse::<f32>()
                    && size < 28.0
                {
                    bad.push(format!(
                        "line {}: DISPLAY_FONT chained with .size({digits})",
                        n + 1
                    ));
                }
                from += idx + ".size(".len();
            }
        }
    }
    bad
}

/// Desktop §0 design rules (AGENTS.md rule 5 + essential-design skill):
/// views carry no hardcoded colors, no inline style closures, and the Doto
/// display face never renders below 28px. Scans the whole views tree so new
/// files are covered automatically.
#[test]
fn views_follow_desktop_zero_design_rules() {
    let files = list_rs_files("src/ui/views");
    let views_total = files.len();
    assert!(
        views_total >= 10,
        "views sweep found only {views_total} files"
    );
    for rel in files {
        let source = strip_comment_lines(&read_source(&rel));
        let hexes = hex_color_literals(&source);
        assert!(
            hexes.is_empty(),
            "{rel}: hardcoded hex color literals {hexes:?} — colors come from \
             design/TOKENS.toml via parse_hex(tokens.*) (AGENTS.md rule 5)"
        );
        let styles = inline_style_closures(&source);
        assert!(
            styles.is_empty(),
            "{rel}: inline `.style(| ...)` closures at lines {styles:?} — widget \
             styles belong in src/ui/theme/styles.rs (AGENTS.md rule 5)"
        );
        let small = display_font_sizes_below_28(&source);
        assert!(
            small.is_empty(),
            "{rel}: DISPLAY_FONT (Doto) used below 28px — {small:?} (Doto rule: \
             weight 400-500, size >= 28px only)"
        );
    }
}
