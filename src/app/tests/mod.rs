use super::*;

use crate::services::{format_local_iso, parse_local_iso};
use chrono::{Duration, NaiveDateTime};

mod ai;
mod captures;
mod peer_sync;
mod settings;

#[test]
fn boots_with_light_theme_and_honest_status() {
    let state = boot();
    assert_eq!(state.theme, ThemeMode::Light);
    assert_eq!(state.status, INITIAL_STATUS);
    assert_eq!(state.view, WorkspaceView::ForYou);
    assert_eq!(state.load_state, ViewLoadState::Ready);
}

#[test]
fn boot_with_theme_respects_requested_theme() {
    let state = boot_with_theme(ThemeMode::Dark);
    assert_eq!(state.theme, ThemeMode::Dark);
    assert_eq!(state.status, INITIAL_STATUS);
}

#[test]
fn boot_seeds_synthetic_space_data() {
    let state = boot();
    assert_eq!(state.captures.len(), 28);
    assert_eq!(state.tasks.len(), 12);
    assert_eq!(state.events.len(), 6);
    assert_eq!(state.collections.len(), 5);
    assert!(state.clipboard_preview.is_some());
    assert!(state.pending_changes.is_empty());
    assert!(!state.sync_status.connected);
    assert_eq!(state.sync_status.mode_label, "LOCAL · MCP OFFLINE");
}

#[test]
fn select_nav_switches_all_views() {
    let mut state = boot();
    for view in [
        WorkspaceView::ForYou,
        WorkspaceView::Library,
        WorkspaceView::Collections,
        WorkspaceView::Search,
        WorkspaceView::Settings,
    ] {
        update(&mut state, AppMessage::SelectNav(view));
        assert_eq!(state.view, view);
    }
}

#[test]
fn info_toast_expires_on_matching_id_only_and_error_toast_stays_pinned() {
    let mut state = boot();
    show_info_toast(&mut state, "Backup exported".to_owned());
    let info = state.toast.clone().expect("info toast showing");
    assert_eq!(info.tone, ToastTone::Info);
    assert!(!info.is_pinned());
    // A stale expiry (wrong id) is dropped; the matching id expires it.
    update(&mut state, AppMessage::ToastExpire(info.id + 99));
    assert!(
        state.toast.is_some(),
        "stale expiry must not clear the toast"
    );
    update(&mut state, AppMessage::ToastExpire(info.id));
    assert!(
        state.toast.is_none(),
        "matching expiry clears an info toast"
    );

    show_error_toast(&mut state, "Sync failed: unreachable".to_owned());
    let error = state.toast.clone().expect("error toast showing");
    assert!(error.is_pinned());
    // Pinned: expiry — even with the matching id — and Esc-tier closes
    // never clear an error toast; only explicit Dismiss does.
    update(&mut state, AppMessage::ToastExpire(error.id));
    assert!(state.toast.is_some(), "pinned error ignores expiry");
    update(&mut state, AppMessage::CloseOverlay);
    assert!(state.toast.is_some(), "pinned error ignores CloseOverlay");
    update(&mut state, AppMessage::DismissToast);
    assert!(state.toast.is_none(), "Dismiss clears a pinned error");
}

#[test]
fn backup_and_sync_outcomes_raise_global_toasts() {
    let mut state = boot();
    // Export success: info toast naming the folder.
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::ExportBackupFinished(Ok(
            BackupExportOutcome {
                folder: "/data/exports/essencia-backup-20261215-101500".to_owned(),
                media_referenced: 0,
                media_exported: 0,
                media_skipped: 0,
            },
        ))),
    );
    let toast = state.toast.clone().expect("export success toast");
    assert_eq!(toast.tone, ToastTone::Info);
    assert!(
        toast
            .text
            .contains("/data/exports/essencia-backup-20261215-101500")
    );
    update(&mut state, AppMessage::DismissToast);

    // Export failure: pinned error toast with the reason verbatim.
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::ExportBackupFinished(Err(
            "disk full".to_owned()
        ))),
    );
    let toast = state.toast.clone().expect("export failure toast");
    assert_eq!(toast.tone, ToastTone::Error);
    assert!(toast.text.contains("disk full"));
    update(&mut state, AppMessage::DismissToast);

    // Import success: info toast with the honest counts summary.
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::ImportBackupFinished(Ok(
            BackupImportOutcome {
                captures: 2,
                trashed_captures: 0,
                tasks: 1,
                collections: 1,
                events: 0,
                media_referenced: 0,
                media_imported: 0,
                media_skipped: 0,
            },
        ))),
    );
    let toast = state.toast.clone().expect("import success toast");
    assert_eq!(toast.tone, ToastTone::Info);
    assert!(toast.text.contains("Imported 2 captures"));
    update(&mut state, AppMessage::DismissToast);

    // Import failure: pinned error toast.
    update(
        &mut state,
        AppMessage::Backup(BackupMessage::ImportBackupFinished(Err(
            "no backup.json found".to_owned(),
        ))),
    );
    let toast = state.toast.clone().expect("import failure toast");
    assert_eq!(toast.tone, ToastTone::Error);
    assert!(toast.text.contains("no backup.json found"));
    update(&mut state, AppMessage::DismissToast);

    // Peer sync failure: pinned error toast over the panel copy.
    update(
        &mut state,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncFinished(Err(
            "Sync now reached no peers".to_owned(),
        ))),
    );
    let toast = state.toast.clone().expect("sync failure toast");
    assert_eq!(toast.tone, ToastTone::Error);
    assert!(toast.text.contains("Sync now reached no peers"));
}

#[test]
fn boot_state_carries_app_and_core_versions_in_parity() {
    let state = boot();
    assert_eq!(state.app_version, env!("CARGO_PKG_VERSION"));
    // Parity through Layer 5: state carries the shared core constant.
    assert_eq!(state.core_version, crate::services::core::CORE_VERSION);
    assert_eq!(state.core_version, "1.0.0");
}

#[test]
fn todays_schedule_merges_events_and_open_tasks_due_today() {
    use chrono::{NaiveDate, NaiveTime};
    let now = NaiveDateTime::new(
        NaiveDate::from_ymd_opt(2026, 12, 7).expect("valid date"),
        NaiveTime::from_hms_opt(11, 0, 0).expect("valid time"),
    );
    let event = |id: &str, label: &str| SpaceEvent {
        id: id.to_owned(),
        title: format!("Event {id}"),
        time_label: label.to_owned(),
        location: "Studio".to_owned(),
    };
    let task = |id: &str, due_at: Option<&str>, status: TaskStatus| SpaceTask {
        id: id.to_owned(),
        title: format!("Task {id}"),
        due_label: String::new(),
        status,
        capture_id: None,
        priority: None,
        updated_at: None,
        due_at: due_at.map(str::to_owned),
    };
    let entries = todays_schedule(
        &[
            event("e-early", "Today 13:00"),
            event("e-late", "Today 16:30"),
            event("e-clockless", "Later"),
        ],
        &[
            task(
                "t-morning",
                Some("2026-12-07T08:30:00"),
                TaskStatus::Upcoming,
            ),
            task(
                "t-evening",
                Some("2026-12-07T18:00:00"),
                TaskStatus::Overdue,
            ),
            task("t-done", Some("2026-12-07T10:00:00"), TaskStatus::Completed),
            task(
                "t-tomorrow",
                Some("2026-12-08T09:00:00"),
                TaskStatus::Upcoming,
            ),
            task("t-unstructured", None, TaskStatus::Upcoming),
        ],
        now,
    );
    let rows: Vec<(String, String, String)> = entries
        .iter()
        .map(|e| (e.time.clone(), e.title.clone(), e.label.clone()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                "08:30".to_owned(),
                "Task t-morning".to_owned(),
                "Task".to_owned()
            ),
            (
                "Today 13:00".to_owned(),
                "Event e-early".to_owned(),
                "Studio".to_owned()
            ),
            (
                "Today 16:30".to_owned(),
                "Event e-late".to_owned(),
                "Studio".to_owned()
            ),
            (
                "18:00".to_owned(),
                "Task t-evening".to_owned(),
                "Task".to_owned()
            ),
            (
                "Later".to_owned(),
                "Event e-clockless".to_owned(),
                "Studio".to_owned()
            ),
        ]
    );
    assert_eq!(
        entries
            .iter()
            .map(|e| e.event_id.clone())
            .collect::<Vec<Option<String>>>(),
        vec![
            None,
            Some("e-early".to_owned()),
            Some("e-late".to_owned()),
            None,
            Some("e-clockless".to_owned()),
        ],
        "event rows carry their event id; task rows do not"
    );
    assert!(todays_schedule(&[], &[], now).is_empty());
}

#[test]
fn todays_schedule_for_state_uses_the_live_local_clock() {
    let state = boot();
    assert_eq!(
        todays_schedule_for_state(&state),
        todays_schedule(&state.events, &state.tasks, now_local())
    );
}

#[test]
fn load_state_simulations_transition_correctly() {
    let mut state = boot();
    update(&mut state, AppMessage::SimulateLoading);
    assert_eq!(state.load_state, ViewLoadState::Loading);
    update(&mut state, AppMessage::SimulateError("boom".to_owned()));
    assert_eq!(state.load_state, ViewLoadState::Error("boom".to_owned()));
    update(&mut state, AppMessage::DismissError);
    assert_eq!(state.load_state, ViewLoadState::Ready);
    update(&mut state, AppMessage::SimulateEmpty);
    assert_eq!(state.load_state, ViewLoadState::Empty);
}

#[test]
fn reset_mock_data_restores_pristine_state() {
    let mut state = boot();
    let pristine = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged("x".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CaptureClipboard),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleTaskComplete("task-2".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CreateCollection("Temp".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteCapture("cap-note-2".to_owned())),
    );
    update(&mut state, AppMessage::SimulateError("bad".to_owned()));
    update(&mut state, AppMessage::ResetMockData);
    assert_eq!(state.captures, pristine.captures);
    assert_eq!(state.tasks, pristine.tasks);
    assert_eq!(state.events, pristine.events);
    assert_eq!(state.collections, pristine.collections);
    assert_eq!(state.clipboard_preview, pristine.clipboard_preview);
    assert!(state.pending_changes.is_empty());
    assert_eq!(state.load_state, ViewLoadState::Ready);
    assert!(!state.sync_status.connected);
}

#[test]
fn pending_changes_stay_honestly_offline() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    ); // empty -> ignored
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureBodyChanged("body".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert_eq!(state.pending_changes.len(), 1);
    assert!(!state.sync_status.connected);
    assert_eq!(state.sync_status.mode_label, "LOCAL · MCP OFFLINE");
    assert!(state.pending_changes[0].seq > 0);
}

fn reminder_task(id: &str, due_at: Option<&str>, status: TaskStatus) -> SpaceTask {
    SpaceTask {
        id: id.to_owned(),
        title: format!("Remind {id}"),
        due_label: String::new(),
        status,
        capture_id: None,
        priority: None,
        updated_at: None,
        due_at: due_at.map(str::to_owned),
    }
}

/// Fixed wall clock for reminder tests (same pattern as
/// [`todays_schedule`]'s explicit `now`): 2026-12-09 10:00 local.
fn reminder_now() -> NaiveDateTime {
    parse_local_iso("2026-12-09T10:00:00").expect("fixed reminder now")
}

fn reminder_due_minutes(now: NaiveDateTime, minutes: i64) -> String {
    format_local_iso(now + Duration::minutes(minutes))
}

fn reminder_state(tasks: Vec<SpaceTask>) -> AppState {
    let mut state = boot();
    state.tasks = tasks;
    state.task_reminders_enabled = true;
    state
}

#[test]
fn task_reminders_toggle_defaults_off_and_persists() {
    let mut state = boot();
    assert!(!state.task_reminders_enabled, "reminders default off");
    assert!(state.task_reminders_fired.is_empty());
    let fx = update_with_effects(&mut state, AppMessage::SetTaskRemindersEnabled(true));
    assert_eq!(fx, vec![AppEffect::StoreSaveTaskReminders { on: true }]);
    assert!(state.task_reminders_enabled);
    let fx = update_with_effects(&mut state, AppMessage::SetTaskRemindersEnabled(false));
    assert_eq!(fx, vec![AppEffect::StoreSaveTaskReminders { on: false }]);
    assert!(!state.task_reminders_enabled);
}

#[test]
fn disabled_task_reminders_never_notify_even_with_due_task() {
    let now = reminder_now();
    let mut state = boot();
    state.tasks = vec![reminder_task(
        "t-due",
        Some(&reminder_due_minutes(now, 10)),
        TaskStatus::Upcoming,
    )];
    assert!(!state.task_reminders_enabled, "opt-in invariant");
    assert!(task_reminders_due(&state, now).is_empty());
    let fx = update_with_effects(&mut state, AppMessage::TaskReminderTick);
    assert!(fx.is_empty(), "disabled tick emits no effect");
    assert!(state.toast.is_none(), "disabled tick raises no toast");
    assert!(state.task_reminders_fired.is_empty());
}

#[test]
fn task_reminder_window_spans_lead_30_and_grace_15_inclusive() {
    let now = reminder_now();
    let state = reminder_state(vec![
        reminder_task(
            "t-inside",
            Some(&reminder_due_minutes(now, 29)),
            TaskStatus::Upcoming,
        ),
        reminder_task(
            "t-lead-edge",
            Some(&reminder_due_minutes(now, 30)),
            TaskStatus::Upcoming,
        ),
        reminder_task(
            "t-too-early",
            Some(&reminder_due_minutes(now, 31)),
            TaskStatus::Upcoming,
        ),
        reminder_task(
            "t-grace-edge",
            Some(&reminder_due_minutes(now, -15)),
            TaskStatus::Overdue,
        ),
        reminder_task(
            "t-past-grace",
            Some(&reminder_due_minutes(now, -16)),
            TaskStatus::Overdue,
        ),
    ]);
    let ids: Vec<String> = task_reminders_due(&state, now)
        .into_iter()
        .map(|reminder| reminder.task_id)
        .collect();
    assert_eq!(ids, vec!["t-inside", "t-lead-edge", "t-grace-edge"]);
}

#[test]
fn task_reminders_never_notify_completed_trashed_untimed_or_unparseable() {
    let now = reminder_now();
    let due = reminder_due_minutes(now, 10);
    let mut linked = reminder_task("t-linked", Some(&due), TaskStatus::Upcoming);
    linked.capture_id = Some("cap-dead".to_owned());
    let mut state = reminder_state(vec![
        reminder_task("t-done", Some(&due), TaskStatus::Completed),
        linked,
        reminder_task("t-untimed", None, TaskStatus::Upcoming),
        reminder_task("t-garbage", Some("someday soon"), TaskStatus::Upcoming),
        reminder_task("t-ok", Some(&due), TaskStatus::Upcoming),
    ]);
    state
        .trashed_captures
        .push(capture("cap-dead", "Trashed capture"));
    let ids: Vec<String> = task_reminders_due(&state, now)
        .into_iter()
        .map(|reminder| reminder.task_id)
        .collect();
    assert_eq!(
        ids,
        vec!["t-ok"],
        "only the open visible timed task qualifies"
    );
}

#[test]
fn fired_task_reminder_pairs_never_reannounce_but_reschedules_may_fire() {
    let now = reminder_now();
    let due = reminder_due_minutes(now, 20);
    let mut state = reminder_state(vec![reminder_task("t", Some(&due), TaskStatus::Upcoming)]);
    let first = fire_task_reminders(&mut state, now);
    assert_eq!(first.len(), 1);
    assert!(
        state
            .task_reminders_fired
            .contains(&task_reminder_key("t", &due))
    );
    assert!(
        task_reminders_due(&state, now).is_empty(),
        "the same (task_id, due_at) pair never re-fires"
    );

    // A toggle round-trip keeps the fired key: re-enabling does not re-notify.
    update(&mut state, AppMessage::SetTaskRemindersEnabled(false));
    update(&mut state, AppMessage::SetTaskRemindersEnabled(true));
    assert!(
        task_reminders_due(&state, now).is_empty(),
        "off→on must not resurrect an announced pair"
    );

    // A reschedule is a new pair and announces again.
    let new_due = reminder_due_minutes(now, 5);
    state.tasks[0].due_at = Some(new_due.clone());
    let second = fire_task_reminders(&mut state, now);
    assert_eq!(second.len(), 1);
    assert!(
        state
            .task_reminders_fired
            .contains(&task_reminder_key("t", &new_due))
    );
}

#[test]
fn task_reminder_tick_raises_info_toast_and_one_notify_effect_per_task() {
    // TaskReminderTick reads the live clock, so dues are placed relative
    // to `now_local()` — deterministic against any wall clock.
    let now = now_local();
    let mut state = reminder_state(vec![
        reminder_task(
            "t-a",
            Some(&reminder_due_minutes(now, 10)),
            TaskStatus::Upcoming,
        ),
        reminder_task(
            "t-b",
            Some(&reminder_due_minutes(now, 25)),
            TaskStatus::Overdue,
        ),
    ]);
    let fx = update_with_effects(&mut state, AppMessage::TaskReminderTick);
    assert_eq!(fx.len(), 2, "one OS notification effect per fired task");
    assert!(matches!(
        &fx[0],
        AppEffect::NotifyTaskDue { title, .. } if title == "Remind t-a"
    ));
    let toast = state.toast.clone().expect("global toast raised");
    assert_eq!(toast.tone, ToastTone::Info);
    assert!(toast.text.contains("2 tasks due soon"));
    assert_eq!(state.task_reminders_fired.len(), 2);

    // A second tick with nothing new: no effects and no toast replacement.
    let toast_id = state.toast.as_ref().expect("toast still up").id;
    let fx = update_with_effects(&mut state, AppMessage::TaskReminderTick);
    assert!(fx.is_empty(), "deduplicated tick emits nothing");
    assert_eq!(state.toast.as_ref().expect("toast unchanged").id, toast_id);
}

#[test]
fn task_reminder_toast_copy_reads_single_and_multi() {
    assert_eq!(task_reminders_toast_text(&[]), "");
    let one = [TaskReminder {
        task_id: "t".to_owned(),
        title: "Pay rent".to_owned(),
        due_label: "Today 14:00".to_owned(),
        key: task_reminder_key("t", "2026-12-09T14:00:00"),
    }];
    assert_eq!(
        task_reminders_toast_text(&one),
        "Task due soon: Pay rent (Today 14:00)"
    );
    let many: Vec<TaskReminder> = (0..4)
        .map(|i| TaskReminder {
            task_id: format!("t{i}"),
            title: format!("Task {i}"),
            due_label: "Today 15:00".to_owned(),
            key: task_reminder_key(&format!("t{i}"), "2026-12-09T15:00:00"),
        })
        .collect();
    assert_eq!(
        task_reminders_toast_text(&many),
        "4 tasks due soon: Task 0 (Today 15:00), Task 1 (Today 15:00), Task 2 (Today 15:00), +1 more"
    );
}

#[test]
fn workspace_loaded_hydrates_task_reminders_toggle() {
    let mut state = boot();
    let mut data = sample_local_data();
    data.task_reminders_enabled = true;
    let _ = update_with_effects(&mut state, AppMessage::WorkspaceLoaded(Ok(Box::new(data))));
    assert!(
        state.task_reminders_enabled,
        "persisted opt-in lands on load"
    );
    assert!(state.store_backed);
}

#[test]
fn reset_clears_new_ui_state_fields() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectLibraryFilter(Some(CaptureKind::Web))),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DismissClipboardBanner),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CollectionDraftChanged(
            "Sample pile".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SubmitCollectionDraft),
    );
    update(&mut state, AppMessage::ResetMockData);
    assert_eq!(state, boot());
}

#[test]
fn close_overlay_dismisses_modal_first_then_inspector() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-note-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::SearchQueryChanged("note".to_owned()),
    );
    update(&mut state, AppMessage::SearchMoveSelection(2));
    // Tier 1: a modal is open, so CloseOverlay closes it and keeps the
    // inspector selection.
    update(&mut state, AppMessage::CloseOverlay);
    assert!(!state.quick_capture_open);
    assert!(!state.search_overlay.search_open);
    assert_eq!(state.selected_capture.as_deref(), Some("cap-note-1"));
    assert_eq!(state.search_overlay.search_selected_index, 0);
    // Tier 2: no modal open, so CloseOverlay dismisses the inspector.
    update(&mut state, AppMessage::CloseOverlay);
    assert_eq!(state.selected_capture, None);
    // Neither Esc tier records a pending sync change.
    assert!(state.pending_changes.is_empty());
    assert!(!state.sync_status.connected);
}

#[test]
fn close_overlay_esc_chain_prefers_modal_then_sidebar_overlay_then_inspector() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-note-1".to_owned())),
    );
    update(&mut state, AppMessage::OpenSidebarOverlay);
    update(&mut state, AppMessage::ToggleSearch);
    // Round 4N: opening Search auto-hides the peeking Overlay sidebar.
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    // Re-peek the sidebar via hover so the Esc tiers stay exercised.
    update(&mut state, AppMessage::OpenSidebarOverlay);
    // Tier 1: modal wins over everything.
    update(&mut state, AppMessage::CloseOverlay);
    assert!(!state.search_overlay.search_open);
    assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
    assert_eq!(state.selected_capture.as_deref(), Some("cap-note-1"));
    // Tier 2: the overlay sidebar collapses before the inspector.
    update(&mut state, AppMessage::CloseOverlay);
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    assert_eq!(state.selected_capture.as_deref(), Some("cap-note-1"));
    // Tier 3: with no modal and no overlay sidebar, the inspector goes.
    update(&mut state, AppMessage::CloseOverlay);
    assert_eq!(state.selected_capture, None);
    // No Esc tier records a pending sync change.
    assert!(state.pending_changes.is_empty());
}

fn capture(id: &str, title: &str) -> Capture {
    Capture {
        id: id.to_owned(),
        kind: CaptureKind::Note,
        title: title.to_owned(),
        summary: title.to_owned(),
        body: String::new(),
        audio_duration: None,
        image_caption: None,
        image_asset: None,
        audio_path: None,
        transcript: None,
        ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
        ai_discarded_image: false,
        tags: Vec::new(),
        links: Vec::new(),
        collection_ids: Vec::new(),
        related_ids: Vec::new(),
        created_label: "earlier".to_owned(),
        created_at: None,
        deleted_at: None,
    }
}

fn sample_local_data() -> LocalWorkspaceData {
    LocalWorkspaceData {
        hotkeys: HotkeyBindings::default(),
        global_hotkeys: GlobalHotkeyBindings::default(),
        captures: vec![capture("cap-db-1", "From disk")],
        tasks: vec![SpaceTask {
            id: "task-db-1".to_owned(),
            title: "From disk".to_owned(),
            due_label: "Tomorrow 09:00".to_owned(),
            status: TaskStatus::Upcoming,
            capture_id: None,
            priority: None,
            updated_at: None,
            due_at: Some("2026-12-08T09:00:00".to_owned()),
        }],
        events: Vec::new(),
        collections: Vec::new(),
        trashed_captures: Vec::new(),
        clipboard_preview: Some(ClipboardPreview {
            text: "disk clipboard".to_owned(),
            source_label: "Clipboard · disk".to_owned(),
        }),
        theme: ThemeMode::Dark,
        extra_dark_preferred: false,
        sidebar_mode: SidebarMode::Hidden,
        reduced_motion: true,
        clipboard_suggest_enabled: true,
        task_reminders_enabled: false,
        ai_config: crate::app::AiConfigData::default(),
        managed_ai: crate::app::ManagedAiConfigData::default(),
        db_location: "in-memory".to_owned(),
    }
}

fn is_uuidv7(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|u| u.get_version() == Some(uuid::Version::SortRand))
}

#[test]
fn new_local_entities_mint_uuidv7_ids() {
    // Every local mint path shares `new_local_id` (ADR-0008 §5):
    // notes, clipboard notes, voice captures, extracted/due tasks, and
    // manual collections all produce UUIDv7 (Version::SortRand).
    for _ in 0..8 {
        let id = super::new_local_id();
        assert!(is_uuidv7(&id), "{id} is not a UUIDv7 string");
    }

    let baseline = boot();
    let mut state = boot();
    // Quick capture with a due date mints a UUIDv7 capture and task.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Uuid idea".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(
            "tomorrow".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    let capture_id = state.captures.last().unwrap().id.clone();
    assert!(is_uuidv7(&capture_id), "capture id {capture_id}");
    assert!(
        state.tasks.iter().any(|t| is_uuidv7(&t.id)),
        "due task must carry a UUIDv7 id"
    );

    // Clipboard capture (mock handoff preview).
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CaptureClipboard),
    );
    assert!(is_uuidv7(&state.captures.last().unwrap().id.clone()));

    // Manual collection.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CreateCollection("Uuid pile".to_owned())),
    );
    let collection_id = state.collections.last().unwrap().id.clone();
    assert!(is_uuidv7(&collection_id), "collection id {collection_id}");

    // Sample/mock ids stay as they are — they are never re-minted, and
    // exactly the three new local entities were appended.
    assert!(!is_uuidv7(&state.captures[0].id));
    assert_eq!(state.captures.len(), baseline.captures.len() + 2);
    assert_eq!(state.tasks.len(), baseline.tasks.len() + 1);
    assert_eq!(state.collections.len(), baseline.collections.len() + 1);
    assert!(
        baseline
            .captures
            .iter()
            .all(|c| !is_uuidv7(&c.id) && c.collection_ids.iter().all(|id| !is_uuidv7(id)))
    );
}

#[test]
fn local_mutations_emit_store_effects() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Persist me".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert_eq!(fx.len(), 1);
    let quick_id = state.captures.last().unwrap().id.clone();
    assert!(is_uuidv7(&quick_id), "quick capture id {quick_id}");
    assert!(
        matches!(&fx[0], AppEffect::Capture(CaptureEffect::StoreSaveCapture{ capture }) if capture.id == quick_id)
    );

    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::CaptureClipboard),
    );
    let clipboard_id = state.captures.last().unwrap().id.clone();
    assert!(
        is_uuidv7(&clipboard_id),
        "clipboard capture id {clipboard_id}"
    );
    assert!(
        matches!(&fx[0], AppEffect::Capture(CaptureEffect::StoreSaveCapture{ capture }) if capture.id == clipboard_id)
    );

    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleTaskComplete("task-1".to_owned())),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::StoreToggleTask {
            task_id: "task-1".to_owned(),
            status: TaskStatus::Completed
        })]
    );

    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::CreateCollection("Pile".to_owned())),
    );
    assert!(
        matches!(&fx[0], AppEffect::Capture(CaptureEffect::StoreSaveCollection{ collection }) if collection.name == "Pile")
    );
    let col_id = state.collections.last().unwrap().id.clone();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleCollectionMembership {
            capture_id: "cap-note-1".to_owned(),
            collection_id: col_id.clone(),
        }),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(
            CaptureEffect::StoreToggleCollectionMembership {
                capture_id: "cap-note-1".to_owned(),
                collection_id: col_id
            }
        )]
    );

    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteCapture(quick_id.clone())),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::StoreDeleteCapture {
            capture_id: quick_id
        })]
    );

    let fx = update_with_effects(&mut state, AppMessage::ResetMockData);
    assert_eq!(fx, vec![AppEffect::StoreResetSampleData]);
}

#[test]
fn clear_workspace_clears_local_lists_and_refuses_when_connected() {
    let mut state = boot();
    let fx = update_with_effects(&mut state, AppMessage::ClearWorkspace);
    assert_eq!(fx, vec![AppEffect::StoreClearWorkspace]);
    assert!(state.captures.is_empty());
    assert!(state.tasks.is_empty());
    assert!(state.events.is_empty());
    assert!(state.collections.is_empty());
    assert!(state.selected_capture.is_none());
    assert_eq!(
        state.pending_changes.last().unwrap().kind,
        "workspace-clear"
    );
    // Connected refusal: no destructive effect, honest banner instead.
    state.sync_status.connected = true;
    let fx = update_with_effects(&mut state, AppMessage::ClearWorkspace);
    assert!(fx.is_empty());
    assert!(state.mcp_error.is_some());
}

#[test]
fn effect_routing_helpers_split_mcp_and_store_families() {
    assert!(AppEffect::Mcp(McpEffect::McpCheckHealth).is_mcp());
    assert!(!AppEffect::Mcp(McpEffect::McpCheckHealth).is_store());
    assert!(
        AppEffect::Mcp(McpEffect::McpSearchRemote {
            seq: 1,
            query: "x".to_owned()
        })
        .is_mcp()
    );
    assert!(AppEffect::StoreReloadWorkspace.is_store());
    assert!(!AppEffect::StoreReloadWorkspace.is_mcp());
    assert!(
        AppEffect::StoreSearch {
            seq: 1,
            query: "x".to_owned()
        }
        .is_store()
    );
}

#[test]
fn reset_still_restores_pristine_state_with_new_persistence_fields() {
    let mut state = boot();
    let _ = update_with_effects(&mut state, AppMessage::PersistenceFailed("boom".to_owned()));
    state.search_overlay.local_search_capture_ids = Some(vec!["cap-note-1".to_owned()]);
    state.db_location = "in-memory".to_owned();
    update(&mut state, AppMessage::ResetMockData);
    assert_eq!(state, boot());
}

#[test]
fn store_mode_is_quiet_honest_and_task_delete_wired() {
    let mut state = boot();
    let _ = update_with_effects(
        &mut state,
        AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
    );
    assert!(state.store_backed);
    assert!(state.status.contains("SQLite"));
    assert!(!state.status.contains("synthetic sample data"));
    // Real store clipboard state, not the mock ghost banner.
    assert_eq!(
        state
            .clipboard_preview
            .as_ref()
            .expect("store clipboard")
            .source_label,
        "Clipboard · disk"
    );
    // Local mutations persist directly: zero phantom pending changes.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureBodyChanged(
            "quiet body".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert!(matches!(
        &fx[0],
        AppEffect::Capture(CaptureEffect::StoreSaveCapture { .. })
    ));
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteTask("task-db-1".to_owned())),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::StoreDeleteTask {
            task_id: "task-db-1".to_owned()
        })]
    );
    assert!(!state.tasks.iter().any(|t| t.id == "task-db-1"));
    assert!(
        state.pending_changes.is_empty(),
        "store mode must stay quiet"
    );
}

#[test]
fn store_workspace_without_clipboard_clears_ghost_banner() {
    let mut data = sample_local_data();
    data.clipboard_preview = None;
    let mut state = boot();
    assert!(state.clipboard_preview.is_some());
    let _ = update_with_effects(&mut state, AppMessage::WorkspaceLoaded(Ok(Box::new(data))));
    assert!(
        state.clipboard_preview.is_none(),
        "no ghost clipboard after reload"
    );
}

#[test]
fn persistence_failure_reloads_and_keeps_banner_until_dismissed() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::PersistenceFailed("write failed".to_owned()),
    );
    assert_eq!(fx, vec![AppEffect::StoreReloadWorkspace]);
    assert_eq!(state.persistence_error.as_deref(), Some("write failed"));
    // A successful reload must not silently hide the failure banner.
    let _ = update_with_effects(
        &mut state,
        AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
    );
    assert_eq!(state.persistence_error.as_deref(), Some("write failed"));
    update(&mut state, AppMessage::DismissPersistenceError);
    assert!(state.persistence_error.is_none());
}

#[test]
fn reset_in_store_mode_preserves_persisted_prefs_and_drops_ghost_clipboard() {
    let mut state = boot();
    let _ = update_with_effects(
        &mut state,
        AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
    );
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    assert!(state.reduced_motion);
    assert_eq!(state.db_location, "in-memory");
    let fx = update_with_effects(&mut state, AppMessage::ResetMockData);
    assert_eq!(fx, vec![AppEffect::StoreResetSampleData]);
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    assert!(state.reduced_motion);
    assert_eq!(state.db_location, "in-memory");
    assert!(state.clipboard_preview.is_none());
    assert_eq!(state.theme, ThemeMode::Dark);
}

#[test]
fn store_mode_fallback_labels_drop_sample_suffix() {
    let mut state = boot();
    let _ = update_with_effects(
        &mut state,
        AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureBodyChanged(
            "body only".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert_eq!(state.captures.last().unwrap().title, UNTITLED_NOTE_TITLE);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CaptureClipboard),
    );
    assert_eq!(state.captures.last().unwrap().title, CLIPBOARD_NOTE_TITLE);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SubmitCollectionDraft),
    );
    assert_eq!(
        state.collections.last().unwrap().name,
        UNTITLED_COLLECTION_NAME
    );
}

#[test]
fn delete_event_removes_from_state_and_refuses_when_connected() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteEvent("evt-1".to_owned())),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::StoreDeleteEvent {
            event_id: "evt-1".to_owned()
        })]
    );
    assert!(!state.events.iter().any(|e| e.id == "evt-1"));
    // Unknown ids are honest no-ops.
    assert!(
        update_with_effects(
            &mut state,
            AppMessage::Capture(CaptureMessage::DeleteEvent("nope".to_owned()))
        )
        .is_empty()
    );
    // Connected refusal: honest banner, no destructive local effect.
    state.sync_status.connected = true;
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteEvent("evt-2".to_owned())),
    );
    assert!(fx.is_empty());
    assert!(state.mcp_error.is_some());
    assert!(state.events.iter().any(|e| e.id == "evt-2"));
}

#[test]
fn close_overlay_precedence_menu_then_lightbox_then_edit_then_modal() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-note-1".to_owned())),
    );
    // The Quick Capture modal auto-collapses an Overlay sidebar when it
    // opens, so raise the sidebar overlay only after the modal is open.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(&mut state, AppMessage::OpenSidebarOverlay);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::StartEditCapture("cap-note-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::OpenImageLightbox {
            path: "/tmp/shot.png".to_owned(),
            title: "Shot".to_owned(),
            caption: None,
        }),
    );
    update(
        &mut state,
        AppMessage::OpenContextMenu(ContextMenuTarget::Collection("col-manual-1".to_owned())),
    );
    update(&mut state, AppMessage::CloseOverlay);
    assert!(state.context_menu.is_none());
    assert!(state.image_lightbox.is_some());
    update(&mut state, AppMessage::CloseOverlay);
    assert!(state.image_lightbox.is_none());
    assert!(state.inline_edit.editing_capture_id.is_some());
    update(&mut state, AppMessage::CloseOverlay);
    assert!(state.inline_edit.editing_capture_id.is_none());
    assert!(state.quick_capture_open);
    update(&mut state, AppMessage::CloseOverlay);
    assert!(!state.quick_capture_open);
    assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
    update(&mut state, AppMessage::CloseOverlay);
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    assert!(state.selected_capture.is_some());
    update(&mut state, AppMessage::CloseOverlay);
    assert!(state.selected_capture.is_none());
}
