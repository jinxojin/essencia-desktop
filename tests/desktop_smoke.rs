//! Headless end-to-end desktop smoke harness (`essencia-desktop`).
//!
//! Exercises the exact desktop runtime stack (`AppState`, `update_with_effects`,
//! `StoreRuntime` SQLite/FTS5, `AiRuntime`, `IpcServer`, and Iced root view
//! builders) in isolated temp workspaces without touching `~/.local/share/essencia`
//! or requiring a Wayland compositor display server.
//!
//! Fast deterministic checks run under `cargo test --test desktop_smoke`.
//! Live Quality 4B inference runs on demand via:
//! `AWS_LC_SYS_USE_SYSTEM=0 cargo test --test desktop_smoke -- --ignored --nocapture`

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use essencia::app::{
    self, AiCustomPathField, AiEffect, AiMessage, AiRuntime, AppEffect, AppMessage, AppState,
    BackupEffect, BackupMessage, CaptureMessage, ForYouBucket, HiddenCaptureIds, HotkeyAction,
    HotkeyCombo, HotkeyMessage, ModelPreset, PeerSyncMessage, SettingsTab, StoreOpenTarget,
    StoreRuntime, TaskStatus, ThemeMode, WorkspaceView, completed_tasks, for_you_snapshot,
    open_task_count, update_with_effects,
};
#[cfg(any(unix, windows))]
use essencia::app::{TriggerCommand, trigger_to_app_message};
use essencia::services::MemorySyncSecretStore;
#[cfg(any(unix, windows))]
use essencia::services::{IpcServer, send_trigger};
use essencia::ui::motion::MotionState;
use essencia::ui::{LaunchOptions, views};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempWorkspace {
    dir: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> Self {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "essencia_desktop_smoke_{label}_{}_{}",
            std::process::id(),
            seq
        ));
        std::fs::create_dir_all(&dir).expect("create temp smoke workspace");
        Self { dir }
    }

    fn db_path(&self) -> PathBuf {
        self.dir.join("essencia.db")
    }

    #[cfg(any(unix, windows))]
    fn socket_path(&self) -> PathBuf {
        self.dir.join("essencia_smoke.sock")
    }

    fn exports_dir(&self) -> PathBuf {
        let dir = self.dir.join("exports");
        let _ = std::fs::create_dir_all(&dir);
        dir
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Drives real `AppState`, `StoreRuntime` (isolated SQLite file + in-memory
/// secrets), `AiRuntime`, and Iced view rendering synchronously in tests.
struct DesktopHarness {
    rt: tokio::runtime::Runtime,
    app: AppState,
    motion: MotionState,
    store: StoreRuntime,
    ai_runtime: AiRuntime,
    exports_dir: Option<PathBuf>,
    live_ai: bool,
    emitted_ai_effects: Vec<AiEffect>,
}

impl DesktopHarness {
    fn open(db_path: &Path) -> Self {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build tokio runtime");
        let options = LaunchOptions {
            db_path: Some(db_path.to_string_lossy().into_owned()),
            no_motion: true,
            ..LaunchOptions::default()
        };
        let app = options.boot();
        let motion = MotionState::from_state(&app);
        let store = StoreRuntime::with_secret_store(
            StoreOpenTarget::File(db_path.to_path_buf()),
            Arc::new(MemorySyncSecretStore::new()),
        );
        let ai_runtime = AiRuntime::new();

        let mut harness = Self {
            rt,
            app,
            motion,
            store,
            ai_runtime,
            exports_dir: db_path.parent().map(|p| p.join("exports")),
            live_ai: false,
            emitted_ai_effects: Vec::new(),
        };
        let boot_msg = harness.rt.block_on(harness.store.clone().boot_load());
        harness.dispatch(boot_msg);
        harness
    }

    fn dispatch(&mut self, initial: AppMessage) {
        let mut queue = VecDeque::from([initial]);
        let mut steps = 0usize;

        while let Some(msg) = queue.pop_front() {
            steps += 1;
            assert!(steps <= 64, "smoke harness exceeded 64 chained transitions");
            let effects = update_with_effects(&mut self.app, msg);
            self.motion.sync_targets(&self.app);

            for effect in effects {
                let effect = match effect {
                    AppEffect::Backup(BackupEffect::StoreExportBackup {
                        exports_root: None,
                        include_media,
                    }) => {
                        let root = self
                            .exports_dir
                            .as_ref()
                            .map(|dir| dir.display().to_string());
                        AppEffect::Backup(BackupEffect::StoreExportBackup {
                            exports_root: root,
                            include_media,
                        })
                    }
                    other => other,
                };
                if effect.is_store() {
                    let store = self.store.clone();
                    if let Some(reply) = self.rt.block_on(store.execute(effect)) {
                        queue.push_back(reply);
                    }
                } else if let AppEffect::Ai(ai_effect) = effect {
                    self.emitted_ai_effects.push(ai_effect.clone());
                    let should_run = self.live_ai
                        || matches!(
                            ai_effect,
                            AiEffect::AiRefreshManagedStatus { .. }
                                | AiEffect::StoreSaveManagedAiConfig { .. }
                                | AiEffect::StoreSaveAiConfig { .. }
                        );
                    if should_run {
                        let ai = self.ai_runtime.clone();
                        if let Some(reply) = self
                            .rt
                            .block_on(ai.execute_ai(AppEffect::Ai(ai_effect), None))
                        {
                            queue.push_back(reply);
                        }
                    }
                }
            }
        }
    }

    fn assert_renders(&self) {
        let _main = views::root_main_window(&self.app, &self.motion, false);
        if self.app.quick_capture_open || self.app.search_overlay.search_open {
            let _overlay = views::overlay_window_view(&self.app, &self.motion);
        }
    }
}

#[test]
fn smoke_boot_renders_all_views_settings_tabs_and_themes() {
    let ws = TempWorkspace::new("views");
    let mut h = DesktopHarness::open(&ws.db_path());

    assert!(h.app.store_backed, "expected StoreBacked workspace");
    assert!(
        h.app.captures.is_empty(),
        "fresh Desktop workspace must start empty"
    );
    assert!(
        h.app.tasks.is_empty(),
        "fresh Desktop workspace must start with 0 tasks"
    );

    let views = [
        WorkspaceView::ForYou,
        WorkspaceView::Library,
        WorkspaceView::Collections,
        WorkspaceView::Search,
        WorkspaceView::Settings,
    ];
    let tabs = [
        SettingsTab::Appearance,
        SettingsTab::LocalModels,
        SettingsTab::Hotkeys,
        SettingsTab::Storage,
        SettingsTab::PeerSync,
        SettingsTab::About,
    ];

    for theme_toggle in 0..3 {
        for view in views {
            h.dispatch(AppMessage::SelectNav(view));
            h.assert_renders();
            if view == WorkspaceView::Settings {
                for tab in tabs {
                    h.dispatch(AppMessage::SelectSettingsTab(Some(tab)));
                    h.assert_renders();
                }
            }
        }

        h.dispatch(AppMessage::Capture(CaptureMessage::ToggleQuickCapture));
        assert!(h.app.quick_capture_open);
        h.assert_renders();
        h.dispatch(AppMessage::CloseOverlay);
        assert!(!h.app.quick_capture_open);

        h.dispatch(AppMessage::ToggleSearch);
        assert!(h.app.search_overlay.search_open);
        h.assert_renders();
        h.dispatch(AppMessage::CloseOverlay);
        assert!(!h.app.search_overlay.search_open);

        match theme_toggle {
            0 => h.dispatch(AppMessage::ToggleTheme), // Light -> Dark
            1 => h.dispatch(AppMessage::ToggleExtraDark), // Dark -> ExtraDark
            _ => h.dispatch(AppMessage::ToggleTheme), // ExtraDark -> Light
        }
    }
    assert_eq!(h.app.theme, ThemeMode::Light);
}

#[test]
fn smoke_capture_lifecycle_tasks_collections_fts_and_reopen_persistence() {
    let ws = TempWorkspace::new("crud");
    let mut h = DesktopHarness::open(&ws.db_path());

    // Quick capture save creates note + due task in SQLite.
    h.dispatch(AppMessage::Capture(CaptureMessage::ToggleQuickCapture));
    h.dispatch(AppMessage::Capture(
        CaptureMessage::QuickCaptureTitleChanged("Smoke Espresso Order".to_owned()),
    ));
    h.dispatch(AppMessage::Capture(
        CaptureMessage::QuickCaptureBodyChanged("Order single-origin beans before noon".to_owned()),
    ));
    h.dispatch(AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(
        "Today 17:00".to_owned(),
    )));
    h.dispatch(AppMessage::Capture(CaptureMessage::QuickCaptureSave));

    assert_eq!(h.app.captures.len(), 1);
    assert_eq!(h.app.tasks.len(), 1);
    let capture_id = h.app.captures[0].id.clone();
    let task_id = h.app.tasks[0].id.clone();
    assert_eq!(open_task_count(&h.app), 1);

    // Complete linked task.
    h.dispatch(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
        task_id.clone(),
    )));
    assert_eq!(h.app.tasks[0].status, TaskStatus::Completed);
    assert_eq!(open_task_count(&h.app), 0);

    // Inline capture edit persists.
    h.dispatch(AppMessage::Capture(CaptureMessage::StartEditCapture(
        capture_id.clone(),
    )));
    h.dispatch(AppMessage::Capture(CaptureMessage::EditTitleChanged(
        "Smoke Espresso Order v2".to_owned(),
    )));
    h.dispatch(AppMessage::Capture(CaptureMessage::EditBodyChanged(
        "Ordered washed Ethiopian beans".to_owned(),
    )));
    h.dispatch(AppMessage::Capture(CaptureMessage::SaveCaptureEdit));
    assert_eq!(h.app.captures[0].title, "Smoke Espresso Order v2");
    h.assert_renders();

    // Collection create + membership toggle.
    h.dispatch(AppMessage::Capture(CaptureMessage::CreateCollection(
        "Smoke Collection".to_owned(),
    )));
    let collection_id = h
        .app
        .collections
        .iter()
        .find(|c| c.name == "Smoke Collection")
        .expect("collection created")
        .id
        .clone();
    h.dispatch(AppMessage::Capture(
        CaptureMessage::ToggleCollectionMembership {
            capture_id: capture_id.clone(),
            collection_id: collection_id.clone(),
        },
    ));
    assert_eq!(app::captures_in_collection(&h.app, &collection_id).len(), 1);

    // FTS5 Search overlay finds updated text and opens inspector.
    h.dispatch(AppMessage::ToggleSearch);
    h.dispatch(AppMessage::SearchQueryChanged("Ethiopian".to_owned()));
    assert_eq!(
        h.app
            .search_overlay
            .local_search_capture_ids
            .as_deref()
            .unwrap_or(&[]),
        std::slice::from_ref(&capture_id)
    );
    h.dispatch(AppMessage::OpenSearchResult(capture_id.clone()));
    assert!(!h.app.search_overlay.search_open);
    assert_eq!(h.app.selected_capture.as_deref(), Some(capture_id.as_str()));
    h.assert_renders();

    // Trash -> Restore -> Permanent delete round-trip.
    h.dispatch(AppMessage::Capture(CaptureMessage::TrashCapture(
        capture_id.clone(),
    )));
    assert!(h.app.captures.is_empty());
    assert_eq!(h.app.trashed_captures.len(), 1);

    h.dispatch(AppMessage::Capture(CaptureMessage::RestoreCapture(
        capture_id.clone(),
    )));
    assert_eq!(h.app.captures.len(), 1);
    assert!(h.app.trashed_captures.is_empty());

    h.dispatch(AppMessage::Capture(CaptureMessage::TrashCapture(
        capture_id.clone(),
    )));
    h.dispatch(AppMessage::Capture(
        CaptureMessage::RequestPermanentlyDeleteCapture(capture_id.clone()),
    ));
    h.dispatch(AppMessage::Capture(
        CaptureMessage::ConfirmPermanentlyDeleteCapture(capture_id),
    ));
    assert!(h.app.captures.is_empty());
    assert!(h.app.trashed_captures.is_empty());

    // Reopen the same SQLite DB from scratch and confirm durable state.
    drop(h);
    let reopened = DesktopHarness::open(&ws.db_path());
    assert!(reopened.app.captures.is_empty());
    assert!(reopened.app.trashed_captures.is_empty());
    assert!(
        reopened
            .app
            .collections
            .iter()
            .any(|c| c.name == "Smoke Collection")
    );
}

#[test]
fn smoke_local_models_quality_4b_preset_custom_spaces_and_reasoning_persistence() {
    let ws = TempWorkspace::new("local_ai");
    let mut h = DesktopHarness::open(&ws.db_path());

    h.dispatch(AppMessage::SelectNav(WorkspaceView::Settings));
    h.dispatch(AppMessage::SelectSettingsTab(Some(
        SettingsTab::LocalModels,
    )));
    h.dispatch(AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded));
    assert!(h.app.managed_ai.ai_advanced_expanded);

    // Custom path draft preserves interior spaces and commits only on Apply.
    h.emitted_ai_effects.clear();
    h.dispatch(AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
        field: AiCustomPathField::CustomLlmModel,
        value: "  /tmp/My Models/Qwen 3.5.gguf  ".to_owned(),
    }));
    assert!(
        h.emitted_ai_effects.is_empty(),
        "typing draft must not trigger SQLite/probe effects per keystroke"
    );
    h.dispatch(AppMessage::Ai(AiMessage::AiCustomPathDraftsApplied));
    assert_eq!(
        h.app.managed_ai.config.custom_llm_model.as_deref(),
        Some("/tmp/My Models/Qwen 3.5.gguf")
    );

    // Select Quality (Qwen3.5-4B-Q4_K_M), enable opt-in reasoning, refresh status.
    let mut cfg = h.app.managed_ai.config.clone();
    cfg.preset = ModelPreset::Quality;
    cfg.reasoning = true;
    h.dispatch(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
        cfg,
    ))));
    h.dispatch(AppMessage::Ai(AiMessage::AiRefreshManagedStatus));
    h.assert_renders();

    let status = h
        .app
        .managed_ai
        .managed_ai_status
        .as_ref()
        .expect("managed AI status populated");
    let quality = status
        .snapshot
        .presets
        .iter()
        .find(|p| p.preset_id == "quality")
        .expect("quality preset summary present");
    assert!(
        quality.description.contains("Qwen 3.5 4B"),
        "expected Qwen 3.5 4B copy, got {:?}",
        quality.description
    );

    // Reopen and confirm preset, reasoning, and custom path persisted cleanly.
    drop(h);
    let reopened = DesktopHarness::open(&ws.db_path());
    assert_eq!(reopened.app.managed_ai.config.preset, ModelPreset::Quality);
    assert!(reopened.app.managed_ai.config.reasoning);
    assert_eq!(
        reopened.app.managed_ai.config.custom_llm_model.as_deref(),
        Some("/tmp/My Models/Qwen 3.5.gguf")
    );
}

#[cfg(any(unix, windows))]
#[test]
fn smoke_ipc_socket_trigger_round_trip() {
    let ws = TempWorkspace::new("ipc");
    let mut h = DesktopHarness::open(&ws.db_path());
    let sock = ws.socket_path();

    let server =
        h.rt.block_on(IpcServer::bind(&sock))
            .expect("bind temp IPC socket");

    let sock_for_sender = sock.clone();
    let sender = std::thread::spawn(move || {
        send_trigger(&sock_for_sender, TriggerCommand::Search).expect("send Search IPC trigger");
    });

    let cmd =
        h.rt.block_on(server.accept_next_trigger())
            .expect("receive IPC trigger");
    sender.join().expect("IPC sender thread");
    assert_eq!(cmd, TriggerCommand::Search);

    let msg = trigger_to_app_message(cmd, &h.app).expect("maps to ToggleSearch");
    h.dispatch(msg);
    assert!(h.app.search_overlay.search_open);
    h.assert_renders();
}

#[test]
#[ignore = "requires local Quality 4B GGUF models and llama-server"]
fn smoke_live_quality_4b_end_to_end() {
    let ws = TempWorkspace::new("live_4b");
    let mut h = DesktopHarness::open(&ws.db_path());
    h.live_ai = true;

    let mut cfg = h.app.managed_ai.config.clone();
    cfg.preset = ModelPreset::Quality;
    cfg.reasoning = false;
    h.dispatch(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
        cfg,
    ))));
    h.dispatch(AppMessage::Ai(AiMessage::AiRefreshManagedStatus));

    let status = h
        .app
        .managed_ai
        .managed_ai_status
        .as_ref()
        .expect("managed status");
    assert!(
        status.snapshot.llama_bin_found,
        "live test requires installed llama-server"
    );
    let quality = status
        .snapshot
        .presets
        .iter()
        .find(|p| p.preset_id == "quality")
        .expect("quality preset");
    assert!(
        quality.installed_files >= 2,
        "expected Qwen3.5-4B-Q4_K_M + mmproj installed locally; got {:?}",
        quality
    );

    if !quality.ready {
        let home = std::env::var("HOME").expect("HOME set");
        let models_dir = PathBuf::from(home).join(".local/share/essencia/models");
        let mut custom = h.app.managed_ai.config.clone();
        custom.preset = ModelPreset::Custom;
        custom.reasoning = false;
        custom.custom_llm_model = Some(
            models_dir
                .join("Qwen3.5-4B-Q4_K_M.gguf")
                .to_string_lossy()
                .into_owned(),
        );
        custom.custom_mmproj_model = Some(
            models_dir
                .join("mmproj-Qwen3.5-4B-F16.gguf")
                .to_string_lossy()
                .into_owned(),
        );
        h.dispatch(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            custom,
        ))));
    }

    h.dispatch(AppMessage::Capture(CaptureMessage::ToggleQuickCapture));
    h.dispatch(AppMessage::Capture(
        CaptureMessage::QuickCaptureTextChanged(
            "Buy roasted espresso beans tomorrow at 9am".to_owned(),
        ),
    ));
    h.dispatch(AppMessage::Capture(CaptureMessage::QuickCaptureSubmit));

    assert_eq!(h.app.captures.len(), 1);
    let cap = &h.app.captures[0];
    assert_eq!(cap.ai_status, "completed", "capture stayed: {:?}", cap);
    assert!(!cap.summary.trim().is_empty());

    // Stage 1 Vision Gate + Stage 2 multimodal extraction using a real 64x64 PNG.
    let img_path = ws.dir.join("smoke_shot.png");
    write_solid_png(&img_path, 64, 64);
    h.dispatch(AppMessage::Capture(CaptureMessage::EssentialKeyTapText));
    let seq = h.app.media_request_seq;
    h.dispatch(AppMessage::Capture(
        CaptureMessage::QuickCaptureScreenReady {
            seq,
            result: Ok(img_path.to_string_lossy().into_owned()),
        },
    ));
    h.dispatch(AppMessage::Capture(
        CaptureMessage::QuickCaptureTextChanged(
            "Receipt screenshot for espresso grinder".to_owned(),
        ),
    ));
    h.dispatch(AppMessage::Capture(CaptureMessage::QuickCaptureSubmit));

    assert_eq!(h.app.captures.len(), 2);
    let img_cap = h
        .app
        .captures
        .iter()
        .find(|c| c.body.contains("espresso grinder"))
        .expect("image capture created");
    assert_eq!(
        img_cap.ai_status, "completed",
        "vision capture stayed: {:?}",
        img_cap
    );

    h.dispatch(AppMessage::Ai(AiMessage::AiStopManagedRequested));

    drop(h);
    let reopened = DesktopHarness::open(&ws.db_path());
    assert_eq!(reopened.app.captures.len(), 2);
    assert!(
        reopened
            .app
            .captures
            .iter()
            .all(|c| c.ai_status == "completed")
    );
}

fn save_quick_capture_with_due(
    h: &mut DesktopHarness,
    title: &str,
    body: &str,
    due: &str,
) -> String {
    h.dispatch(AppMessage::Capture(CaptureMessage::ToggleQuickCapture));
    h.dispatch(AppMessage::Capture(
        CaptureMessage::QuickCaptureTitleChanged(title.to_owned()),
    ));
    h.dispatch(AppMessage::Capture(
        CaptureMessage::QuickCaptureBodyChanged(body.to_owned()),
    ));
    if !due.is_empty() {
        h.dispatch(AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(
            due.to_owned(),
        )));
    }
    h.dispatch(AppMessage::Capture(CaptureMessage::QuickCaptureSave));
    h.app
        .captures
        .last()
        .expect("saved capture present")
        .id
        .clone()
}

fn write_solid_png(path: &Path, width: u32, height: u32) {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }
    fn adler32(bytes: &[u8]) -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in bytes {
            a = (a + u32::from(byte)) % 65_521;
            b = (b + a) % 65_521;
        }
        (b << 16) | a
    }
    fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let mut crc_input = Vec::with_capacity(4 + data.len());
        crc_input.extend_from_slice(tag);
        crc_input.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    }

    let mut png = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    push_chunk(&mut png, b"IHDR", &ihdr);

    let row_bytes = 1 + (width as usize) * 3;
    let mut raw = vec![0u8; row_bytes * (height as usize)];
    for y in 0..height as usize {
        let row_start = y * row_bytes;
        raw[row_start] = 0; // filter None
        for x in 0..width as usize {
            let px = row_start + 1 + x * 3;
            raw[px] = 240;
            raw[px + 1] = 240;
            raw[px + 2] = 240;
        }
    }
    assert!(raw.len() <= u16::MAX as usize);
    let len = raw.len() as u16;
    let mut zlib = vec![0x78, 0x01, 0x01];
    zlib.extend_from_slice(&len.to_le_bytes());
    zlib.extend_from_slice(&(!len).to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png).expect("write solid PNG fixture");
}

#[test]
fn smoke_for_you_buckets_and_task_reminders() {
    let ws = TempWorkspace::new("for_you");
    let mut h = DesktopHarness::open(&ws.db_path());
    h.dispatch(AppMessage::SelectNav(WorkspaceView::ForYou));

    let today = chrono::Local::now().date_naive();
    let yesterday = today - chrono::Duration::days(1);
    let tomorrow = today + chrono::Duration::days(1);
    let next_week = today + chrono::Duration::days(7);

    save_quick_capture_with_due(
        &mut h,
        "Overdue item",
        "Overdue note",
        &format!("{}T09:00:00", yesterday.format("%Y-%m-%d")),
    );
    save_quick_capture_with_due(
        &mut h,
        "Today item",
        "Today note",
        &format!("{}T23:55:00", today.format("%Y-%m-%d")),
    );
    save_quick_capture_with_due(
        &mut h,
        "Tomorrow item",
        "Tomorrow note",
        &format!("{}T10:00:00", tomorrow.format("%Y-%m-%d")),
    );
    save_quick_capture_with_due(
        &mut h,
        "Future item",
        "Future note",
        &format!("{}T14:00:00", next_week.format("%Y-%m-%d")),
    );

    let snap = for_you_snapshot(&h.app);
    assert_eq!(snap.overdue.len(), 1);
    assert_eq!(snap.todays.len(), 1);
    assert_eq!(snap.tomorrows.len(), 1);
    assert_eq!(snap.future.len(), 1);
    assert_eq!(snap.pending.len(), 4);
    let today_task_id = snap.todays[0].id.clone();

    // Sweep every For You bucket pill + render.
    for bucket in ForYouBucket::PILLS {
        h.dispatch(AppMessage::ToggleForYouBucket(bucket));
        assert_eq!(h.app.for_you_bucket, Some(bucket));
        h.assert_renders();
        h.dispatch(AppMessage::ToggleForYouBucket(bucket));
        assert_eq!(h.app.for_you_bucket, None);
    }

    // Complete one Today task -> moves into completed list & renders cleanly.
    h.dispatch(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
        today_task_id,
    )));
    let hidden = HiddenCaptureIds::new();
    assert_eq!(completed_tasks(&h.app.tasks, &hidden).len(), 1);
    assert_eq!(for_you_snapshot(&h.app).pending.len(), 3);

    // Task reminder opt-in + tick executes cleanly without panicking.
    h.dispatch(AppMessage::SetTaskRemindersEnabled(true));
    h.dispatch(AppMessage::TaskReminderTick);
    h.assert_renders();

    drop(h);
    let reopened = DesktopHarness::open(&ws.db_path());
    assert!(reopened.app.task_reminders_enabled);
    let reopened_hidden = HiddenCaptureIds::new();
    assert_eq!(
        completed_tasks(&reopened.app.tasks, &reopened_hidden).len(),
        1
    );
    assert_eq!(for_you_snapshot(&reopened.app).pending.len(), 3);
}

#[test]
fn smoke_danger_confirmations_empty_trash_clear_workspace_and_preset_delete() {
    let ws = TempWorkspace::new("danger");
    let mut h = DesktopHarness::open(&ws.db_path());

    let id1 = save_quick_capture_with_due(&mut h, "Keep or trash 1", "Body 1", "");
    let id2 = save_quick_capture_with_due(&mut h, "Keep or trash 2", "Body 2", "");
    assert_eq!(h.app.captures.len(), 2);

    // Empty Trash requires explicit confirmation.
    h.dispatch(AppMessage::Capture(CaptureMessage::TrashCapture(id1)));
    h.dispatch(AppMessage::Capture(CaptureMessage::TrashCapture(id2)));
    assert_eq!(h.app.trashed_captures.len(), 2);

    h.dispatch(AppMessage::Capture(CaptureMessage::RequestEmptyTrash));
    assert!(h.app.confirming_empty_trash);
    h.assert_renders();
    h.dispatch(AppMessage::Capture(CaptureMessage::CancelEmptyTrash));
    assert!(!h.app.confirming_empty_trash);
    assert_eq!(h.app.trashed_captures.len(), 2);

    h.dispatch(AppMessage::Capture(CaptureMessage::RequestEmptyTrash));
    h.dispatch(AppMessage::Capture(CaptureMessage::ConfirmEmptyTrash));
    assert!(!h.app.confirming_empty_trash);
    assert!(h.app.trashed_captures.is_empty());

    // Add another capture, then test Clear Workspace cancel -> confirm.
    save_quick_capture_with_due(&mut h, "Survivor before wipe", "Body", "Today 12:00");
    assert_eq!(h.app.captures.len(), 1);
    assert_eq!(h.app.tasks.len(), 1);

    h.dispatch(AppMessage::SelectNav(WorkspaceView::Settings));
    h.dispatch(AppMessage::SelectSettingsTab(Some(SettingsTab::Storage)));
    h.dispatch(AppMessage::RequestClearWorkspace);
    assert!(h.app.confirming_clear_workspace);
    h.assert_renders();
    h.dispatch(AppMessage::CancelClearWorkspace);
    assert!(!h.app.confirming_clear_workspace);
    assert_eq!(h.app.captures.len(), 1);

    h.dispatch(AppMessage::RequestClearWorkspace);
    h.dispatch(AppMessage::ConfirmClearWorkspace);
    assert!(!h.app.confirming_clear_workspace);
    assert!(h.app.captures.is_empty());
    assert!(h.app.tasks.is_empty());

    // Preset delete confirmation can be requested and cancelled safely.
    h.dispatch(AppMessage::SelectSettingsTab(Some(
        SettingsTab::LocalModels,
    )));
    h.dispatch(AppMessage::Ai(AiMessage::AiDeletePresetRequested(
        ModelPreset::Lite,
    )));
    h.assert_renders();
    h.dispatch(AppMessage::Ai(AiMessage::AiDeletePresetCancelled));
    h.assert_renders();

    drop(h);
    let reopened = DesktopHarness::open(&ws.db_path());
    assert!(reopened.app.captures.is_empty());
    assert!(reopened.app.tasks.is_empty());
}

#[test]
fn smoke_backup_export_import_merge_and_reload() {
    let ws = TempWorkspace::new("backup");
    let exports_dir = ws.exports_dir();
    let mut h = DesktopHarness::open(&ws.db_path());
    h.exports_dir = Some(exports_dir.clone());

    save_quick_capture_with_due(
        &mut h,
        "Backup Note One",
        "Restore me via JSON",
        "Today 16:00",
    );
    h.dispatch(AppMessage::Capture(CaptureMessage::CreateCollection(
        "Backup Collection".to_owned(),
    )));
    let capture_id = h.app.captures[0].id.clone();
    let col_id = h.app.collections[0].id.clone();
    h.dispatch(AppMessage::Capture(
        CaptureMessage::ToggleCollectionMembership {
            capture_id,
            collection_id: col_id,
        },
    ));

    h.dispatch(AppMessage::SelectNav(WorkspaceView::Settings));
    h.dispatch(AppMessage::SelectSettingsTab(Some(SettingsTab::Storage)));
    h.dispatch(AppMessage::Backup(
        BackupMessage::BackupIncludeMediaToggled(false),
    ));
    h.dispatch(AppMessage::Backup(BackupMessage::ExportBackupRequested));

    let export_outcome = h
        .app
        .backup
        .last_export_result
        .clone()
        .expect("export completed")
        .expect("export succeeded");
    assert!(Path::new(&export_outcome.folder).exists());
    assert!(
        export_outcome
            .folder
            .starts_with(&exports_dir.display().to_string())
    );

    // Wipe database completely, then import the exported backup folder.
    h.dispatch(AppMessage::RequestClearWorkspace);
    h.dispatch(AppMessage::ConfirmClearWorkspace);
    assert!(h.app.captures.is_empty());
    assert!(h.app.tasks.is_empty());

    h.dispatch(AppMessage::Backup(BackupMessage::BackupImportPathChanged(
        export_outcome.folder,
    )));
    h.dispatch(AppMessage::Backup(BackupMessage::ImportBackupRequested));

    let import_res = h
        .app
        .backup
        .last_import_result
        .clone()
        .expect("import completed")
        .expect("import succeeded");
    assert!(import_res.captures >= 1);
    assert_eq!(h.app.captures.len(), 1);
    assert_eq!(h.app.captures[0].title, "Backup Note One");
    assert_eq!(h.app.tasks.len(), 1);
    assert!(
        h.app
            .collections
            .iter()
            .any(|c| c.name == "Backup Collection")
    );
    h.assert_renders();
}

#[test]
fn smoke_peer_sync_code_prefs_pairing_and_unpair_confirmation() {
    let ws_a = TempWorkspace::new("sync_a");
    let ws_b = TempWorkspace::new("sync_b");
    let mut desktop = DesktopHarness::open(&ws_a.db_path());
    let mut peer = DesktopHarness::open(&ws_b.db_path());

    desktop.dispatch(AppMessage::SelectNav(WorkspaceView::Settings));
    desktop.dispatch(AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)));
    desktop.dispatch(AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoRequested));
    peer.dispatch(AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoRequested));

    assert!(desktop.app.peer_sync.loaded);
    assert!(
        desktop.app.peer_sync.pairing_code.starts_with("ESSA2:")
            || desktop.app.peer_sync.pairing_code.starts_with("ESSA1:")
    );
    let peer_code = peer.app.peer_sync.pairing_code.clone();
    let peer_id = peer.app.peer_sync.device_id.clone();

    // Bad code surfaces an honest error and dismisses cleanly.
    desktop.dispatch(AppMessage::PeerSync(
        PeerSyncMessage::PeerSyncPasteDraftChanged("not-a-valid-code".to_owned()),
    ));
    desktop.dispatch(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequested));
    assert!(desktop.app.peer_sync.error.is_some());
    desktop.assert_renders();
    desktop.dispatch(AppMessage::PeerSync(PeerSyncMessage::PeerSyncDismissError));
    assert!(desktop.app.peer_sync.error.is_none());

    // Pair pristine desktop with peer's ESSA1 code.
    desktop.dispatch(AppMessage::PeerSync(
        PeerSyncMessage::PeerSyncPasteDraftChanged(peer_code),
    ));
    desktop.dispatch(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequested));
    assert_eq!(desktop.app.peer_sync.paired_devices.len(), 1);
    assert_eq!(desktop.app.peer_sync.paired_devices[0].device_id, peer_id);

    // Flip synced media + relay prefs and confirm persistence across reopen.
    desktop.dispatch(AppMessage::PeerSync(
        PeerSyncMessage::PeerSyncSyncImagesToggled(false),
    ));
    desktop.dispatch(AppMessage::PeerSync(
        PeerSyncMessage::PeerSyncSyncAudioToggled(false),
    ));
    desktop.dispatch(AppMessage::PeerSync(
        PeerSyncMessage::PeerSyncAllowRelayToggled(true),
    ));
    desktop.assert_renders();

    // Two-step Unpair confirmation: Cancel keeps peer, Confirm removes peer.
    desktop.dispatch(AppMessage::PeerSync(
        PeerSyncMessage::PeerSyncUnpairRequested(peer_id.clone()),
    ));
    desktop.assert_renders();
    desktop.dispatch(AppMessage::PeerSync(
        PeerSyncMessage::PeerSyncUnpairCancelled,
    ));
    assert_eq!(desktop.app.peer_sync.paired_devices.len(), 1);

    desktop.dispatch(AppMessage::PeerSync(
        PeerSyncMessage::PeerSyncUnpairRequested(peer_id.clone()),
    ));
    desktop.dispatch(AppMessage::PeerSync(
        PeerSyncMessage::PeerSyncUnpairConfirmed(peer_id),
    ));
    assert!(desktop.app.peer_sync.paired_devices.is_empty());

    drop(desktop);
    let mut reopened = DesktopHarness::open(&ws_a.db_path());
    reopened.dispatch(AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoRequested));
    assert!(reopened.app.peer_sync.paired_devices.is_empty());
    assert!(!reopened.app.peer_sync.sync_images);
    assert!(!reopened.app.peer_sync.sync_audio);
    assert!(reopened.app.peer_sync.allow_relay);
}

#[test]
fn smoke_appearance_motion_clipboard_and_hotkeys_persistence() {
    let ws = TempWorkspace::new("appearance");
    let mut h = DesktopHarness::open(&ws.db_path());

    h.dispatch(AppMessage::SelectNav(WorkspaceView::Settings));
    h.dispatch(AppMessage::SelectSettingsTab(Some(SettingsTab::Appearance)));
    h.dispatch(AppMessage::ToggleTheme); // Light -> Dark
    h.dispatch(AppMessage::ToggleExtraDark); // Dark -> ExtraDark
    h.dispatch(AppMessage::ToggleReducedMotion);
    h.dispatch(AppMessage::Capture(
        CaptureMessage::SetClipboardSuggestEnabled(false),
    ));
    assert_eq!(h.app.theme, ThemeMode::ExtraDark);
    assert!(h.app.reduced_motion);
    assert!(!h.app.clipboard_suggest_enabled);

    // Rebind in-app hotkey, persist, then reset back to defaults.
    h.dispatch(AppMessage::SelectSettingsTab(Some(SettingsTab::Hotkeys)));
    h.dispatch(AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(
        HotkeyAction::Settings,
    )));
    let candidate = HotkeyCombo {
        command: true,
        super_key: false,
        alt: false,
        shift: true,
        key: "p".to_owned(),
    };
    h.dispatch(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
        combo: candidate.clone(),
    }));
    assert_eq!(
        h.app.hotkey_bindings.combo(HotkeyAction::Settings),
        &candidate
    );
    h.assert_renders();

    drop(h);
    let mut reopened = DesktopHarness::open(&ws.db_path());
    assert_eq!(reopened.app.theme, ThemeMode::ExtraDark);
    assert!(reopened.app.reduced_motion);
    assert!(!reopened.app.clipboard_suggest_enabled);
    assert_eq!(
        reopened.app.hotkey_bindings.combo(HotkeyAction::Settings),
        &candidate
    );
    reopened.dispatch(AppMessage::Hotkey(HotkeyMessage::ResetHotkeyBindings));
}
