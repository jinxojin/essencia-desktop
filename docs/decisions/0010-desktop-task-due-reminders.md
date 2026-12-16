# ADR-0010: Opt-in Desktop Task Due Reminders (toast + best-effort OS notify)

- **Status:** Accepted
- **Date:** 2026-12-16
- **Scope:** Desktop parity counterpart to mobile ADR-0099 (`essencia-mobile/docs/decisions/0099-task-reminders.md`), which explicitly recorded desktop notifications as a coordination item: an opt-in `Settings → Appearance` "Task due reminders" switch, a 30-second reminder poll while enabled, one global info toast per fired batch, and a best-effort Linux `notify-send` per task.
- **Coordinates with:** ADR-0001 (layer boundaries), ADR-0002 (SQLite persistence + settings rows), ADR-0004 (chrono timestamps / floating-local `due_at` parsing), mobile ADR-0099 (never-notifies invariants, `(task_id, due_at)` dedup, T−30 lead).

## Context

Due tasks are visible in For You and the Tasks view, but nothing surfaces them as the due time approaches while the app is open on the desktop. Mobile solves this with exact alarms (T−30) because the app is usually closed; desktop has no alarm/permission framework to mirror, and adding one (systemd timers, a daemon, or a tray autostart) would mean either new dependencies or a background process the user never started — both against AGENTS.md rule 6 and the project's silence principle.

Requirements that must hold (mobile ADR-0099 invariants):

1. Reminders are **opt-in**: nothing ever notifies until the user enables the toggle, and disabling stops all polling immediately.
2. Only tasks with a **structured, parseable** `due_at` qualify; untimed dues never notify.
3. **Completed** tasks and tasks hidden by Trash never notify.
4. A `(task_id, due_at)` pair is announced **at most once**; a reschedule changes the key, so the moved task may announce again.
5. Announcements must be deterministic and unit-testable without a wall clock or a real notification daemon.

## Decisions

### 1. In-app polling while the app is open, gated by the toggle

The Layer-2 shell subscribes to `iced::time::every(Duration::from_secs(30))` mapped to `AppMessage::TaskReminderTick`, but **only** while `AppState::task_reminders_enabled` is on (predicate `should_poll_task_reminders`, mirroring `should_probe_clipboard_on_focus` so the mapping closure stays zero-sized). Turning the toggle off drops the subscription on the next rebuild, so a disabled toggle polls exactly zero. `TASK_REMINDER_TICK_SECONDS = 30` covers the T−30 lead window with no missed minute.

No new dependency: `iced::time::every` already exists behind iced's enabled `tokio` feature.

### 2. Pure core evaluation with an explicit `now`

`src/app` owns the decision logic, deterministic against an injected clock (same pattern as `todays_schedule`):

- `task_reminders_due(state, now)` — pure eligibility filter; a task qualifies when the toggle is on, `status != TaskStatus::Completed`, `!task_hidden_by_trash`, `parse_local_iso(due_at)` succeeds, `due_at ∈ [now − 15min, now + 30min]`, and `task_reminders_fired` lacks the key.
- `fire_task_reminders(state, now)` — evaluates and marks the returned pairs as announced.
- `task_reminders_toast_text` — toast copy (`Task due soon: Title (Today 14:00)`, or `N tasks due soon: …, +M more`).

Desktop deliberately widens mobile's `(now, now + 35min]` to `[now − 15min, now + 30min]`: a desktop session is frequently opened *after* the due time passed, and mobile's "overdue-at-fire tasks are skipped" rule exists only because an Android alarm fires exactly at T−30. The lead is unchanged at 30 minutes; the 15-minute past-due grace is a documented desktop difference, not a parity regression.

### 3. Session-only dedup, zero migrations

`AppState::task_reminders_fired: BTreeSet<String>` holds the announced `"{task_id}@{due_at}"` keys for the current session only. Persisting fired keys would require a new SQLite migration (out of scope), so a restart may re-announce a task whose window is still open — the accepted trade-off, matching mobile's key *shape* without a new table.

### 4. Toast is authoritative; `notify-send` is best-effort and test-gated

`AppMessage::TaskReminderTick` raises the existing global info toast inside the pure core transition and emits one new `AppEffect::NotifyTaskDue { title, due_label }` per fired task, routed under the new `EffectFamily::Notify` and executed directly by the Layer-2 shell (no runtime owns it, like `EffectFamily::Hotkey`). The shell helper `os_notify_task_due` spawns a direct-argv `notify-send` — never a shell string — and is compiled out under `#[cfg(all(target_os = "linux", not(test)))]`, mirroring the pairing transport helper in `src/integrations/peer_transport.rs`. Unit tests therefore can never spawn a real notification, and non-Linux builds do nothing at all. Failures are ignored: the in-app toast is the announcement of record.

### 5. Persistence

`SETTING_TASK_REMINDERS = "task_reminders_enabled"` (`"1"` / `"0"`) joins the existing settings table; `load_preferences` reads `== Some("1")`, so an unset row is **off** (unlike `clipboard_suggest_enabled`, which defaults on). `AppEffect::StoreSaveTaskReminders` runs through `StoreRuntime` with `quiet(...)`, exactly like `StoreSaveClipboardSuggest`. `WorkspacePreferences::task_reminders_enabled` carries `#[serde(default)]` so older snapshots deserialize unchanged, and `WorkspaceLoaded` hydrates the toggle.

## Consequences

- **+** Zero new dependencies, zero migrations, zero background process: reminders cost one 30-second timer only while the user opted in.
- **+** All five ADR-0099 invariants are enforced in pure `src/app` code and covered by tests (window edges, completed/trash/untimed/garbage exclusions, dedup + reschedule re-fire, disabled-tick inertness, toast copy).
- **+** Layer rule preserved: `src/app` never learns how notifications are delivered, `src/ui` never touches persistence directly.
- **−** Dedup is session-only, so restarting the app can re-announce a task still inside its window.
- **−** Reminders only fire while Essencia is running; a closed desktop app stays silent (no autostart/tray in this phase).
- **−** Linux-only OS notifications (`notify-send`); other platforms get the in-app toast only.
