//! Layer 2 — Iced 0.14 UI shell.
//!
//! Depends on [`crate::app`] and `iced` only. This layer must never import
//! `crate::database`, `crate::integrations`, or `crate::services`.

pub mod components;
pub mod icons;
pub mod keyboard;
pub mod motion;
pub mod theme;
pub mod views;

use crate::app::ipc_runtime::{
    RebindOutcome, next_hotkey_trigger, open_global_shortcut_portal, rebind_global_hotkeys,
    start_global_hotkey_runtime,
};
use crate::app::{
    self, APP_TITLE, AiMessage, AiRuntime, AppEffect, AppMessage, AppState, CaptureMessage,
    GlobalHotkeyBackend, GlobalHotkeyBindings, HotkeyCombo, HotkeyEffect, HotkeyMessage, IpcServer,
    PeerSyncMessage, QuickCaptureField, SettingsTab, SidebarMode, StoreOpenTarget, StoreRuntime,
    ThemeMode, TriggerCommand, VoiceCaptureMode, WorkspaceView, default_ipc_socket_path,
    trigger_to_app_message,
};
use crate::ui::keyboard::{keyboard_event_to_message, sidebar_nav_shortcut};
use crate::ui::motion::{MotionState, is_active_pulse};
use iced::window::{self, Event as WindowEventKind, Id as WindowId, Settings as WindowSettings};
use iced::{Element, Size, Task};
use std::time::{Duration, Instant};

/// Parsed command-line launch options for the desktop shell.
///
/// Supported flags (mirroring `examples/design_showcase.rs` conventions):
/// * `--dark` — boot in Dark mode.
/// * `--view <for-you|library|collections|search|settings>` — boot
///   on an Essential Space navigation view.
/// * `--overlay <quick-capture|search>` — open a modal dialog on launch.
/// * `--query <text>` — prefill the Search dialog input (visual verification
///   of the expanded Spotlight state when combined with `--overlay search`).
/// * `--select <capture-id>` — select a capture on boot so the Detail
///   Inspector is visible immediately (live inspector screenshots).
/// * `--no-motion` — boot with `reduced_motion` enabled so every damped
///   spring collapses to instant 0ms snaps and no frame subscription runs.
/// * `--db <path>` — open a specific SQLite database file instead of the
///   OS-native default location.
/// * `--memory` — run against a shared in-memory database (nothing is
///   persisted to disk). Takes precedence over `--db`.
///
/// `--dark` and `--no-motion` are SESSION-ONLY overrides: they beat the
/// persisted preferences returned by the on-boot `WorkspaceLoaded` load and
/// are never written back to the database.
///
/// Unknown arguments are reported on stderr and ignored, so the parse is
/// total and unit-testable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchOverlay {
    /// No modal dialog open on boot.
    None,
    /// Open the Quick Capture modal dialog on boot.
    QuickCapture,
    /// Open the centered Search dialog on boot.
    Search,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchOptions {
    /// Boot in Dark mode instead of Light.
    pub dark: bool,
    /// Initial navigation view.
    pub view: WorkspaceView,
    /// Optional modal dialog open on boot.
    pub overlay: LaunchOverlay,
    /// Initial Search dialog query (empty string = idle Spotlight bar).
    pub query: String,
    /// Capture id selected on boot (`None` = no Detail Inspector open).
    pub selected_capture: Option<String>,
    /// Optional Settings sub-tab opened on boot (`--settings-tab`).
    pub settings_tab: Option<SettingsTab>,
    /// Disable spring animation on boot (`--no-motion` → reduced motion).
    pub no_motion: bool,
    /// Custom SQLite database path (`--db <path>`; `None` = OS default).
    pub db_path: Option<String>,
    /// Shared in-memory database, nothing persisted (`--memory`).
    pub memory: bool,
    /// Semantic trigger requested via `--trigger capture|voice|search|focus`
    /// (`-t`). The CLI attempts to hand it to a running instance over the
    /// IPC socket first; only when no instance answers does the booted app
    /// run it on startup.
    pub trigger: Option<TriggerCommand>,
    /// Opt out of single-instance handoff (`--new-instance`): always boot a
    /// fresh window instead of forwarding triggers to a running instance.
    pub new_instance: bool,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        LaunchOptions {
            dark: false,
            view: WorkspaceView::ForYou,
            overlay: LaunchOverlay::None,
            query: String::new(),
            selected_capture: None,
            settings_tab: None,
            no_motion: false,
            db_path: None,
            memory: false,
            trigger: None,
            new_instance: false,
        }
    }
}

impl LaunchOptions {
    /// Parse launch flags from an argument iterator (args after the binary).
    pub fn parse<I: Iterator<Item = String>>(args: I) -> Self {
        let mut options = Self::default();
        let mut args = args;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--dark" => options.dark = true,
                "--view" => match args.next().as_deref().and_then(Self::parse_view) {
                    Some(view) => options.view = view,
                    None => {
                        eprintln!(
                            "essencia: --view expects \
                             for-you|library|collections|search|settings"
                        )
                    }
                },
                "--overlay" => match args.next().as_deref().and_then(Self::parse_overlay) {
                    Some(overlay) => options.overlay = overlay,
                    None => {
                        eprintln!("essencia: --overlay expects quick-capture|search")
                    }
                },
                "--query" => match args.next() {
                    Some(value) => options.query = value,
                    None => eprintln!("essencia: --query expects a search text value"),
                },
                "--select" => match args.next().filter(|value| !value.trim().is_empty()) {
                    Some(value) => options.selected_capture = Some(value),
                    None => eprintln!("essencia: --select expects a capture id"),
                },
                "--settings-tab" => {
                    match args.next().as_deref().and_then(Self::parse_settings_tab) {
                        Some(tab) => options.settings_tab = Some(tab),
                        None => eprintln!(
                            "essencia: --settings-tab expects \
                             appearance|local-ai|hotkeys|storage|peer-sync|about"
                        ),
                    }
                }
                "--no-motion" => options.no_motion = true,
                "--db" => match args.next().filter(|value| !value.trim().is_empty()) {
                    Some(value) => options.db_path = Some(value),
                    None => eprintln!("essencia: --db expects a database file path"),
                },
                "--memory" => options.memory = true,
                "--trigger" | "-t" => {
                    match args.next().as_deref().and_then(TriggerCommand::parse_str) {
                        Some(cmd) => options.trigger = Some(cmd),
                        None => eprintln!("essencia: --trigger expects capture|voice|search|focus"),
                    }
                }
                "--new-instance" => options.new_instance = true,
                other => eprintln!("essencia: ignoring unknown argument '{other}'"),
            }
        }
        options
    }

    /// Parse a single `--overlay` value; `None` for unknown values.
    pub fn parse_overlay(value: &str) -> Option<LaunchOverlay> {
        match value {
            "quick-capture" => Some(LaunchOverlay::QuickCapture),
            "search" => Some(LaunchOverlay::Search),
            _ => None,
        }
    }

    /// Parse a single `--view` value; `None` for unknown values.
    pub fn parse_view(value: &str) -> Option<WorkspaceView> {
        match value {
            "for-you" => Some(WorkspaceView::ForYou),
            "library" => Some(WorkspaceView::Library),
            "collections" => Some(WorkspaceView::Collections),
            "search" => Some(WorkspaceView::Search),
            "settings" => Some(WorkspaceView::Settings),
            _ => None,
        }
    }

    /// Parse a single `--settings-tab` value; `None` for unknown values.
    pub fn parse_settings_tab(value: &str) -> Option<SettingsTab> {
        match value {
            "appearance" => Some(SettingsTab::Appearance),
            "local-ai" | "local-models" => Some(SettingsTab::LocalAi),
            "hotkeys" => Some(SettingsTab::Hotkeys),
            "storage" => Some(SettingsTab::Storage),
            "peer-sync" | "sync" => Some(SettingsTab::PeerSync),
            "about" => Some(SettingsTab::About),
            _ => None,
        }
    }

    /// Resolve the [`StoreOpenTarget`] paired with these options:
    /// `--memory` wins over `--db`; neither flag opens the OS default file.
    pub fn store_target(&self) -> StoreOpenTarget {
        if self.memory {
            StoreOpenTarget::InMemory
        } else if let Some(path) = &self.db_path {
            StoreOpenTarget::File(std::path::PathBuf::from(path))
        } else {
            StoreOpenTarget::DefaultFile
        }
    }

    /// Build the initial application state with these options applied.
    pub fn boot(&self) -> AppState {
        let theme = if self.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        let mut state = app::boot_with_theme(theme);
        state.view = self.view;
        state.reduced_motion = self.no_motion;
        if let Some(tab) = self.settings_tab {
            state.view = WorkspaceView::Settings;
            state.settings_tab = Some(tab);
        }
        match self.overlay {
            LaunchOverlay::None => {}
            LaunchOverlay::QuickCapture => state.quick_capture_open = true,
            LaunchOverlay::Search => state.search_overlay.search_open = true,
        }
        if !self.query.is_empty() {
            state.search_overlay.search_query = self.query.clone();
        }
        if let Some(capture_id) = &self.selected_capture {
            app::update(
                &mut state,
                AppMessage::Capture(CaptureMessage::SelectCapture(capture_id.clone())),
            );
        }
        state
    }

    /// True when boot opens the Search dialog, which then needs an immediate
    /// keyboard focus task so the first keystroke types into the input.
    pub fn boots_search_focused(&self) -> bool {
        matches!(self.overlay, LaunchOverlay::Search)
    }

    /// Initial [`Task`] paired with [`LaunchOptions::boot`]: focuses the
    /// Spotlight input when Search boots open (e.g. `--overlay search`) and
    /// the Quick Capture TITLE when that drawer boots open.
    pub fn boot_task(&self) -> Task<AppMessage> {
        match self.overlay {
            LaunchOverlay::Search => focus_search_task(),
            LaunchOverlay::QuickCapture => focus_quick_capture_task(),
            LaunchOverlay::None => Task::none(),
        }
    }
}

/// Dispatches keyboard focus to the Spotlight search input
/// ([`views::search_input_id`]).
pub fn focus_search_task() -> Task<AppMessage> {
    iced::widget::operation::focus(views::search_input_id())
}

/// Dispatches keyboard focus to the Quick Capture TITLE field
/// ([`views::quick_capture_title_id`]) so the first keystroke writes the title.
pub fn focus_quick_capture_task() -> Task<AppMessage> {
    iced::widget::operation::focus(views::quick_capture_title_id())
}

/// Stable focus [`iced::widget::Id`] for a [`QuickCaptureField`] — TITLE,
/// DETAILS, or TASK DUE — the three fields `Tab`/`Shift+Tab` cycles through
/// while Quick Capture is open (`Task 4L-2`).
pub fn quick_capture_field_id(field: QuickCaptureField) -> iced::widget::Id {
    match field {
        QuickCaptureField::Title => views::quick_capture_title_id(),
        QuickCaptureField::Details => views::quick_capture_details_id(),
        QuickCaptureField::Due => views::quick_capture_due_id(),
    }
}

/// Dispatches keyboard focus to whichever [`QuickCaptureField`] app-core
/// currently tracks after a `QuickCaptureCycleField` transition.
pub fn quick_capture_field_focus_task(field: QuickCaptureField) -> Task<AppMessage> {
    iced::widget::operation::focus(quick_capture_field_id(field))
}

/// Keyboard-only fallback for `Tab`/`Shift+Tab` outside Quick Capture:
/// dispatches Iced's native `focus_next`/`focus_previous` operations, which
/// wrap around every focusable widget in the tree (Phase 7 audit: Iced 0.14
/// registers focus only for `text_input`/`text_editor` — buttons and other
/// controls stay unreachable by keyboard upstream, documented honestly in
/// `docs/ACCESSIBILITY.md` rather than papered over).
pub fn focus_cycle_task(reverse: bool) -> Task<AppMessage> {
    if reverse {
        iced::widget::operation::focus_previous()
    } else {
        iced::widget::operation::focus_next()
    }
}

/// Pure routing gate for the `Tab`/`Shift+Tab` keystroke: `Some(reverse)`
/// when a `QuickCaptureCycleField` message must fall back to native focus
/// cycling because Quick Capture is CLOSED (previously the keystroke was
/// dropped, so main views had no keyboard traversal at all), `None` when the
/// Quick Capture drawer owns the cycle or the message is not a cycle.
pub fn focus_cycle_fallback(quick_capture_open: bool, message: &AppMessage) -> Option<bool> {
    match message {
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse })
            if !quick_capture_open =>
        {
            Some(*reverse)
        }
        _ => None,
    }
}

/// Proportional vertical scroll offset (`0.0` = first row at the top, `1.0` =
/// last row at the bottom) for the highlighted Spotlight result. Pure and
/// total-guarded: `total == 0` (no results) or a single row yields `0.0`, and
/// an out-of-range selection clamps into `[0.0, 1.0]`.
pub fn search_scroll_ratio(selected: usize, total: usize) -> f32 {
    if total <= 1 {
        return 0.0;
    }
    let last = total - 1;
    selected.min(last) as f32 / last as f32
}

/// Snaps the Spotlight results scrollable ([`views::search_results_scroll_id`])
/// to a proportional [`iced::widget::scrollable::RelativeOffset`], keeping the
/// highlighted row inside the viewport while `↑↓` walks the list.
pub fn search_scroll_snap_task(ratio: f32) -> Task<AppMessage> {
    iced::widget::operation::snap_to(
        views::search_results_scroll_id(),
        iced::widget::scrollable::RelativeOffset {
            x: 0.0,
            y: ratio.clamp(0.0, 1.0),
        },
    )
}

/// Whether a transition must snap the Spotlight results viewport: Search is
/// still open after the transition and either the highlighted index moved
/// (`SearchMoveSelection`) or the query changed and reset it
/// (`SearchQueryChanged`). Pure predicate so tests can gate the routing.
pub fn search_scroll_follow_needed(
    index_before: usize,
    query_changed: bool,
    state_after: &AppState,
) -> bool {
    state_after.search_overlay.search_open
        && (query_changed || index_before != state_after.search_overlay.search_selected_index)
}

/// Whether a transition must (re-)dispatch focus to the Spotlight input:
/// Search just opened (closed → open) or the query was cleared to empty
/// while open. Ordinary non-empty typing keystrokes never refocus, so the
/// caret position and selection stay untouched while typing.
pub fn search_should_refocus(
    open_before: bool,
    query_before: &str,
    state_after: &AppState,
) -> bool {
    if !state_after.search_overlay.search_open {
        return false;
    }
    let opened = !open_before;
    let cleared_to_empty = !query_before.trim().is_empty()
        && state_after.search_overlay.search_query.trim().is_empty();
    opened || cleared_to_empty
}

/// Whether a transition must dispatch focus to the Quick Capture TITLE:
/// only the closed → open transition (Ctrl+N, the sidebar button, or the
/// `--overlay quick-capture` boot path). Typing inside the drawer never
/// refocuses, so the caret in TITLE/DETAILS/TASK DUE stays put.
pub fn quick_capture_should_focus(open_before: bool, state_after: &AppState) -> bool {
    !open_before && state_after.quick_capture_open
}

/// Which overlay input a shell transition must dispatch focus to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTarget {
    /// The Spotlight search input ([`views::search_input_id`]).
    Search,
    /// The Quick Capture TITLE field ([`views::quick_capture_title_id`]).
    QuickCapture,
}

/// Resolve the [`FocusTarget`] (if any) a transition dispatches: the Spotlight
/// input when Search opens or its query clears to empty while open, and the
/// Quick Capture TITLE when that drawer opens. Ordinary typing yields `None`,
/// so caret positions are never disturbed.
pub fn focus_target(
    search_open_before: bool,
    capture_open_before: bool,
    query_before: &str,
    state_after: &AppState,
) -> Option<FocusTarget> {
    if search_should_refocus(search_open_before, query_before, state_after) {
        Some(FocusTarget::Search)
    } else if quick_capture_should_focus(capture_open_before, state_after) {
        Some(FocusTarget::QuickCapture)
    } else {
        None
    }
}

/// Dispatch the focus [`Task`] paired with a [`FocusTarget`].
pub fn focus_task_for(target: FocusTarget) -> Task<AppMessage> {
    match target {
        FocusTarget::Search => focus_search_task(),
        FocusTarget::QuickCapture => focus_quick_capture_task(),
    }
}

/// The Iced shell state: the pure [`AppState`] core plus the [`MotionState`]
/// spring set mirroring it. Views read both; every spring target is synced
/// from app state inside [`update_shell`], so app-core stays animation-free.
#[derive(Debug, Clone)]
pub struct ShellState {
    /// The pure app-core state.
    pub app: AppState,
    /// Per-widget damped springs synced from `app` every transition.
    pub motion: MotionState,
    /// Optional opaque local SQLite + FTS5 runtime (`None` in pure unit
    /// tests, so [`ShellState::new`] stays zero-IO).
    store: Option<StoreRuntime>,
    /// Opaque Local AI + media runtime (screen capture, voice recorder,
    /// capture pipeline). Zero-IO on construction; never `None`.
    pub ai_runtime: AiRuntime,
    /// Session-only launch overrides re-applied after every
    /// [`AppMessage::WorkspaceLoaded`], so `--dark`/`--no-motion` beat the
    /// persisted preferences without ever writing them back.
    cli: LaunchOptions,
    /// Monotonic sequence stamping each Essential Key press: a hold-threshold
    /// reply carrying a stale sequence is dropped (the key was released or
    /// re-pressed since the timer was armed).
    essential_hold_seq: u64,
    /// `true` while the Essential Key is physically held down.
    essential_key_down: bool,
    /// `true` once the 300 ms threshold promoted this press into a
    /// hold-recording, so the release resolves as stop-and-process instead of
    /// a text tap.
    essential_promoted_to_hold: bool,
    /// Path of the single-instance IPC socket this shell listens on
    /// (`$XDG_RUNTIME_DIR/essencia.sock`, OS data-dir fallback).
    /// Zero-IO on construction: env resolution only.
    pub ipc_socket_path: std::path::PathBuf,
    /// `true` once the Layer-4 global hotkey runtime boot has been
    /// dispatched (ADR-0007), so a repeated `WorkspaceLoaded` never starts a
    /// second manager (one process-global native hotkey bridge per process).
    global_hotkey_runtime_started: bool,
    /// The opaque [`iced::window::Id`] of the main application window, opened
    /// at boot through the `iced::daemon` multi-window API (`None` in pure
    /// unit tests, which never run a runtime).
    pub main_window: Option<WindowId>,
    /// `true` while the MAIN window currently holds keyboard focus, tracked
    /// via per-window `iced::window::events()`. A global trigger arriving
    /// while the main window is unfocused opens the compact floating popup
    /// instead of stealing focus from the user's current workspace.
    pub main_window_focused: bool,
    /// The compact floating popup window opened for an unfocused global
    /// trigger (`None` = no overlay). Closing it — on modal dismissal or a
    /// close request — clears this field without quitting the daemon.
    pub overlay_window: Option<WindowId>,
    /// Active 3-frame Pica mascot animation frame (`0..=2`). Reset to `0` on
    /// view switches and forced to `0` under `reduced_motion`.
    pub mascot_frame: u8,
    /// Window focus flag controlling periodic mascot animation ticks
    /// (defaults to `true` so initial focused launches animate cleanly).
    pub window_focused: bool,
    /// Capture id requested via `--select <id>` waiting for the async
    /// `WorkspaceLoaded` snapshot before selecting.
    pending_select_id: Option<String>,
}

impl ShellState {
    /// Wrap `app` with every spring already settled at its current target,
    /// so boot renders the final layout with no intro animation. Zero-IO:
    /// no runtime is constructed.
    pub fn new(app: AppState) -> Self {
        let motion = MotionState::from_state(&app);
        ShellState {
            app,
            motion,
            store: None,
            ai_runtime: AiRuntime::new(),
            cli: LaunchOptions::default(),
            essential_hold_seq: 0,
            essential_key_down: false,
            essential_promoted_to_hold: false,
            ipc_socket_path: default_ipc_socket_path(),
            global_hotkey_runtime_started: false,
            main_window: None,
            main_window_focused: false,
            overlay_window: None,
            mascot_frame: 0,
            window_focused: true,
            pending_select_id: None,
        }
    }

    /// Wrap `app` with the local [`StoreRuntime`] opened for
    /// `options.store_target()`.
    pub fn with_live_runtimes(app: AppState, options: &LaunchOptions) -> Self {
        let mut shell = Self::new(app);
        shell.cli = options.clone();
        shell.pending_select_id = options.selected_capture.clone();
        shell.store = Some(StoreRuntime::new(options.store_target()));
        shell
    }

    /// True while a Pica mascot empty state may be visible on screen, so the
    /// periodic mascot timer runs only when needed.
    pub fn mascot_visible(&self) -> bool {
        if self.app.search_overlay.search_open {
            let q = self.app.search_overlay.search_query.trim();
            if q.is_empty()
                || (app::search_captures(&self.app, q).is_empty()
                    && app::search_tasks(&self.app, q).is_empty())
            {
                return true;
            }
        }
        match self.app.view {
            WorkspaceView::ForYou => self.app.captures.is_empty() && self.app.tasks.is_empty(),
            WorkspaceView::Library => {
                self.app.captures.is_empty() || app::library_filtered_captures(&self.app).is_empty()
            }
            WorkspaceView::Collections => self.app.collections.is_empty(),
            WorkspaceView::Trash => self.app.trashed_captures.is_empty(),
            WorkspaceView::Search => {
                let q = self.app.search_overlay.search_query.trim();
                q.is_empty()
                    || (app::search_captures(&self.app, q).is_empty()
                        && app::search_tasks(&self.app, q).is_empty())
            }
            WorkspaceView::Settings => {
                self.app.settings_tab == Some(SettingsTab::PeerSync)
                    && self.app.peer_sync.paired_devices.is_empty()
            }
        }
    }
}

/// Shell-level message: app-core transitions, per-frame spring ticks, and
/// mouse pointer events forwarded ONLY while the sidebar is undocked.
/// `PartialEq` only — `PointerMoved` carries an `f32`, which is not `Eq`.
#[derive(Debug, Clone, PartialEq)]
pub enum UiMessage {
    /// Forwarded app-core transition.
    App(AppMessage),
    /// A window frame arrived: advance every spring by the frame delta.
    Frame(Instant),
    /// The cursor moved to `x` inside the window while undocked; feeds
    /// [`sidebar_hover_transition`].
    PointerMoved(f32),
    /// The cursor left the window while undocked; hides a peeking drawer.
    PointerLeft,
    /// Essential Key press (the combo bound in `app.hotkey_bindings`): arms
    /// the hold timer and resolves into a tap or a promoted hold on release.
    EssentialKeyPressed,
    /// Essential Key release: tap (< threshold) opens the text capture bar,
    /// hold (>= threshold) finishes the hold recording.
    EssentialKeyReleased,
    /// A key lift with its normalised label (emitted for every releasable
    /// key by the subscription): the shell resolves it against the Essential
    /// Key binding and ignores every other label, so tap-vs-hold keeps
    /// working on whatever key Essential Key is rebound to.
    KeyReleaseLabel(String),
    /// The hold threshold elapsed for `seq`; a stale `seq` (the key was
    /// released or re-pressed meanwhile) is dropped.
    EssentialKeyHoldThreshold(u64),
    /// The window lost focus: aborts an armed press or an in-flight hold
    /// recording so a stray capture never dangles.
    WindowUnfocused,
    /// `Ctrl/Cmd+V`: dispatches `QuickCapturePasteClipboard` only while the
    /// Essential Quick Capture bar is open — dropped otherwise so normal
    /// text-input paste keeps working.
    ClipboardPasteHotkey,
    /// Completed background task that had no message to emit.
    Noop,
    /// A semantic trigger arrived from an external `--trigger` invocation
    /// over the single-instance IPC socket: focus the window and apply the
    /// mapped app transition ([`trigger_to_app_message`]).
    IpcTrigger(TriggerCommand),
    /// A per-window event from `iced::window::events()`: main-window focus
    /// tracking, close requests, and the clean `iced::exit()` path. Tagged
    /// with the originating [`iced::window::Id`] so a floating overlay
    /// losing focus never aborts a capture the MAIN window holds.
    WindowEvent(WindowId, WindowEventKind),
    /// Periodic tick advancing the 3-frame Pica mascot animation when
    /// `!reduced_motion && window_focused && mascot_visible()`.
    MascotTick,
    /// Mouse side-button navigation (`Back` / `Forward`) on a window.
    MouseNavigate {
        /// Originating window; overlay popups ignore navigation clicks.
        window: WindowId,
        /// `true` for Forward, `false` for Back.
        forward: bool,
    },
}

/// Hold duration (ms) after which an Essential Key press promotes from tap
/// to hold-recording voice capture.
pub const ESSENTIAL_HOLD_THRESHOLD_MS: u64 = 300;

/// True exactly while the shell must subscribe to `iced::event::listen()`
/// mouse events: the sidebar is NOT Docked. While Docked the layout is
/// static, so the shell subscribes to nothing mouse-related and pays zero
/// mouse-move overhead.
pub fn should_track_sidebar_hover(shell: &ShellState) -> bool {
    shell.app.sidebar_mode != SidebarMode::Docked
}

/// Focus-time clipboard auto-probing dispatches only on the MAIN window's
/// `Focused` window event while the persisted `clipboard_suggest_enabled`
/// toggle is on; the predicate reads the app state OUTSIDE the mapping
/// closure so the closure stays zero-sized, and the disabled case produces
/// no effects on focus.
pub fn should_probe_clipboard_on_focus(shell: &ShellState) -> bool {
    shell.app.clipboard_suggest_enabled
}

/// The 30-second task-reminder timer is subscribed ONLY while the persisted
/// `task_reminders_enabled` toggle is on (mobile ADR-0099 parity, ADR-0010):
/// a disabled toggle polls nothing. The predicate reads the app state
/// OUTSIDE the mapping closure so the closure stays zero-sized.
pub fn should_poll_task_reminders(shell: &ShellState) -> bool {
    shell.app.task_reminders_enabled
}

/// Width of the left-edge hot zone that reveals the undocked sidebar.
pub const SIDEBAR_HOVER_TRIGGER_X: f32 = 14.0;

/// Hysteresis band past the drawer's right edge: the peeking drawer only
/// slides away once the cursor crosses `SIDEBAR_WIDTH + MARGIN`, so moving
/// within the drawer never dismisses it.
pub const SIDEBAR_HOVER_DISMISS_MARGIN: f32 = 12.0;

/// Pure left-edge hover rule under test — no iced, no state mutation:
/// * `cursor_x <= SIDEBAR_HOVER_TRIGGER_X` reveals the sidebar as a
///   floating Overlay, but only while Hidden (undocked) AND no modal is
///   open — a Search/Quick Capture dialog keeps the drawer suppressed.
/// * `cursor_x > views::SIDEBAR_WIDTH + SIDEBAR_HOVER_DISMISS_MARGIN` (or
///   `f32::INFINITY` for CursorLeft) slides a peeking Overlay back to
///   Hidden.
/// * Every other cursor position — and every move while Docked — returns
///   `None`, so unrelated cursor moves cause zero state updates.
pub fn sidebar_hover_transition(state: &AppState, cursor_x: f32) -> Option<AppMessage> {
    if state.sidebar_mode == SidebarMode::Docked {
        return None;
    }
    if cursor_x <= SIDEBAR_HOVER_TRIGGER_X {
        if state.sidebar_mode == SidebarMode::Hidden
            && !state.search_overlay.search_open
            && !state.quick_capture_open
            && state.image_lightbox.is_none()
            && state.context_menu.is_none()
        {
            Some(AppMessage::OpenSidebarOverlay)
        } else {
            None
        }
    } else if cursor_x > views::SIDEBAR_WIDTH + SIDEBAR_HOVER_DISMISS_MARGIN {
        if state.sidebar_mode == SidebarMode::Overlay {
            Some(AppMessage::HideSidebar)
        } else {
            None
        }
    } else {
        None
    }
}

/// Dispatch the [`AppMessage`] produced by a pointer hover transition: the
/// spring targets are resynced only when the transition actually changed
/// app state, so `None` returns instantly with zero updates.
fn dispatch_hover(shell: &mut ShellState, target: Option<AppMessage>) -> Task<UiMessage> {
    let Some(message) = target else {
        return Task::none();
    };
    let (ui_task, effects) = update_app(&mut shell.app, message);
    shell.motion.sync_targets(&shell.app);
    batch_effects(
        shell.store.as_ref(),
        &shell.ai_runtime,
        ui_task.map(UiMessage::App),
        effects,
        false,
        false,
    )
}

/// Dispatches a single [`AppMessage`] through the same shell transition path
/// as hover dispatch (spring resync + effect batching): used by the Essential
/// Key gesture handlers so tap/hold/abort transitions animate and dispatch
/// media effects exactly like a keyboard-driven app message.
fn dispatch_app(shell: &mut ShellState, message: AppMessage) -> Task<UiMessage> {
    dispatch_hover(shell, Some(message))
}

/// Arm the Essential Key hold timer for THIS press; the release resolves
/// the gesture either way, and the threshold only promotes while the same
/// press is still held (`seq` guards stale timer replies).
fn essential_press(shell: &mut ShellState) -> Task<UiMessage> {
    shell.essential_key_down = true;
    shell.essential_promoted_to_hold = false;
    shell.essential_hold_seq += 1;
    let seq = shell.essential_hold_seq;
    // The sleep is created INSIDE the async block (deferred): calling
    // `tokio::time::sleep` eagerly would need a live reactor and panic
    // in headless unit tests — polled by Iced's tokio runtime in the
    // real shell.
    Task::perform(
        async move {
            tokio::time::sleep(Duration::from_millis(ESSENTIAL_HOLD_THRESHOLD_MS)).await;
            UiMessage::EssentialKeyHoldThreshold(seq)
        },
        |message| message,
    )
}

/// Resolve an Essential Key lift: tap (< threshold) opens the text capture
/// bar, hold (>= threshold) finishes the hold recording. A lift while no
/// gesture is armed is a plain keystroke — dropped untouched.
fn essential_release(shell: &mut ShellState) -> Task<UiMessage> {
    if !shell.essential_key_down {
        // Plain key typed into an input: no gesture was armed.
        return Task::none();
    }
    shell.essential_key_down = false;
    if shell.essential_promoted_to_hold {
        shell.essential_promoted_to_hold = false;
        dispatch_app(
            shell,
            AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceRelease),
        )
    } else if shell.app.quick_capture_open
        && shell.app.quick_capture.voice_mode == VoiceCaptureMode::Idle
    {
        // Tap toggle: a second tap closes an open Idle text bar.
        dispatch_app(shell, AppMessage::CloseOverlay)
    } else {
        dispatch_app(
            shell,
            AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
        )
    }
}

/// Resolve a Command/Alt hotkey candidate against `shell.app.hotkey_bindings`
/// (the binding table lives in app state, so this lives in the shell — the
/// subscription closure stays zero-sized): rebind capture intercepts every
/// candidate first, then the Essential Key gesture, the focus-gated paste,
/// the fixed dynamic `Ctrl+1..=N` sidebar navigation, and finally the four
/// remaining workspace shortcuts. Unbound combos touch nothing.
fn route_hotkey_candidate(shell: &mut ShellState, combo: &HotkeyCombo) -> Task<UiMessage> {
    if shell.app.hotkey_rebind.rebinding_global_hotkey.is_some() {
        // Global rebind capture outranks live dispatch: the captured combo
        // (Super combos included) commits through app-core validation, which
        // owns the conflict feedback copy.
        return dispatch_app(
            shell,
            AppMessage::Hotkey(HotkeyMessage::CommitGlobalHotkeyRebind {
                combo: combo.clone(),
            }),
        );
    }
    if shell.app.hotkey_rebind.rebinding_hotkey.is_some() {
        return dispatch_app(
            shell,
            AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: combo.clone(),
            }),
        );
    }
    if *combo == shell.app.hotkey_bindings.essential_key {
        return essential_press(shell);
    }
    if *combo == shell.app.hotkey_bindings.paste {
        return if shell.app.quick_capture_open {
            dispatch_app(
                shell,
                AppMessage::Capture(CaptureMessage::QuickCapturePasteClipboard),
            )
        } else {
            Task::none()
        };
    }
    if combo.command
        && !combo.alt
        && !combo.shift
        && let Some(view) = sidebar_nav_shortcut(&combo.key)
    {
        return dispatch_app(shell, AppMessage::SelectNav(view));
    }
    let target = if *combo == shell.app.hotkey_bindings.long_voice {
        AppMessage::Capture(CaptureMessage::ToggleLongVoice)
    } else if *combo == shell.app.hotkey_bindings.search {
        AppMessage::ToggleSearch
    } else if *combo == shell.app.hotkey_bindings.sidebar {
        AppMessage::ToggleSidebar
    } else if *combo == shell.app.hotkey_bindings.settings {
        AppMessage::SelectNav(WorkspaceView::Settings)
    } else {
        return Task::none();
    };
    dispatch_app(shell, target)
}

/// True while opening Settings must immediately probe hardware & preset
/// installs: the shell dispatches a follow-up `AiRefreshManagedStatus`
/// exactly when a `SelectNav(WorkspaceView::Settings)` lands while the live
/// managed-AI status snapshot is still unknown. Pure and testable.
pub fn should_probe_managed_status(message: &AppMessage, state: &AppState) -> bool {
    matches!(message, AppMessage::SelectNav(WorkspaceView::Settings))
        && state.managed_ai.managed_ai_status.is_none()
}

/// True exactly when the shell boots the Layer-4 global hotkey runtime
/// (ADR-0007): once when a `WorkspaceLoaded` settles (success or failure —
/// the built-in defaults are still a valid binding table to register).
pub fn should_start_global_hotkey_runtime(message: &AppMessage, started: bool) -> bool {
    matches!(message, AppMessage::WorkspaceLoaded(_)) && !started
}

/// True when a saved global rebind/Reset changed the binding table while the
/// native runtime is live — the shell re-registers the OS hotkeys in place
/// (executing "ApplyGlobalHotkeys"). Wayland-portal bindings are user-owned
/// (the Configure button opens the portal dialog) and Tier-3 snippets
/// regenerate live in Settings, so neither re-applies here; the Tier-3
/// `config.kdl` write stays behind the explicit opt-in Apply button.
pub fn should_reapply_global_hotkeys(
    before: &GlobalHotkeyBindings,
    state: &AppState,
    started: bool,
) -> bool {
    started
        && state.global_hotkey_status.backend == GlobalHotkeyBackend::Native
        && *before != state.global_hotkey_bindings
}

/// Pure outcome mapping for [`AppEffect::ApplyNiriGlobalHotkeys`]: decode
/// the persisted binding table, apply the managed Niri block through the
/// live runtime, and report it as [`AppMessage::NiriConfigApplied`] (the
/// feedback copy lives in app-core). A runtime that never started maps to
/// honest failure feedback instead of a silent no-op.
pub fn niri_apply_followup(encoded: &str) -> AppMessage {
    let bindings = GlobalHotkeyBindings::decode(encoded);
    match rebind_global_hotkeys(&bindings) {
        Some(Ok(RebindOutcome::Snippets { applied, .. })) => {
            AppMessage::Hotkey(HotkeyMessage::NiriConfigApplied {
                applied: applied.is_some(),
                detail: applied
                    .map(|outcome| format!("Niri global hotkey block applied ({outcome:?}).")),
            })
        }
        Some(Ok(_)) => AppMessage::Hotkey(HotkeyMessage::NiriConfigApplied {
            applied: false,
            detail: Some("this backend does not write the Niri config".to_owned()),
        }),
        Some(Err(err)) => AppMessage::Hotkey(HotkeyMessage::NiriConfigApplied {
            applied: false,
            detail: Some(err),
        }),
        None => AppMessage::Hotkey(HotkeyMessage::NiriConfigApplied {
            applied: false,
            detail: Some("global hotkey runtime is not running in this window".to_owned()),
        }),
    }
}

/// True exactly while the shell must subscribe to `iced::window::frames()`:
/// a spring is still converging OR a live pulse needs per-frame polling
/// (voice recording telemetry / AI-processing cue) AND reduced motion is
/// off. Settled, pulse-idle or reduced-motion shells subscribe to nothing
/// but the keyboard (0% idle CPU).
pub fn should_request_frames(shell: &ShellState) -> bool {
    (shell.motion.is_animating() || is_active_pulse(&shell.app)) && !shell.app.reduced_motion
}

/// Which compact floating popup a global trigger opens while the MAIN window
/// is unfocused. `Focus` raises the existing window and never opens one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    /// Quick Capture / Voice popup (`Essencia Quick Capture`).
    QuickCapture,
    /// Spotlight Search popup (`Essencia Search`).
    Search,
}

/// Pure trigger→overlay mapping so tests can pin the routing without a
/// runtime: Capture and Voice share the Quick Capture popup, Search opens
/// the Spotlight popup, Focus opens nothing.
pub fn overlay_kind_for_trigger(cmd: TriggerCommand) -> Option<OverlayKind> {
    match cmd {
        TriggerCommand::Capture | TriggerCommand::Voice => Some(OverlayKind::QuickCapture),
        TriggerCommand::Search => Some(OverlayKind::Search),
        TriggerCommand::Focus => None,
    }
}

/// Popup window widths/heights — multiples of 4 so the window rides the
/// 4px grid. Quick Capture/Voice gets 640x400 (image thumbnail + voice meter
/// fit comfortably without clipping), Spotlight Search gets 680x480.
pub const OVERLAY_QUICK_CAPTURE_WIDTH: f32 = 640.0;
pub const OVERLAY_QUICK_CAPTURE_HEIGHT: f32 = 400.0;
pub const OVERLAY_SEARCH_WIDTH: f32 = 680.0;
pub const OVERLAY_SEARCH_HEIGHT: f32 = 480.0;

/// Compact popup size per [`OverlayKind`].
pub fn overlay_size_for(kind: OverlayKind) -> Size {
    match kind {
        OverlayKind::QuickCapture => {
            Size::new(OVERLAY_QUICK_CAPTURE_WIDTH, OVERLAY_QUICK_CAPTURE_HEIGHT)
        }
        OverlayKind::Search => Size::new(OVERLAY_SEARCH_WIDTH, OVERLAY_SEARCH_HEIGHT),
    }
}

/// Settings for the floating popup: centered on the user's current monitor,
/// always on top, borderless, fixed size, and owned by the shell lifecycle —
/// a close request must never auto-exit the daemon (the overlay is closed
/// through `UiMessage::WindowEvent` instead).
pub fn overlay_window_settings(kind: OverlayKind) -> WindowSettings {
    WindowSettings {
        size: overlay_size_for(kind),
        position: window::Position::Centered,
        level: window::Level::AlwaysOnTop,
        decorations: false,
        resizable: false,
        exit_on_close_request: false,
        ..WindowSettings::default()
    }
}

/// The main application window: standard decorations and size, but
/// `exit_on_close_request = false` because the daemon owns termination —
/// closing the main window routes through [`UiMessage::WindowEvent`] and
/// exits via `iced::exit()`.
pub fn main_window_settings() -> WindowSettings {
    WindowSettings {
        min_size: Some(Size::new(760.0, 520.0)),
        exit_on_close_request: false,
        ..WindowSettings::default()
    }
}

/// True once both modal dialogs are closed: the floating popup's reason to
/// exist is gone, so the shell closes the overlay window itself.
pub fn overlay_should_close(app: &AppState) -> bool {
    !app.quick_capture_open && !app.search_overlay.search_open
}

/// Per-window daemon title: the main window keeps [`APP_TITLE`], the
/// floating popup shows which standalone modal it renders. The two popup
/// titles are exactly what the Niri floating window-rule matches
/// (`^Essencia (Quick Capture|Search)$`).
pub fn window_title(shell: &ShellState, window: WindowId) -> String {
    if shell.overlay_window == Some(window) {
        if shell.app.search_overlay.search_open {
            "Essencia Search".to_owned()
        } else {
            "Essencia Quick Capture".to_owned()
        }
    } else {
        APP_TITLE.to_owned()
    }
}

/// Runs the Iced application with default launch options (Light theme,
/// For-you view). Kept for compatibility with the Phase 1 entry point.
pub fn run() -> iced::Result {
    run_with_options(LaunchOptions::default())
}

/// Root view mapped into shell messages, per window: the floating popup
/// renders ONLY the standalone modal card (zero dim backdrop, no duplicate
/// in-app modal), while the main window renders the full root with its
/// modal overlay suppressed whenever the popup is open. The `fn` item
/// (rather than a closure) keeps the output lifetime general over every
/// `&ShellState` borrow, which the daemon's `ViewFn` requires.
fn root_mapped(shell: &ShellState, window: WindowId) -> Element<'_, UiMessage> {
    let mascot_frame = if shell.app.reduced_motion {
        0
    } else {
        shell.mascot_frame
    };
    if shell.overlay_window == Some(window) {
        return views::overlay_window_view_with_mascot(&shell.app, &shell.motion, mascot_frame)
            .map(UiMessage::App);
    }
    views::root_main_window_with_mascot(
        &shell.app,
        &shell.motion,
        shell.overlay_window.is_some(),
        mascot_frame,
    )
    .map(UiMessage::App)
}

/// Runs the Iced 0.14 multi-window [`iced::daemon`]: no window exists until
/// the boot task opens the main one, so a global trigger arriving while the
/// user works in another app can open a compact floating popup WITHOUT
/// stealing focus. The bundled OFL fonts are registered, the token-derived
/// theme is wired to state, keyboard shortcuts (`Esc`, `Ctrl/Cmd+K`,
/// `Ctrl/Cmd+N`, `Ctrl/Cmd+B`) drive overlays and the sidebar layout, spring
/// frames are subscribed only while [`should_request_frames`] holds, and
/// Geist stays the default family. Closing the main window exits the daemon
/// via `iced::exit()`; closing the overlay only clears overlay state.
pub fn run_with_options(options: LaunchOptions) -> iced::Result {
    let mut app = iced::daemon(
        move || {
            let mut shell = ShellState::with_live_runtimes(options.boot(), &options);
            let (main_id, open_main) = window::open(main_window_settings());
            shell.main_window = Some(main_id);
            let mut boot_tasks = vec![
                open_main.map(|_| UiMessage::Noop),
                options.boot_task().map(UiMessage::App),
            ];
            if let Some(store) = shell.store.clone() {
                boot_tasks.push(Task::perform(store.boot_load(), UiMessage::App));
            }
            if let Some(cmd) = options.trigger {
                // No running instance handled `--trigger`, so this fresh
                // daemon runs it on startup through the same IPC path.
                boot_tasks.push(Task::perform(
                    std::future::ready(cmd),
                    UiMessage::IpcTrigger,
                ));
            }
            (shell, Task::batch(boot_tasks))
        },
        update_shell,
        root_mapped,
    )
    .subscription(subscription)
    .theme(|shell: &ShellState, _window: WindowId| theme::theme_for(shell.app.theme))
    .title(window_title);

    for font_bytes in theme::fonts::ALL_FONTS {
        app = app.font(*font_bytes);
    }

    app.default_font(theme::fonts::UI_FONT).run()
}

/// Global keyboard shortcuts, conditional spring/pulse frames, and
/// conditional mouse tracking: `Esc` closes active overlays (including on the
/// first press while a modal `text_input` is focused), `Ctrl/Cmd+K` toggles
/// Search, `Ctrl/Cmd+N` is the Essential Key (tap = text capture, hold =
/// hold-recording voice capture), `Ctrl/Cmd+Shift+R` toggles long voice,
/// `Ctrl/Cmd+V` pastes the clipboard into the Essencia bar,
/// `Ctrl/Cmd+B` flips the sidebar Dock/Undock state, `Ctrl/Cmd+1/2/3`
/// navigate For you/Library/Collections, and `Ctrl/Cmd+,` opens Settings.
/// While Search is open, `↑`/`↓`/`Enter` drive the result cursor
/// ([`search_nav_message`]); while it is closed those keys flow through
/// untouched. `Tab`/`Shift+Tab` map to the Quick Capture field cycle
/// ([`quick_capture_tab_message`]) — in [`update`] the cycle owns them only
/// while Quick Capture is open, and everywhere else they fall back to
/// [`focus_cycle_task`] (`focus_next`/`focus_previous`), so keyboard-only
/// focus traversal works in the main views without ever being hijacked.
/// `iced::window::frames()` is batched in ONLY while [`should_request_frames`]
/// holds (springs animating, voice telemetry live, or an AI-processing pulse),
/// and `iced::event::listen()` mouse CursorMoved/CursorLeft events are
/// batched in ONLY while [`should_track_sidebar_hover`] holds, so a settled
/// Docked shell draws no frame stream and no mouse stream at all.
///
/// Slice 3 additionally keeps ONE always-on `iced::event::listen_with` stream
/// of idle mouse CursorMoved events mapped to [`AppMessage::CursorMoved`]:
/// the right-click context menu anchors on the last cursor position
/// (`mouse_area` right-presses carry no coordinates), so the shell must know
/// where the pointer is even while Docked. Captured (widget-consumed) events
/// are dropped so the sidebar-hover stream never double-maps a move.
fn subscription(shell: &ShellState) -> iced::Subscription<UiMessage> {
    let keyboard = iced::event::listen_with(keyboard_event_to_message);
    let mut subscriptions = vec![keyboard];
    subscriptions.push(iced::event::listen_with(|event, status, window| {
        pointer_event_message(event, status, window)
    }));
    if should_track_sidebar_hover(shell) {
        subscriptions.push(iced::event::listen().filter_map(|event| match event {
            iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                Some(UiMessage::PointerMoved(position.x))
            }
            iced::Event::Mouse(iced::mouse::Event::CursorLeft) => Some(UiMessage::PointerLeft),
            _ => None,
        }));
    }
    if should_request_frames(shell) {
        subscriptions.push(iced::window::frames().map(UiMessage::Frame));
    }
    if !shell.app.reduced_motion && shell.window_focused && shell.mascot_visible() {
        subscriptions.push(
            iced::time::every(Duration::from_millis(motion::MASCOT_FRAME_MS))
                .map(|_| UiMessage::MascotTick),
        );
    }
    // Task due reminders (ADR-0010): one `TaskReminderTick` every
    // `TASK_REMINDER_TICK_SECONDS` while the opt-in toggle is on — a
    // disabled toggle subscribes to nothing and polls zero.
    if should_poll_task_reminders(shell) {
        subscriptions.push(
            iced::time::every(Duration::from_secs(crate::app::TASK_REMINDER_TICK_SECONDS))
                .map(|_| UiMessage::App(AppMessage::TaskReminderTick)),
        );
    }
    // Per-window events (Iced 0.14 multi-window `iced::daemon`): MAIN-window
    // focus tracking + the focus-time clipboard auto-probe (gated on the
    // persisted toggle inside `update_shell`), overlay close-request/close
    // handling, and the clean `iced::exit()` path when the main window
    // closes. The mapping closure is ZST (variant construction only).
    subscriptions.push(iced::window::events().map(|(id, event)| UiMessage::WindowEvent(id, event)));
    subscriptions.push(
        iced::Subscription::run_with(shell.ipc_socket_path.clone(), ipc_trigger_stream)
            .map(UiMessage::IpcTrigger),
    );
    // OS global hotkeys (ADR-0007): runtime presses arrive on the same
    // `TriggerCommand` channel as socket IPC triggers, so they reuse the
    // `IpcTrigger` routing. The stream is process-global (one native hotkey
    // bridge per process), so an extra window's stream simply parks until a
    // runtime exists in this process.
    subscriptions.push(iced::Subscription::run(hotkey_trigger_stream).map(UiMessage::IpcTrigger));
    iced::Subscription::batch(subscriptions)
}

/// Streams IPC triggers from the single-instance Unix socket. The listener
/// binds lazily inside the stream (first poll), so `update_shell` never does
/// IO synchronously; if binding fails — e.g. a second `--new-instance`
/// window that cannot claim the socket — the stream logs a warning and ends,
/// leaving the primary instance as the sole trigger receiver. Stable
/// `ipc_socket_path` data keeps iced's subscription dedupe from ever
/// restarting the stream (and re-binding the live listener).
#[expect(
    clippy::ptr_arg,
    reason = "iced::Subscription::run_with requires fn(&PathBuf) matching the owned PathBuf key"
)]
fn ipc_trigger_stream(
    path: &std::path::PathBuf,
) -> impl iced::futures::Stream<Item = TriggerCommand> + use<> {
    let path = path.clone();
    iced::futures::stream::unfold::<Option<IpcServer>, _, _, _>(None, move |state| {
        let path = path.clone();
        async move {
            let server = match state {
                Some(server) => server,
                None => match IpcServer::bind(&path).await {
                    Ok(server) => server,
                    Err(err) => {
                        tracing::warn!(%err, "IPC single-instance listener unavailable");
                        return None;
                    }
                },
            };
            server
                .accept_next_trigger()
                .await
                .map(|cmd| (cmd, Some(server)))
        }
    })
}

/// Streams OS global hotkey presses from the Layer-4 runtime (ADR-0007).
/// The receiver slot is filled asynchronously by the boot task, so this
/// stream parks on [`next_hotkey_trigger`] until a runtime exists — it never
/// registers native hotkeys inside the subscription itself. Zero-capture
/// builder, satisfying Iced 0.14's non-capturing closure rule.
fn hotkey_trigger_stream() -> impl iced::futures::Stream<Item = TriggerCommand> + use<> {
    iced::futures::stream::unfold((), |()| async move {
        next_hotkey_trigger().await.map(|cmd| (cmd, ()))
    })
}

/// Streams UI messages for idle pointer events: `CursorMoved` becomes
/// [`AppMessage::CursorMoved`] so a later right-press can anchor the context
/// menu at the pointer, and mouse `Back`/`Forward` side buttons become
/// [`UiMessage::MouseNavigate`]. Events a widget already captured are ignored.
fn pointer_event_message(
    event: iced::Event,
    status: iced::event::Status,
    window: WindowId,
) -> Option<UiMessage> {
    if status != iced::event::Status::Ignored {
        return None;
    }
    match event {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            Some(UiMessage::App(AppMessage::CursorMoved {
                x: position.x,
                y: position.y,
            }))
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Back)) => {
            Some(UiMessage::MouseNavigate {
                window,
                forward: false,
            })
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Forward)) => {
            Some(UiMessage::MouseNavigate {
                window,
                forward: true,
            })
        }
        _ => None,
    }
}

/// Bridges UI messages into the pure app-core transition and dispatches the
/// matching tasks: the Spotlight input focus whenever Search opens (sidebar
/// button, `Ctrl+K`) or the query is cleared to empty while open, the Quick
/// Capture field focus whenever the drawer opens (`Ctrl+N`, sidebar button,
/// `--overlay quick-capture`) or `Tab`/`Shift+Tab` cycles it, and a
/// [`iced::widget::operation::snap_to`] on the Spotlight results scrollable
/// whenever the highlighted row moves or resets, so the viewport always
/// follows the cursor. Ordinary typing never refocuses.
///
/// The Search result cursor and the Quick Capture `Tab` cycle are gated here:
/// while the matching overlay is closed the mapped messages are dropped (or,
/// for `Tab`/`Shift+Tab`, fall back to [`focus_cycle_task`]) before touching
/// app state — the focused widget still receives its own key event normally,
/// so nothing is ever swallowed.
#[cfg(test)]
pub(crate) fn update(state: &mut AppState, message: AppMessage) -> Task<AppMessage> {
    update_app(state, message).0
}

/// Pure lookup of the Share-copy body the shell must write to the clipboard
/// for [`AppMessage::CopyCaptureAs`] / [`AppMessage::CopyCollectionAs`]. The
/// core transition formats and records the same text (and closes the menu);
/// the clipboard write itself is a shell-only side effect via
/// `iced::clipboard::write`. Unknown targets yield `None`, mirroring the core
/// no-op, so a stale menu never writes garbage.
fn share_clipboard_text(state: &AppState, message: &AppMessage) -> Option<String> {
    match message {
        AppMessage::Capture(CaptureMessage::CopyCaptureAs { capture_id, format }) => state
            .captures
            .iter()
            .chain(state.trashed_captures.iter())
            .find(|capture| capture.id == *capture_id)
            .map(|capture| app::format_capture_share_text(capture, *format)),
        AppMessage::Capture(CaptureMessage::CopyCollectionAs {
            collection_id,
            format,
        }) => {
            let collection = state
                .collections
                .iter()
                .find(|collection| collection.id == *collection_id)?;
            let members: Vec<app::Capture> = app::captures_in_collection(state, collection_id)
                .into_iter()
                .cloned()
                .collect();
            Some(app::format_collection_share_text(
                collection, &members, *format,
            ))
        }
        _ => None,
    }
}

/// Deferred expiry for one info toast, armed whenever a *new* info toast
/// appears through [`update_app`]. The sleep is created inside the async
/// block (deferred), mirroring the Essential Key hold timer, so building
/// the task in headless unit tests never needs a live reactor.
fn toast_expire_task(id: u64) -> Task<AppMessage> {
    const {
        assert!(motion::TOAST_AUTO_HIDE_MS == crate::app::INFO_TOAST_TTL_MS);
    }
    Task::perform(
        async move {
            tokio::time::sleep(Duration::from_millis(motion::TOAST_AUTO_HIDE_MS)).await;
            AppMessage::ToastExpire(id)
        },
        |message| message,
    )
}

/// Best-effort cross-platform OS notification for one fired task reminder
/// (ADR-0010): dispatched via [`crate::app::ipc_runtime::send_os_notification`]
/// with every failure ignored — the in-app info toast raised by the core
/// transition is the authoritative announcement. Compiled out under
/// `cfg(test)` so unit tests never spawn a real notification.
fn os_notify_task_due(title: &str, due_label: &str) {
    #[cfg(not(test))]
    {
        crate::app::ipc_runtime::send_os_notification(
            "Essencia task reminder",
            &format!("{title} · due {due_label}"),
        );
    }
    #[cfg(test)]
    {
        let _ = (title, due_label);
    }
}

fn update_app(state: &mut AppState, message: AppMessage) -> (Task<AppMessage>, Vec<AppEffect>) {
    // Copy-to-clipboard is executed by the shell (the core transition is a
    // deliberate no-op): iced text is not mouse-selectable, so this is the
    // only way users can lift error strings out of banners. The write is
    // confirmed with the global info toast (which expires on its own).
    if let AppMessage::CopyToClipboard(text) = message {
        crate::app::show_info_toast(state, "Copied to clipboard.".to_owned());
        let id = state.toast.as_ref().map_or(0, |toast| toast.id);
        return (
            Task::batch(vec![iced::clipboard::write(text), toast_expire_task(id)]),
            Vec::new(),
        );
    }
    // Slice 3: the Share submenu's Copy as Plaintext / Markdown is formatted
    // by the pure core and written here — capture BEFORE the core transition
    // mutates state (the copy messages close the menu but leave lists intact).
    let share_copy = share_clipboard_text(state, &message);
    // Peer-sync pairing-code copy (Phase B4a): the pure core records the
    // copied feedback; the shell performs the clipboard write here.
    let peer_copy = if matches!(
        message,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncCopyCodeRequested)
    ) && !state.peer_sync.pairing_code.is_empty()
    {
        Some(state.peer_sync.pairing_code.clone())
    } else {
        None
    };
    // LAN firewall Copy command fallback: capture the exact previewed
    // command before the core transition records the copied feedback.
    let firewall_copy = if matches!(
        message,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncCopyLanFirewallCommandRequested)
    ) {
        state
            .peer_sync
            .lan_firewall
            .command_preview
            .clone()
            .filter(|preview| !preview.trim().is_empty())
    } else {
        None
    };
    if !state.search_overlay.search_open
        && matches!(
            message,
            AppMessage::SearchMoveSelection(_) | AppMessage::SearchActivateSelected
        )
    {
        return (Task::none(), Vec::new());
    }
    if let Some(reverse) = focus_cycle_fallback(state.quick_capture_open, &message) {
        // Quick Capture CLOSED: the `Tab`/`Shift+Tab` keystroke falls back to
        // Iced's native focus traversal instead of being dropped, giving the
        // main views keyboard-only focus cycling (Phase 7). App state is
        // untouched — only the focus operation is dispatched.
        return (focus_cycle_task(reverse), Vec::new());
    }
    let open_before = state.search_overlay.search_open;
    let capture_before = state.quick_capture_open;
    let query_before = state.search_overlay.search_query.clone();
    let index_before = state.search_overlay.search_selected_index;
    // Global toast: remember the showing toast id so a transition that
    // raises a fresh info toast arms exactly one deferred expiry for it
    // (pinned error toasts never expire; a replaced toast's stale expiry
    // is dropped by the core id match).
    let toast_before = state.toast.as_ref().map(|toast| toast.id);
    let query_changed = matches!(message, AppMessage::SearchQueryChanged(_));
    let field_cycled = matches!(
        message,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { .. })
    );
    let effects = crate::app::update_with_effects(state, message);

    let mut tasks: Vec<Task<AppMessage>> = Vec::new();
    if let Some(toast) = &state.toast
        && !toast.is_pinned()
        && Some(toast.id) != toast_before
    {
        tasks.push(toast_expire_task(toast.id));
    }
    if let Some(text) = share_copy {
        tasks.push(iced::clipboard::write(text));
    }
    if let Some(text) = peer_copy {
        tasks.push(iced::clipboard::write(text));
    }
    if let Some(text) = firewall_copy {
        tasks.push(iced::clipboard::write(text));
    }
    if let Some(target) = focus_target(open_before, capture_before, &query_before, state) {
        tasks.push(focus_task_for(target));
    }
    if field_cycled && state.quick_capture_open {
        tasks.push(quick_capture_field_focus_task(state.quick_capture_field));
    }
    if search_scroll_follow_needed(index_before, query_changed, state) {
        let query = state.search_overlay.search_query.trim();
        let total =
            app::search_captures(state, query).len() + app::search_tasks(state, query).len();
        tasks.push(search_scroll_snap_task(search_scroll_ratio(
            state.search_overlay.search_selected_index,
            total,
        )));
    }
    (Task::batch(tasks), effects)
}

#[allow(
    clippy::too_many_arguments,
    reason = "runtime handles plus two edge-triggered await arms; grouping would obscure the dispatch"
)]
fn batch_effects(
    store: Option<&StoreRuntime>,
    ai: &AiRuntime,
    ui_task: Task<UiMessage>,
    effects: Vec<AppEffect>,
    start_lan_listen: bool,
    start_auto_sync: bool,
) -> Task<UiMessage> {
    let mut tasks = vec![ui_task];
    if let Some(runtime) = store {
        if start_lan_listen {
            // Foreground LAN listener (re)armed: await its next lane
            // event and deliver it back into the pure app core.
            let rt = runtime.clone();
            tasks.push(Task::perform(rt.await_lan_listen(), |opt| {
                opt.map_or(UiMessage::Noop, UiMessage::App)
            }));
        }
        if start_auto_sync {
            // Debounced silent auto-sync finishes (after local writes):
            // await the next one and deliver it into the pure core.
            let rt = runtime.clone();
            tasks.push(Task::perform(rt.await_auto_sync_event(), |opt| {
                opt.map_or(UiMessage::Noop, UiMessage::App)
            }));
        }
        // Chain local SQLite effects sequentially so dependent writes from one
        // transition (e.g. `StoreSaveCapture` followed by `StoreSaveTask` with a
        // `capture_id` FK) always commit in emission order instead of racing.
        let mut store_chain = Task::none();
        for effect in effects.iter().filter(|effect| effect.is_store()) {
            let rt = runtime.clone();
            let next = Task::perform(rt.execute(effect.clone()), |opt| {
                opt.map_or(UiMessage::Noop, UiMessage::App)
            });
            store_chain = store_chain.chain(next);
        }
        tasks.push(store_chain);
    }
    // Media effects (screen capture, clipboard paste, voice start/stop) and
    // Local AI effects (pipeline + health probe) run through the opaque
    // AiRuntime; independent captures may race freely, so they batch instead
    // of chaining.
    for effect in effects.iter().filter(|effect| effect.is_media()) {
        let rt = ai.clone();
        tasks.push(Task::perform(rt.execute_media(effect.clone()), |opt| {
            opt.map_or(UiMessage::Noop, UiMessage::App)
        }));
    }
    for effect in effects.iter().filter(|effect| effect.is_ai()) {
        let rt = ai.clone();
        tasks.push(Task::perform(rt.execute_ai(effect.clone()), |opt| {
            opt.map_or(UiMessage::Noop, UiMessage::App)
        }));
    }
    // Task due reminders (ADR-0010): each fired reminder also sends a
    // best-effort OS notification directly here — no runtime owns Notify
    // effects, and the helper is a compile-time no-op under `cfg(test)`.
    for effect in effects.iter().filter(|effect| effect.is_notify()) {
        if let AppEffect::NotifyTaskDue { title, due_label } = effect {
            os_notify_task_due(title, due_label);
        }
    }
    Task::batch(tasks)
}

/// Abort an armed Essential Key press / in-flight hold recording so a stray
/// capture never dangles when the window actually HOLDING the capture loses
/// focus (the main window, or the floating popup while one is open).
fn abort_capture_hold(shell: &mut ShellState) -> Task<UiMessage> {
    if shell.essential_key_down
        || shell.app.quick_capture.voice_mode == VoiceCaptureMode::HoldRecording
    {
        shell.essential_key_down = false;
        shell.essential_promoted_to_hold = false;
        dispatch_app(
            shell,
            AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceRelease),
        )
    } else {
        Task::none()
    }
}

/// Shell transition: [`UiMessage::App`] forwards through [`update_app`] and then
/// syncs every spring target from the evolved app state (interruptible —
/// running springs redirect without losing momentum), [`UiMessage::Frame`]
/// advances the solver by the frame delta and touches no app state, and
/// [`UiMessage::PointerMoved`] / [`UiMessage::PointerLeft`] feed the pure
/// [`sidebar_hover_transition`] — leaving app state untouched (`None`) unless
/// the left-edge hover rule actually fires. Reduced motion snaps instead of
/// animating inside [`MotionState`].
pub fn update_shell(shell: &mut ShellState, message: UiMessage) -> Task<UiMessage> {
    match message {
        UiMessage::Noop => Task::none(),
        UiMessage::MascotTick => {
            if !shell.app.reduced_motion && shell.window_focused && shell.mascot_visible() {
                shell.mascot_frame = (shell.mascot_frame + 1) % 3;
            } else {
                shell.mascot_frame = 0;
            }
            Task::none()
        }
        UiMessage::IpcTrigger(cmd) => {
            // A global desktop hotkey fired from an external `--trigger`
            // process. While the MAIN window is unfocused the user works in
            // another app/workspace, and Wayland compositors never honor
            // `gain_focus` from a background window — so instead open (or
            // reuse/resize) the compact floating popup and render the modal
            // there. Only the focused main window raises itself.
            if let Some(kind) = overlay_kind_for_trigger(cmd)
                && !shell.main_window_focused
            {
                let mut tasks: Vec<Task<UiMessage>> = Vec::new();
                match shell.overlay_window {
                    Some(existing) => {
                        tasks.push(window::resize::<UiMessage>(
                            existing,
                            overlay_size_for(kind),
                        ));
                        tasks.push(window::gain_focus::<UiMessage>(existing));
                    }
                    None => {
                        let (id, open) = window::open(overlay_window_settings(kind));
                        shell.overlay_window = Some(id);
                        tasks.push(open.map(|_| UiMessage::Noop));
                    }
                }
                if let Some(message) = trigger_to_app_message(cmd, &shell.app) {
                    tasks.push(dispatch_app(shell, message));
                }
                return Task::batch(tasks);
            }
            // Focused main window (or a `Focus` trigger): raise/focus the
            // existing window and dispatch the mapped core transition.
            let focus = window::oldest().and_then(window::gain_focus::<UiMessage>);
            match trigger_to_app_message(cmd, &shell.app) {
                Some(message) => Task::batch(vec![focus, dispatch_app(shell, message)]),
                None => focus,
            }
        }
        UiMessage::Frame(now) => {
            shell.motion.tick(now);
            // Poll the live voice recorder while a capture is recording so
            // the waveform telemetry (RMS + elapsed) stays fresh per frame.
            if shell.app.quick_capture.voice_mode != VoiceCaptureMode::Idle
                && let Some((rms, elapsed_ms)) = shell.ai_runtime.live_voice_telemetry()
            {
                shell.app.quick_capture.voice_rms = rms;
                shell.app.quick_capture.voice_elapsed_ms = elapsed_ms;
            }
            // Poll the live managed-model download while one is active so the
            // Essential Yellow progress bar animates smoothly every frame
            // (`live_download_progress` is `None` while the supervisor lock
            // is momentarily held, so a miss keeps the last known value).
            if shell.app.managed_ai.ai_download_active.is_some()
                && let Some((label, fraction)) = shell.ai_runtime.live_download_progress()
            {
                shell.app.managed_ai.ai_download_active = Some((label, fraction));
            }
            // Poll the inline voice memo player while playback is active so
            // the Detail Inspector scrub bar and MM:SS time advance every
            // frame; EOF auto-pause in the engine flows back through
            // telemetry, dropping the pulse and the frame stream to idle.
            if shell.app.audio_playback.is_playing()
                && let Some(telemetry) = shell.ai_runtime.live_audio_telemetry()
            {
                shell.app.audio_playback.playing = telemetry.playing;
                shell.app.audio_playback.position_ms = telemetry.position_ms;
                if telemetry.duration_ms > 0 {
                    shell.app.audio_playback.duration_ms = telemetry.duration_ms;
                }
            }
            Task::none()
        }
        UiMessage::PointerMoved(x) => {
            let target = sidebar_hover_transition(&shell.app, x);
            dispatch_hover(shell, target)
        }
        UiMessage::PointerLeft => {
            let target = sidebar_hover_transition(&shell.app, f32::INFINITY);
            dispatch_hover(shell, target)
        }
        UiMessage::MouseNavigate { window, forward } => {
            if shell.overlay_window == Some(window) {
                return Task::none();
            }
            let message = if forward {
                AppMessage::NavigateForward
            } else {
                AppMessage::NavigateBack
            };
            dispatch_app(shell, message)
        }
        UiMessage::EssentialKeyPressed => essential_press(shell),
        UiMessage::EssentialKeyHoldThreshold(seq) => {
            if shell.essential_key_down
                && seq == shell.essential_hold_seq
                && !shell.essential_promoted_to_hold
            {
                shell.essential_promoted_to_hold = true;
                dispatch_app(
                    shell,
                    AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceStart),
                )
            } else {
                Task::none()
            }
        }
        UiMessage::EssentialKeyReleased => essential_release(shell),
        UiMessage::WindowUnfocused => abort_capture_hold(shell),
        UiMessage::WindowEvent(id, event) => match event {
            WindowEventKind::Focused => {
                if shell.main_window == Some(id) {
                    shell.main_window_focused = true;
                    shell.window_focused = true;
                    // The focus-time clipboard auto-probe fires only when the
                    // MAIN window gains focus (never the floating popup), and
                    // stays gated by the persisted toggle.
                    if should_probe_clipboard_on_focus(shell) {
                        dispatch_app(
                            shell,
                            AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
                        )
                    } else {
                        Task::none()
                    }
                } else {
                    Task::none()
                }
            }
            WindowEventKind::Unfocused => {
                if shell.main_window == Some(id) {
                    shell.main_window_focused = false;
                    shell.window_focused = false;
                }
                // The Essential Key hold aborts only when the window HOLDING
                // the capture (the popup while one is open, else the main
                // window) is the one that lost focus.
                let capture_window = shell.overlay_window.or(shell.main_window);
                if Some(id) == capture_window {
                    abort_capture_hold(shell)
                } else {
                    Task::none()
                }
            }
            WindowEventKind::CloseRequested => {
                // Neither window auto-exits (`exit_on_close_request` is
                // false): the CloseRequested→Closed round trip routes through
                // the arm below, where MAIN closes exit the daemon and popup
                // closes only clear overlay state.
                if shell.main_window == Some(id) || shell.overlay_window == Some(id) {
                    window::close::<UiMessage>(id)
                } else {
                    Task::none()
                }
            }
            WindowEventKind::Closed => {
                if shell.main_window == Some(id) {
                    iced::exit::<UiMessage>()
                } else if shell.overlay_window == Some(id) {
                    shell.overlay_window = None;
                    Task::none()
                } else {
                    Task::none()
                }
            }
            _ => Task::none(),
        },
        UiMessage::ClipboardPasteHotkey => {
            if shell.app.quick_capture_open {
                dispatch_app(
                    shell,
                    AppMessage::Capture(CaptureMessage::QuickCapturePasteClipboard),
                )
            } else {
                Task::none()
            }
        }
        UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate { combo })) => {
            route_hotkey_candidate(shell, &combo)
        }
        UiMessage::KeyReleaseLabel(label) => {
            // Tap-vs-hold on whatever key Essential Key is bound to: only a
            // lift of the bound key while a gesture is armed resolves.
            if shell.essential_key_down && label == shell.app.hotkey_bindings.essential_key.key {
                essential_release(shell)
            } else {
                Task::none()
            }
        }
        UiMessage::App(message) => {
            // Edge-triggered: a LAN listener that
            // just started gets its await task, and every lane event the
            // await delivers (pair prompt, accepted-peer notice, expiry
            // clear, session finish) re-arms it so the next event (e.g.
            // the follow-up sync after Accept) is never missed. After a
            // finished session the re-armed await resolves to `None`.
            let start_lan_listen = matches!(
                message,
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true)))
                    | AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestReceived(_))
                    | AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestAccepted(_))
                    | AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestCleared(_))
                    | AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenSessionFinished(_))
            );
            let workspace_loaded_ok = matches!(message, AppMessage::WorkspaceLoaded(Ok(_)));
            // Silent auto-sync await arms at boot (first workspace load)
            // and re-arms on every finished debounced sync.
            let start_auto_sync = workspace_loaded_ok
                || matches!(
                    message,
                    AppMessage::PeerSync(PeerSyncMessage::PeerSyncAutoSyncFinished(_))
                );
            // Captured BEFORE the message moves into the core update: opening
            // Settings with an unknown managed status probes hardware & preset
            // installs immediately instead of waiting for a manual Refresh.
            let probe_managed_status = should_probe_managed_status(&message, &shell.app);
            // Also captured BEFORE the core transition so a saved global
            // rebind/Reset can be diffed against the previous binding table,
            // and the Layer-4 runtime boot is decided once (Slice 3, ADR-0007).
            let hotkey_bindings_before = shell.app.global_hotkey_bindings.clone();
            let start_hotkey_runtime =
                should_start_global_hotkey_runtime(&message, shell.global_hotkey_runtime_started);
            // Captured BEFORE the core transition moves `message`: activating
            // a Spotlight hit hands keyboard focus back to the main window
            // once the floating popup closes.
            let search_hit_activated = matches!(message, AppMessage::OpenSearchResult(_));
            let view_before = shell.app.view;
            let (ui_task, effects) = update_app(&mut shell.app, message);
            if shell.app.view != view_before || shell.app.reduced_motion {
                shell.mascot_frame = 0;
            }
            let mut deferred_tasks: Vec<Task<UiMessage>> = Vec::new();
            if workspace_loaded_ok {
                // Session-only CLI overrides beat the persisted preferences
                // loaded from the store, without touching what is saved.
                if shell.cli.dark {
                    shell.app.theme = ThemeMode::dark_tier(shell.app.extra_dark_preferred);
                }
                if shell.cli.no_motion {
                    shell.app.reduced_motion = true;
                    shell.mascot_frame = 0;
                }
                if let Some(tab) = shell.cli.settings_tab {
                    shell.app.view = WorkspaceView::Settings;
                    shell.app.settings_tab = Some(tab);
                    if tab == SettingsTab::LocalAi
                        && shell.app.managed_ai.managed_ai_status.is_none()
                    {
                        deferred_tasks.push(dispatch_app(
                            shell,
                            AppMessage::Ai(AiMessage::AiRefreshManagedStatus),
                        ));
                    }
                }
                if let Some(id) = shell.pending_select_id.take()
                    && shell
                        .app
                        .captures
                        .iter()
                        .chain(shell.app.trashed_captures.iter())
                        .any(|c| c.id == id)
                {
                    deferred_tasks.push(dispatch_app(
                        shell,
                        AppMessage::Capture(CaptureMessage::SelectCapture(id)),
                    ));
                }
            }
            // Resync after any override; reduced motion snaps so the boot
            // load never plays an intro animation.
            shell.motion.sync_targets(&shell.app);
            // Layer-2 execution of Hotkey-family effects (Slice 3, ADR-0007):
            // the portal dialog runs against the live runtime, and the Niri
            // Apply maps its outcome back into app-core feedback.
            let mut tasks: Vec<Task<UiMessage>> = deferred_tasks;
            // Overlay lifecycle: once BOTH modal dialogs are closed (Esc,
            // Close, Submit, voice stop-and-process, or an activated Search
            // hit), the standalone card the popup renders is gone, so the
            // popup window closes itself and `overlay_window` clears without
            // quitting the daemon. An activated Search hit additionally
            // focuses the main window.
            if shell.overlay_window.is_some()
                && overlay_should_close(&shell.app)
                && let Some(id) = shell.overlay_window.take()
            {
                tasks.push(window::close::<UiMessage>(id));
            }
            if search_hit_activated && let Some(main) = shell.main_window {
                tasks.push(window::gain_focus::<UiMessage>(main));
            }
            for effect in effects.iter().filter(|effect| effect.is_hotkey()) {
                if matches!(
                    effect,
                    AppEffect::Hotkey(HotkeyEffect::OpenGlobalShortcutPortal)
                ) {
                    tasks.push(Task::perform(open_global_shortcut_portal(), |outcome| {
                        if let Err(err) = outcome {
                            tracing::warn!(%err, "global shortcut portal request failed");
                        }
                        UiMessage::Noop
                    }));
                } else if let AppEffect::Hotkey(HotkeyEffect::ApplyNiriGlobalHotkeys { bindings }) =
                    effect
                {
                    tasks.push(dispatch_app(shell, niri_apply_followup(bindings)));
                }
            }
            // ApplyGlobalHotkeys semantics: a saved rebind/Reset that landed
            // while the native runtime is live re-registers the OS hotkeys in
            // place. Tier 2 bindings are user-owned; Tier 3 regenerates its
            // snippet live in Settings (opt-in Apply runs through the effect).
            if should_reapply_global_hotkeys(
                &hotkey_bindings_before,
                &shell.app,
                shell.global_hotkey_runtime_started,
            ) && let Some(Err(err)) = rebind_global_hotkeys(&shell.app.global_hotkey_bindings)
            {
                tracing::warn!(%err, "global hotkey re-register failed");
            }
            if start_hotkey_runtime {
                shell.global_hotkey_runtime_started = true;
                let bindings = shell.app.global_hotkey_bindings.clone();
                #[cfg(all(any(target_os = "windows", target_os = "macos"), not(test)))]
                let sync_status =
                    crate::app::ipc_runtime::try_start_native_global_hotkeys_on_main_thread(
                        bindings.clone(),
                    );
                #[cfg(not(all(any(target_os = "windows", target_os = "macos"), not(test))))]
                let sync_status: Option<crate::app::GlobalHotkeyStatus> = None;

                if let Some(status) = sync_status {
                    tasks.push(Task::done(UiMessage::App(AppMessage::Hotkey(
                        HotkeyMessage::GlobalHotkeyStatusUpdated(status),
                    ))));
                } else {
                    tasks.push(Task::perform(
                        start_global_hotkey_runtime(bindings),
                        |status| {
                            UiMessage::App(AppMessage::Hotkey(
                                HotkeyMessage::GlobalHotkeyStatusUpdated(status),
                            ))
                        },
                    ));
                }
            }
            tasks.push(batch_effects(
                shell.store.as_ref(),
                &shell.ai_runtime,
                ui_task.map(UiMessage::App),
                effects,
                start_lan_listen,
                start_auto_sync,
            ));
            if probe_managed_status {
                tasks.push(dispatch_app(
                    shell,
                    AppMessage::Ai(AiMessage::AiRefreshManagedStatus),
                ));
            }
            Task::batch(tasks)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ClipboardPreview, LocalWorkspaceData};

    fn args(values: &[&str]) -> impl Iterator<Item = String> {
        values
            .iter()
            .map(|value| value.to_string())
            .collect::<Vec<String>>()
            .into_iter()
    }

    #[test]
    fn defaults_are_light_and_for_you() {
        let options = LaunchOptions::default();
        assert!(!options.dark);
        assert_eq!(options.view, WorkspaceView::ForYou);
        assert_eq!(LaunchOptions::parse(std::iter::empty()), options);
    }

    #[test]
    fn trigger_flags_parse_aliases_and_reject_unknown_values() {
        assert_eq!(
            LaunchOptions::parse(args(&["--trigger", "capture"])).trigger,
            Some(TriggerCommand::Capture)
        );
        assert_eq!(
            LaunchOptions::parse(args(&["-t", "search"])).trigger,
            Some(TriggerCommand::Search)
        );
        assert_eq!(
            LaunchOptions::parse(args(&["--trigger", "bogus"])).trigger,
            None
        );
        assert_eq!(LaunchOptions::parse(args(&["--trigger"])).trigger, None);
        assert!(LaunchOptions::parse(args(&["--new-instance"])).new_instance);
        assert!(!LaunchOptions::default().new_instance);
    }

    #[test]
    fn ipc_trigger_capture_opens_quick_capture_with_screen_grab() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let task = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Capture));
        assert!(shell.app.quick_capture_open);
        assert!(shell.app.quick_capture.screen_capturing);
        assert!(
            task.units() > 0,
            "window focus + capture effects are dispatched"
        );
    }

    #[test]
    fn ipc_trigger_voice_toggles_long_recording() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Voice));
        assert_eq!(
            shell.app.quick_capture.voice_mode,
            VoiceCaptureMode::LongRecording
        );
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Voice));
        assert_eq!(shell.app.quick_capture.voice_mode, VoiceCaptureMode::Idle);
    }

    #[test]
    fn ipc_trigger_search_opens_spotlight_but_leaves_it_open_when_already_open() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
        assert!(shell.app.search_overlay.search_open);
        shell.app.search_overlay.search_query = "held".to_owned();
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
        assert!(
            shell.app.search_overlay.search_open,
            "an open Spotlight stays untouched"
        );
        assert_eq!(shell.app.search_overlay.search_query, "held");
    }

    #[test]
    fn ipc_trigger_focus_changes_no_app_state() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Focus));
        assert!(!shell.app.quick_capture_open);
        assert!(!shell.app.search_overlay.search_open);
        assert_eq!(shell.app.quick_capture.voice_mode, VoiceCaptureMode::Idle);
    }

    #[test]
    fn dark_flag_sets_dark_theme() {
        let options = LaunchOptions::parse(args(&["--dark"]));
        assert!(options.dark);
        assert_eq!(options.view, WorkspaceView::ForYou);
        assert_eq!(options.boot().theme, ThemeMode::Dark);
    }

    #[test]
    fn view_flag_parses_every_destination() {
        for (flag, view) in [
            ("for-you", WorkspaceView::ForYou),
            ("library", WorkspaceView::Library),
            ("collections", WorkspaceView::Collections),
            ("search", WorkspaceView::Search),
            ("settings", WorkspaceView::Settings),
        ] {
            assert_eq!(LaunchOptions::parse(args(&["--view", flag])).view, view);
            assert_eq!(LaunchOptions::parse_view(flag), Some(view));
        }
    }

    #[test]
    fn combined_flags_apply_theme_and_view_to_boot() {
        let options = LaunchOptions::parse(args(&["--dark", "--view", "settings"]));
        assert!(options.dark);
        assert_eq!(options.view, WorkspaceView::Settings);
        let state = options.boot();
        assert_eq!(state.theme, ThemeMode::Dark);
        assert_eq!(state.view, WorkspaceView::Settings);
        assert_eq!(state.status, app::INITIAL_STATUS);
        assert!(!state.sync_status.connected);
    }

    #[test]
    fn unknown_view_value_and_unknown_args_fall_back_to_defaults() {
        let options = LaunchOptions::parse(args(&["--view", "bogus", "--wat"]));
        assert_eq!(options, LaunchOptions::default());
        assert!(LaunchOptions::parse_view("bogus").is_none());
        assert!(LaunchOptions::parse_view("Settings").is_none());
        assert!(LaunchOptions::parse_view("conversations").is_none());
    }

    #[test]
    fn missing_view_value_keeps_default_view() {
        let options = LaunchOptions::parse(args(&["--dark", "--view"]));
        assert!(options.dark);
        assert_eq!(options.view, WorkspaceView::ForYou);
    }

    #[test]
    fn overlay_flag_opens_quick_capture_or_search_on_boot() {
        let qc = LaunchOptions::parse(args(&["--overlay", "quick-capture"]));
        assert_eq!(qc.overlay, LaunchOverlay::QuickCapture);
        assert!(qc.boot().quick_capture_open);
        assert!(!qc.boot().search_overlay.search_open);

        let search = LaunchOptions::parse(args(&["--dark", "--overlay", "search"]));
        assert_eq!(search.overlay, LaunchOverlay::Search);
        assert!(search.boot().search_overlay.search_open);
        assert!(!search.boot().quick_capture_open);
        assert!(search.boot().search_overlay.search_query.is_empty());
    }

    #[test]
    fn query_flag_prefills_the_search_dialog_on_boot() {
        let expanded = LaunchOptions::parse(args(&["--overlay", "search", "--query", "launch"]));
        assert_eq!(expanded.query, "launch");
        let state = expanded.boot();
        assert!(state.search_overlay.search_open);
        assert_eq!(state.search_overlay.search_query, "launch");
    }

    #[test]
    fn query_flag_without_value_or_unknown_args_keep_defaults() {
        let missing = LaunchOptions::parse(args(&["--query"]));
        assert_eq!(missing, LaunchOptions::default());
        assert!(missing.boot().search_overlay.search_query.is_empty());

        let combined = LaunchOptions::parse(args(&["--dark", "--query", "voice", "--wat"]));
        assert!(combined.dark);
        assert_eq!(combined.query, "voice");
        assert_eq!(combined.overlay, LaunchOverlay::None);
    }

    #[test]
    fn select_flag_defaults_none_and_opens_the_inspector_on_boot() {
        assert_eq!(LaunchOptions::default().selected_capture, None);

        let options = LaunchOptions::parse(args(&["--dark", "--select", "cap-shot-1"]));
        assert_eq!(options.selected_capture.as_deref(), Some("cap-shot-1"));
        let state = options.boot();
        assert_eq!(state.selected_capture.as_deref(), Some("cap-shot-1"));
        assert_eq!(state.theme, ThemeMode::Dark);
    }

    #[test]
    fn select_flag_missing_or_blank_value_keeps_default_and_combines_with_view() {
        let missing = LaunchOptions::parse(args(&["--select"]));
        assert_eq!(missing, LaunchOptions::default());
        assert!(missing.boot().selected_capture.is_none());

        let blank = LaunchOptions::parse(args(&["--select", "   "]));
        assert_eq!(blank.selected_capture, None);

        let combined = LaunchOptions::parse(args(&["--view", "library", "--select", "cap-web-1"]));
        assert_eq!(combined.view, WorkspaceView::Library);
        assert_eq!(combined.selected_capture.as_deref(), Some("cap-web-1"));
        let state = combined.boot();
        assert_eq!(state.view, WorkspaceView::Library);
        assert_eq!(state.selected_capture.as_deref(), Some("cap-web-1"));
    }

    #[test]
    fn search_input_id_is_stable_and_shared_across_modules() {
        assert_eq!(views::search_input_id(), views::search_input_id());
        assert_eq!(
            views::search_input_id(),
            iced::widget::Id::new(views::SEARCH_INPUT_ID)
        );
        assert_eq!(views::search_input_id(), views::modals::search_input_id());
        assert_eq!(views::SEARCH_INPUT_ID, "spotlight-search-input");
    }

    #[test]
    fn search_dialog_constructs_one_tree_for_idle_and_active_states() {
        // Idle: unified tree with zero-height result and footer slots.
        let idle = LaunchOptions::default().boot();
        let _ = views::modals::search_dialog(&idle);
        // Active (typing): the SAME tree expands downward with results.
        let mut typing = LaunchOptions::default().boot();
        let _ = update(&mut typing, AppMessage::ToggleSearch);
        let _ = update(
            &mut typing,
            AppMessage::SearchQueryChanged("launch".to_owned()),
        );
        let _ = views::modals::search_dialog(&typing);
        // Whitespace-only query renders the idle collapse again.
        let blank = LaunchOptions::parse(args(&["--overlay", "search", "--query", "   "]));
        let blank_state = blank.boot();
        let _ = views::modals::search_dialog(&blank_state);
        // Non-matching query renders the empty-match state inside the tree.
        let _ = update(
            &mut typing,
            AppMessage::SearchQueryChanged("zzz-no-match".to_owned()),
        );
        let _ = views::modals::search_dialog(&typing);
    }

    #[test]
    fn refocus_dispatches_on_open_and_clear_but_never_on_typing() {
        // Sidebar Search button / Ctrl+K: closed → open refocuses.
        let mut state = LaunchOptions::default().boot();
        let open_before = state.search_overlay.search_open;
        let query_before = state.search_overlay.search_query.clone();
        let _ = update(&mut state, AppMessage::ToggleSearch);
        assert!(state.search_overlay.search_open);
        assert!(search_should_refocus(open_before, &query_before, &state));

        // Ordinary typing while open never refocuses (caret stays put).
        let open_before = state.search_overlay.search_open;
        let query_before = state.search_overlay.search_query.clone();
        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("launch".to_owned()),
        );
        assert!(state.search_overlay.search_open);
        assert!(!search_should_refocus(open_before, &query_before, &state));

        // More typing ("launch" → "launch pad") also never refocuses.
        let open_before = state.search_overlay.search_open;
        let query_before = state.search_overlay.search_query.clone();
        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("launch pad".to_owned()),
        );
        assert!(!search_should_refocus(open_before, &query_before, &state));

        // Clear inside Search (query → empty while open) refocuses.
        let open_before = state.search_overlay.search_open;
        let query_before = state.search_overlay.search_query.clone();
        let _ = update(&mut state, AppMessage::SearchQueryChanged(String::new()));
        assert!(state.search_overlay.search_open);
        assert!(search_should_refocus(open_before, &query_before, &state));

        // Closing paths never refocus: ToggleSearch close, ESC, result open.
        let open_before = state.search_overlay.search_open;
        let query_before = state.search_overlay.search_query.clone();
        let _ = update(&mut state, AppMessage::ToggleSearch);
        assert!(!state.search_overlay.search_open);
        assert!(!search_should_refocus(open_before, &query_before, &state));

        let _ = update(&mut state, AppMessage::ToggleSearch);
        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("note".to_owned()),
        );
        let open_before = state.search_overlay.search_open;
        let query_before = state.search_overlay.search_query.clone();
        let _ = update(&mut state, AppMessage::CloseOverlay);
        assert!(!search_should_refocus(open_before, &query_before, &state));

        let _ = update(&mut state, AppMessage::ToggleSearch);
        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("note".to_owned()),
        );
        let open_before = state.search_overlay.search_open;
        let query_before = state.search_overlay.search_query.clone();
        let first_capture = state.captures[0].id.clone();
        let _ = update(&mut state, AppMessage::OpenSearchResult(first_capture));
        assert!(!search_should_refocus(open_before, &query_before, &state));
    }

    #[test]
    fn boot_focus_task_only_for_search_overlay() {
        assert!(!LaunchOptions::default().boots_search_focused());
        assert!(
            !LaunchOptions::parse(args(&["--overlay", "quick-capture"])).boots_search_focused()
        );
        let search = LaunchOptions::parse(args(&["--overlay", "search"]));
        assert!(search.boots_search_focused());
        // The paired boot task builds without panicking for every overlay.
        let _none_task = LaunchOptions::default().boot_task();
        let _search_task = search.boot_task();
        let _focus_task = focus_search_task();
    }

    #[test]
    fn boot_task_focuses_quick_capture_title_only_for_its_overlay() {
        // Boot tasks build without panicking for every overlay; the Quick
        // Capture overlay boot pairs with the TITLE focus task.
        let qc = LaunchOptions::parse(args(&["--overlay", "quick-capture"]));
        assert!(qc.boot().quick_capture_open);
        let _qc_task = qc.boot_task();
        let _search_task = LaunchOptions::parse(args(&["--overlay", "search"])).boot_task();
        let _none_task = LaunchOptions::default().boot_task();
        let _qc_focus = focus_task_for(FocusTarget::QuickCapture);
        let _search_focus = focus_task_for(FocusTarget::Search);
    }

    #[test]
    fn quick_capture_open_focuses_title_but_typing_never_refocuses() {
        // Idle: nothing to focus.
        let mut state = LaunchOptions::default().boot();
        assert_eq!(focus_target(false, false, "", &state), None);

        // Ctrl+N / sidebar button: closed → open dispatches the TITLE focus.
        let _ = update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        assert!(state.quick_capture_open);
        assert_eq!(
            focus_target(false, false, "", &state),
            Some(FocusTarget::QuickCapture),
            "opening Quick Capture must focus TITLE"
        );

        // Typing inside the drawer never refocuses (caret stays put).
        let _ = update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged("Idea".to_owned())),
        );
        assert_eq!(
            focus_target(false, true, "", &state),
            None,
            "typing must never steal focus back to TITLE"
        );

        // Closing dispatches nothing.
        let _ = update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        assert!(!state.quick_capture_open);
        assert_eq!(focus_target(false, true, "", &state), None);

        // Switching from Search to Quick Capture refocuses onto TITLE.
        let mut state = LaunchOptions::default().boot();
        let _ = update(&mut state, AppMessage::ToggleSearch);
        let _ = update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        assert!(state.quick_capture_open && !state.search_overlay.search_open);
        assert_eq!(
            focus_target(true, false, "", &state),
            Some(FocusTarget::QuickCapture)
        );
    }

    #[test]
    fn tab_falls_back_to_native_focus_cycle_outside_quick_capture() {
        // Routing gate (pure): closed → fallback with the keystroke's
        // direction, open → the drawer keeps owning Tab/Shift+Tab.
        assert_eq!(
            focus_cycle_fallback(
                false,
                &AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false })
            ),
            Some(false),
            "Tab while closed must fall forward to focus_next"
        );
        assert_eq!(
            focus_cycle_fallback(
                false,
                &AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: true })
            ),
            Some(true),
            "Shift+Tab while closed must fall back to focus_previous"
        );
        assert_eq!(
            focus_cycle_fallback(
                true,
                &AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false })
            ),
            None,
            "the open drawer owns the cycle"
        );
        assert_eq!(
            focus_cycle_fallback(false, &AppMessage::CloseOverlay),
            None,
            "only cycle messages trigger the fallback"
        );

        // Closed drawer: exactly the focus operation is dispatched and app
        // state stays untouched (the keystroke is never swallowed).
        let mut state = LaunchOptions::default().boot();
        let task = update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
        );
        assert!(task.units() > 0, "Tab while closed dispatches focus_next");
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
        let task = update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: true }),
        );
        assert!(
            task.units() > 0,
            "Shift+Tab while closed dispatches focus_previous"
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
        assert!(!state.quick_capture_open && !state.search_overlay.search_open);

        // Open drawer: unchanged Quick Capture field cycle (Title→Details→Due
        // forward, reverse rewinds), driven by core state, not Iced ops.
        let _ = update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        assert!(state.quick_capture_open);
        let _ = update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Details);
        let _ = update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: true }),
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
    }

    #[test]
    fn quick_capture_title_id_is_stable_and_shared_across_modules() {
        assert_eq!(
            views::quick_capture_title_id(),
            iced::widget::Id::new(views::QUICK_CAPTURE_TITLE_ID)
        );
        assert_eq!(
            views::quick_capture_title_id(),
            views::modals::quick_capture_title_id()
        );
        assert_eq!(views::QUICK_CAPTURE_TITLE_ID, "quick-capture-title-input");
        // The id differs from the Spotlight input so focus targets are distinct.
        assert_ne!(views::quick_capture_title_id(), views::search_input_id());
    }

    #[test]
    fn quiet_clear_button_is_muted_and_constructs_in_all_modes() {
        use iced::widget::button::Status as ButtonStatus;
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let theme = theme::theme_for(mode);
            let tokens = theme::tokens_for(mode);
            let idle = theme::styles::quiet_button(mode)(&theme, ButtonStatus::Active);
            assert_eq!(idle.background, None);
            assert_eq!(idle.text_color, theme::parse_hex(tokens.text_muted));
            let hovered = theme::styles::quiet_button(mode)(&theme, ButtonStatus::Hovered);
            assert_eq!(
                hovered.background,
                Some(iced::Background::Color(theme::parse_hex(
                    tokens.surface_raised
                )))
            );
            let _enabled: iced::widget::Button<'static, AppMessage> =
                components::controls::quiet_text_button(
                    mode,
                    "Clear",
                    Some(AppMessage::CloseOverlay),
                );
            let _disabled: iced::widget::Button<'static, AppMessage> =
                components::controls::quiet_text_button(mode, "Clear", None);
        }
    }

    #[test]
    fn search_scroll_ratio_clamps_proportionally_across_bounds() {
        assert_eq!(search_scroll_ratio(0, 0), 0.0);
        assert_eq!(search_scroll_ratio(0, 1), 0.0);
        assert_eq!(search_scroll_ratio(0, 5), 0.0);
        assert_eq!(search_scroll_ratio(2, 5), 0.5);
        assert_eq!(search_scroll_ratio(4, 5), 1.0);
        assert_eq!(search_scroll_ratio(99, 5), 1.0);
        assert_eq!(
            views::search_results_scroll_id(),
            iced::widget::Id::new(views::SEARCH_RESULTS_SCROLL_ID)
        );
    }

    #[test]
    fn responsive_max_width_caps_keep_reading_narrower_than_library() {
        assert_eq!(views::CONTENT_MAX_WIDTH, 900.0);
        assert_eq!(views::LIBRARY_MAX_WIDTH, 1160.0);
        const {
            assert!(views::CONTENT_MAX_WIDTH < views::LIBRARY_MAX_WIDTH);
        }
    }

    #[test]
    fn no_motion_flag_enables_reduced_motion_on_boot() {
        assert!(!LaunchOptions::default().no_motion);
        assert!(!LaunchOptions::default().boot().reduced_motion);

        let options = LaunchOptions::parse(args(&["--no-motion"]));
        assert!(options.no_motion);
        assert!(options.boot().reduced_motion);

        // Combines with every other flag and stays purely local.
        let combined = LaunchOptions::parse(args(&[
            "--dark",
            "--no-motion",
            "--overlay",
            "search",
            "--query",
            "voice",
        ]));
        let state = combined.boot();
        assert!(state.reduced_motion);
        assert_eq!(state.theme, ThemeMode::Dark);
        assert!(state.search_overlay.search_open);
        assert_eq!(state.search_overlay.search_query, "voice");
    }

    #[test]
    fn shell_state_boots_settled_and_requests_no_frames() {
        let shell = ShellState::new(LaunchOptions::default().boot());
        assert!(!shell.motion.is_animating(), "boot must render settled");
        assert!(
            !should_request_frames(&shell),
            "settled shell must idle at 0%"
        );
        assert_eq!(shell.motion.sidebar_docked.value(), 1.0);
    }

    #[test]
    fn animating_shell_subscribes_frames_until_settled() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleSidebar));
        assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Hidden);
        assert!(
            shell.motion.is_animating(),
            "retargeted sidebar spring must animate"
        );
        assert!(should_request_frames(&shell));

        // Frame ticks advance the solver without touching app state.
        let app_before = shell.app.clone();
        let now = Instant::now();
        let _ = update_shell(&mut shell, UiMessage::Frame(now));
        let _ = update_shell(
            &mut shell,
            UiMessage::Frame(now + std::time::Duration::from_millis(16)),
        );
        assert_eq!(shell.app, app_before, "frames must never touch app-core");
        assert!(
            shell.motion.sidebar_docked.value() < 1.0,
            "sidebar spring must have advanced toward hidden"
        );

        // Long frame streams converge: eventually settled → frames off.
        let mut t = now + std::time::Duration::from_millis(32);
        for _ in 0..600 {
            t += std::time::Duration::from_millis(16);
            let _ = update_shell(&mut shell, UiMessage::Frame(t));
        }
        assert!(!shell.motion.is_animating());
        assert!(
            !should_request_frames(&shell),
            "settled shell re-leases frames"
        );
        assert_eq!(shell.motion.sidebar_docked.value(), 0.0);
    }

    #[test]
    fn reduced_motion_snaps_instantly_and_never_subscribes_frames() {
        let mut shell = ShellState::new(LaunchOptions::parse(args(&["--no-motion"])).boot());
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleSidebar));
        assert!(
            !shell.motion.is_animating(),
            "reduced motion must snap instantly"
        );
        assert_eq!(shell.motion.sidebar_docked.value(), 0.0);
        assert!(!should_request_frames(&shell));

        // Even mid-session toggling of Reduce motion snaps and idles.
        let mut live = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(&mut live, UiMessage::App(AppMessage::ToggleSidebar));
        assert!(should_request_frames(&live));
        let _ = update_shell(&mut live, UiMessage::App(AppMessage::ToggleReducedMotion));
        assert!(!live.motion.is_animating());
        assert!(!should_request_frames(&live));
    }

    #[test]
    fn shell_copy_action_raises_an_expiring_info_toast() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        assert!(shell.app.toast.is_none());
        // The shell executes the clipboard write and confirms with the
        // global info toast (expiry armed by its deferred task).
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::CopyToClipboard("boom".to_owned())),
        );
        let toast = shell.app.toast.clone().expect("copy raises an info toast");
        assert_eq!(toast.tone, app::ToastTone::Info);
        assert!(!toast.is_pinned());
        assert!(toast.text.contains("Copied"));
        // Matching deferred expiry clears it.
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::ToastExpire(toast.id)),
        );
        assert!(shell.app.toast.is_none());
    }

    #[test]
    fn update_shell_forwards_app_messages_and_syncs_every_spring() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleSearch));
        assert!(shell.app.search_overlay.search_open);
        assert!(
            shell.motion.search_modal.is_animating(),
            "opening Search retargets the modal spring"
        );
        assert_eq!(shell.motion.search_modal.target(), 1.0);

        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::SearchQueryChanged("launch".to_owned())),
        );
        assert_eq!(shell.motion.search_results.target(), 1.0);

        let task_id = shell.app.tasks[0].id.clone();
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
                task_id.clone(),
            ))),
        );
        assert_eq!(shell.app.tasks[0].status, app::TaskStatus::Completed);
        assert_eq!(
            shell.motion.task_checks[&task_id].target(),
            1.0,
            "task completion retargets the check spring"
        );
    }

    #[test]
    fn sidebar_hover_transition_triggers_only_in_the_left_edge_hot_zone() {
        let mut state = LaunchOptions::default().boot();
        // Docked: every cursor position yields None — zero mouse-move work.
        assert_eq!(sidebar_hover_transition(&state, 0.0), None);
        assert_eq!(sidebar_hover_transition(&state, f32::INFINITY), None);
        let _ = update(&mut state, AppMessage::ToggleSidebar);
        assert_eq!(state.sidebar_mode, app::SidebarMode::Hidden);
        // Hot zone edge: x <= 14 reveals; x = 14.1 does not.
        assert_eq!(
            sidebar_hover_transition(&state, SIDEBAR_HOVER_TRIGGER_X),
            Some(AppMessage::OpenSidebarOverlay)
        );
        assert_eq!(sidebar_hover_transition(&state, 14.1), None);
        // Middle band on a Hidden sidebar: nothing to reveal or hide.
        assert_eq!(sidebar_hover_transition(&state, 200.0), None);
        assert_eq!(sidebar_hover_transition(&state, 1000.0), None);
    }

    #[test]
    fn sidebar_hover_transition_hysteresis_and_modal_suppression() {
        let mut state = LaunchOptions::default().boot();
        let _ = update(&mut state, AppMessage::ToggleSidebar);
        let _ = update(&mut state, AppMessage::OpenSidebarOverlay);
        assert_eq!(state.sidebar_mode, app::SidebarMode::Overlay);
        // Inside the revealed drawer and up to right edge + 12px: keep it.
        assert_eq!(sidebar_hover_transition(&state, 5.0), None);
        assert_eq!(sidebar_hover_transition(&state, 260.0), None);
        assert_eq!(
            sidebar_hover_transition(&state, views::SIDEBAR_WIDTH + SIDEBAR_HOVER_DISMISS_MARGIN),
            None
        );
        // Crossing the boundary slides it away.
        assert_eq!(
            sidebar_hover_transition(&state, 272.1),
            Some(AppMessage::HideSidebar)
        );
        // An open Search dialog suppresses the reveal of a Hidden sidebar.
        let mut searching = LaunchOptions::default().boot();
        let _ = update(&mut searching, AppMessage::ToggleSidebar);
        let _ = update(&mut searching, AppMessage::ToggleSearch);
        assert_eq!(searching.sidebar_mode, app::SidebarMode::Hidden);
        assert_eq!(sidebar_hover_transition(&searching, 0.0), None);
        // So does an open Quick Capture drawer.
        let mut capturing = LaunchOptions::default().boot();
        let _ = update(&mut capturing, AppMessage::ToggleSidebar);
        let _ = update(
            &mut capturing,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        assert_eq!(sidebar_hover_transition(&capturing, 0.0), None);
    }

    #[test]
    fn cursor_left_hides_a_peeking_drawer_and_nothing_else() {
        let mut state = LaunchOptions::default().boot();
        let _ = update(&mut state, AppMessage::ToggleSidebar);
        let _ = update(&mut state, AppMessage::OpenSidebarOverlay);
        assert_eq!(
            sidebar_hover_transition(&state, f32::INFINITY),
            Some(AppMessage::HideSidebar)
        );
        // CursorLeft on a settled Hidden sidebar is a no-op.
        let mut hidden = LaunchOptions::default().boot();
        let _ = update(&mut hidden, AppMessage::ToggleSidebar);
        assert_eq!(sidebar_hover_transition(&hidden, f32::INFINITY), None);
    }

    #[test]
    fn pointer_messages_flow_only_while_undocked_with_zero_wasted_updates() {
        // Docked: the hover subscription predicate is false and stray
        // pointer messages never touch app state.
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        assert!(!should_track_sidebar_hover(&shell));
        let app_before = shell.app.clone();
        let _ = update_shell(&mut shell, UiMessage::PointerMoved(0.0));
        let _ = update_shell(&mut shell, UiMessage::PointerLeft);
        assert_eq!(shell.app, app_before, "Docked must ignore pointer events");
        assert!(!shell.motion.is_animating());

        // Undocked: predicate true; edge hover reveals Overlay with the
        // drawer spring animating.
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleSidebar));
        assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Hidden);
        assert!(should_track_sidebar_hover(&shell));
        let _ = update_shell(&mut shell, UiMessage::PointerMoved(8.0));
        assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Overlay);
        assert!(shell.motion.sidebar_overlay.is_animating());

        // Moves inside the hysteresis band cause zero wasted state updates.
        let app_mid = shell.app.clone();
        let _ = update_shell(&mut shell, UiMessage::PointerMoved(150.0));
        assert_eq!(shell.app, app_mid, "in-band moves must not update state");

        // Leaving the drawer past its right edge slides it back to Hidden.
        let _ = update_shell(&mut shell, UiMessage::PointerMoved(300.0));
        assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Hidden);
        // And CursorLeft from a revealed drawer does the same.
        let _ = update_shell(&mut shell, UiMessage::PointerMoved(8.0));
        assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Overlay);
        let _ = update_shell(&mut shell, UiMessage::PointerLeft);
        assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Hidden);
    }

    #[test]
    fn db_and_memory_flags_parse_and_map_to_store_targets() {
        assert_eq!(
            LaunchOptions::default().store_target(),
            StoreOpenTarget::DefaultFile
        );

        let db = LaunchOptions::parse(args(&["--db", "/tmp/space.db"]));
        assert_eq!(db.db_path.as_deref(), Some("/tmp/space.db"));
        assert!(!db.memory);
        match db.store_target() {
            StoreOpenTarget::File(path) => {
                assert_eq!(path, std::path::PathBuf::from("/tmp/space.db"));
            }
            other => panic!("expected File target, got {other:?}"),
        }

        let mem = LaunchOptions::parse(args(&["--memory"]));
        assert!(mem.memory);
        assert_eq!(mem.store_target(), StoreOpenTarget::InMemory);

        // --memory wins over --db when both are given.
        let both = LaunchOptions::parse(args(&["--db", "/tmp/space.db", "--memory"]));
        assert_eq!(both.store_target(), StoreOpenTarget::InMemory);

        // Missing or blank --db values fall back to the default target.
        assert_eq!(
            LaunchOptions::parse(args(&["--db"])),
            LaunchOptions::default()
        );
        assert_eq!(
            LaunchOptions::parse(args(&["--db", "   "])),
            LaunchOptions::default()
        );

        // Combines with every other flag.
        let combined = LaunchOptions::parse(args(&["--dark", "--memory", "--view", "settings"]));
        assert!(combined.dark);
        assert!(combined.memory);
        assert_eq!(combined.view, WorkspaceView::Settings);
    }

    #[test]
    fn shell_state_new_is_zero_io_with_no_runtimes() {
        let shell = ShellState::new(LaunchOptions::default().boot());
        assert!(shell.store.is_none(), "new() must not open the store");
        assert_eq!(shell.cli, LaunchOptions::default());
        assert_eq!(shell.essential_hold_seq, 0);
        assert!(!shell.essential_key_down);
        assert!(!shell.essential_promoted_to_hold);
    }

    #[test]
    fn essential_key_tap_opens_the_capture_bar_and_second_tap_closes_it() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
        assert!(shell.essential_key_down, "press arms the gesture");
        assert_eq!(shell.essential_hold_seq, 1, "press stamps a fresh sequence");
        assert!(!shell.essential_promoted_to_hold);
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
        assert!(!shell.essential_key_down);
        assert!(shell.app.quick_capture_open, "tap opens the Essential bar");
        assert_eq!(shell.app.quick_capture.voice_mode, VoiceCaptureMode::Idle);
        assert!(
            shell.app.quick_capture.screen_capturing,
            "tap auto-captures the screen"
        );
        // Second tap toggles the open Idle text bar cleanly closed.
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
        assert!(!shell.app.quick_capture_open);
        // A release with no armed press (plain `n` typed in an input) is a
        // no-op that touches nothing.
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
        assert!(!shell.app.quick_capture_open);
    }

    #[test]
    fn essential_key_hold_promotes_at_threshold_and_release_finishes() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
        let seq = shell.essential_hold_seq;
        // A stale threshold must never promote the current press.
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyHoldThreshold(seq - 1));
        assert!(!shell.essential_promoted_to_hold);
        // Releasing before the threshold stays a tap, not a hold.
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
        assert!(!shell.essential_promoted_to_hold);
        // Press-and-hold past the threshold promotes into HoldRecording.
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
        let seq = shell.essential_hold_seq;
        assert_eq!(seq, 2, "every press bumps the sequence");
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyHoldThreshold(seq));
        assert!(shell.essential_promoted_to_hold);
        assert_eq!(
            shell.app.quick_capture.voice_mode,
            VoiceCaptureMode::HoldRecording
        );
        // A duplicate threshold never re-promotes (no double screen capture).
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyHoldThreshold(seq));
        assert_eq!(
            shell.app.quick_capture.voice_mode,
            VoiceCaptureMode::HoldRecording
        );
        // Release resolves the hold as stop-and-process, back to text Idle.
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
        assert!(!shell.essential_promoted_to_hold);
        assert_eq!(shell.app.quick_capture.voice_mode, VoiceCaptureMode::Idle);
        assert!(
            shell.app.quick_capture_open,
            "the released hold stays open for processing"
        );
    }

    #[test]
    fn window_unfocus_aborts_armed_and_promoted_holds() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        // Armed press without promotion: focus loss just disarms.
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
        let _ = update_shell(&mut shell, UiMessage::WindowUnfocused);
        assert!(!shell.essential_key_down);
        assert!(!shell.app.quick_capture_open);
        // Promoted hold: focus loss must stop the recording safely.
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
        let seq = shell.essential_hold_seq;
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyHoldThreshold(seq));
        assert_eq!(
            shell.app.quick_capture.voice_mode,
            VoiceCaptureMode::HoldRecording
        );
        let _ = update_shell(&mut shell, UiMessage::WindowUnfocused);
        assert!(!shell.essential_key_down);
        assert!(!shell.essential_promoted_to_hold);
        assert_eq!(
            shell.app.quick_capture.voice_mode,
            VoiceCaptureMode::Idle,
            "focus loss must not leave a dangling hold recording"
        );
    }

    #[test]
    fn clipboard_paste_hotkey_is_gated_to_the_open_capture_bar() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let seq_before = shell.app.media_request_seq;
        let _ = update_shell(&mut shell, UiMessage::ClipboardPasteHotkey);
        assert_eq!(
            shell.app.media_request_seq, seq_before,
            "closed bar: paste drops and normal input paste is untouched"
        );
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
        let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
        assert!(shell.app.quick_capture_open);
        // The tap already bumped the seq for its screen capture: measure the
        // paste delta from the open state.
        let open_seq = shell.app.media_request_seq;
        assert_eq!(open_seq, seq_before + 1, "tap armed a screen-capture seq");
        let _ = update_shell(&mut shell, UiMessage::ClipboardPasteHotkey);
        assert_eq!(
            shell.app.media_request_seq,
            open_seq + 1,
            "open bar: paste dispatches a media request"
        );
    }

    #[test]
    fn long_voice_toggle_alternates_through_the_shell() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleLongVoice)),
        );
        assert_eq!(
            shell.app.quick_capture.voice_mode,
            VoiceCaptureMode::LongRecording
        );
        assert!(shell.app.quick_capture_open);
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleLongVoice)),
        );
        assert_eq!(shell.app.quick_capture.voice_mode, VoiceCaptureMode::Idle);
    }

    #[test]
    fn frames_run_only_for_animation_voice_telemetry_or_ai_processing_pulse() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        assert!(
            !should_request_frames(&shell),
            "settled boot with no pulse subscribes no frames"
        );
        // Voice recording keeps the frame stream alive for telemetry polling.
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleLongVoice)),
        );
        assert!(is_active_pulse(&shell.app));
        assert!(should_request_frames(&shell));
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleLongVoice)),
        );
        assert!(!is_active_pulse(&shell.app));
        // An AI-processing capture drives the Essential Yellow pulse cue.
        let original = shell.app.captures[0].ai_status.clone();
        shell.app.captures[0].ai_status = "processing".to_owned();
        assert!(is_active_pulse(&shell.app));
        assert!(should_request_frames(&shell));
        // A frame while recording polls telemetry without panicking even
        // with no live recorder (headless tests).
        shell.app.quick_capture.voice_mode = VoiceCaptureMode::LongRecording;
        let _ = update_shell(&mut shell, UiMessage::Frame(Instant::now()));
        shell.app.quick_capture.voice_mode = VoiceCaptureMode::Idle;
        shell.app.captures[0].ai_status = original;
        // Let the springs the toggles moved settle, so "settled" is exact.
        for _ in 0..600 {
            shell.motion.tick_dt(1.0 / 60.0);
        }
        assert!(!shell.motion.is_animating());
        assert!(
            !should_request_frames(&shell),
            "settled + idle pulse self-releases the frame subscription"
        );
        // Reduced motion never subscribes to frames, pulse or not.
        shell.app.captures[0].ai_status = "processing".to_owned();
        shell.app.reduced_motion = true;
        assert!(!should_request_frames(&shell));
    }

    #[test]
    fn active_download_keeps_frames_alive_and_polls_live_progress() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        assert!(!is_active_pulse(&shell.app));
        shell.app.managed_ai.ai_download_active = Some(("gemma-4-e2b-q4.gguf".to_owned(), 0.0));
        assert!(is_active_pulse(&shell.app));
        assert!(should_request_frames(&shell));
        // A frame polls the live download headlessly: the supervisor is not
        // actually downloading, so the poll yields `None` and the last known
        // `(label, fraction)` pair survives the tick.
        let _ = update_shell(&mut shell, UiMessage::Frame(Instant::now()));
        assert_eq!(
            shell.app.managed_ai.ai_download_active,
            Some(("gemma-4-e2b-q4.gguf".to_owned(), 0.0))
        );
        // Once the download finishes the pulse self-releases to 0% idle CPU.
        shell.app.managed_ai.ai_download_active = None;
        for _ in 0..600 {
            shell.motion.tick_dt(1.0 / 60.0);
        }
        assert!(!shell.motion.is_animating());
        assert!(!is_active_pulse(&shell.app));
        assert!(
            !should_request_frames(&shell),
            "finished download self-releases the frame subscription"
        );
    }

    #[test]
    fn opening_settings_probes_managed_status_exactly_when_unknown() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        assert!(shell.app.managed_ai.managed_ai_status.is_none());
        assert!(
            should_probe_managed_status(
                &AppMessage::SelectNav(WorkspaceView::Settings),
                &shell.app
            ),
            "Settings with no live snapshot must trigger the hardware probe"
        );
        assert!(
            !should_probe_managed_status(
                &AppMessage::SelectNav(WorkspaceView::Library),
                &shell.app
            ),
            "other destinations never probe"
        );
        // The real shell transition dispatches the follow-up probe headlessly
        // without panicking (the probe Task is deferred; the snapshot arrives
        // asynchronously via `AiManagedStatusLoaded`).
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::SelectNav(WorkspaceView::Settings)),
        );
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Ai(AiMessage::AiRefreshManagedStatus)),
        );
        assert_eq!(shell.app.view, WorkspaceView::Settings);
    }

    fn sample_store_data(
        theme: ThemeMode,
        sidebar_mode: SidebarMode,
        reduced_motion: bool,
    ) -> Box<LocalWorkspaceData> {
        Box::new(LocalWorkspaceData {
            hotkeys: crate::app::HotkeyBindings::default(),
            global_hotkeys: crate::app::GlobalHotkeyBindings::default(),
            captures: Vec::new(),
            tasks: Vec::new(),
            events: Vec::new(),
            collections: Vec::new(),
            trashed_captures: Vec::new(),
            clipboard_preview: Some(ClipboardPreview {
                text: "copied snippet".to_owned(),
                source_label: "Clipboard · store".to_owned(),
                kind: crate::app::ClipboardPreviewKind::Text,
                fingerprint: None,
            }),
            theme,
            extra_dark_preferred: theme == ThemeMode::ExtraDark,
            icon_pack: crate::app::IconPack::Classic,
            sidebar_mode,
            reduced_motion,
            clipboard_suggest_enabled: true,
            task_reminders_enabled: false,
            ai_config: crate::app::AiConfigData::default(),
            managed_ai: crate::app::ManagedAiConfigData::default(),
            db_location: "in-memory".to_owned(),
        })
    }

    #[test]
    fn session_cli_overrides_survive_workspace_loaded_without_touching_saved_prefs() {
        let options = LaunchOptions::parse(args(&["--dark", "--no-motion"]));
        let mut shell = ShellState::new(options.boot());
        shell.cli = options.clone();
        assert_eq!(shell.app.theme, ThemeMode::Dark);
        assert!(shell.app.reduced_motion);

        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::WorkspaceLoaded(Ok(sample_store_data(
                ThemeMode::Light,
                SidebarMode::Hidden,
                false,
            )))),
        );
        // Persisted, non-overridden preferences ARE applied from the store…
        assert_eq!(shell.app.sidebar_mode, SidebarMode::Hidden);
        assert_eq!(shell.app.db_location, "in-memory");
        // …but the session-only --dark/--no-motion overrides survive the load.
        assert_eq!(shell.app.theme, ThemeMode::Dark, "--dark must win");
        assert!(shell.app.reduced_motion, "--no-motion must win");
        // Reduced motion snaps after the override resync: no boot intro.
        assert!(
            !shell.motion.is_animating(),
            "boot load must render settled"
        );
        assert!(!should_request_frames(&shell));
    }

    #[test]
    fn workspace_loaded_without_cli_overrides_applies_saved_prefs() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::WorkspaceLoaded(Ok(sample_store_data(
                ThemeMode::Dark,
                SidebarMode::Hidden,
                true,
            )))),
        );
        assert_eq!(shell.app.theme, ThemeMode::Dark);
        assert!(shell.app.reduced_motion);
        assert_eq!(shell.app.db_location, "in-memory");
        assert!(
            !shell.motion.is_animating(),
            "reduced motion snaps the load"
        );
    }

    #[test]
    fn failed_workspace_load_surfaces_persistence_error() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::WorkspaceLoaded(Err("db locked".to_owned()))),
        );
        assert_eq!(shell.app.persistence_error.as_deref(), Some("db locked"));
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::DismissPersistenceError),
        );
        assert!(shell.app.persistence_error.is_none());
    }

    #[test]
    fn store_effects_route_without_runtimes_and_with_a_live_store_runtime() {
        // No runtime wired (ShellState::new): the emitted store effects are
        // simply dropped — zero IO, state still transitions normally.
        let mut plain = ShellState::new(LaunchOptions::default().boot());
        let task_id = plain.app.tasks[0].id.clone();
        let _ = update_shell(
            &mut plain,
            UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
                task_id,
            ))),
        );
        assert_eq!(plain.app.tasks[0].status, app::TaskStatus::Completed);

        // Live store handle (lazy in-memory, opens only when the task runs):
        // routing store effects through it constructs without panicking and
        // app-core transitions stay identical.
        let mut live = ShellState::new(LaunchOptions::default().boot());
        live.store = Some(StoreRuntime::new(StoreOpenTarget::InMemory));
        let task_id = live.app.tasks[0].id.clone();
        let _ = update_shell(
            &mut live,
            UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
                task_id,
            ))),
        );
        assert_eq!(live.app.tasks[0].status, app::TaskStatus::Completed);
    }

    #[test]
    fn clipboard_focus_probe_subscribed_only_while_auto_detect_enabled() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        assert!(
            shell.app.clipboard_suggest_enabled,
            "auto-detect defaults on, so focus probing is subscribed"
        );
        assert!(should_probe_clipboard_on_focus(&shell));
        shell.app.clipboard_suggest_enabled = false;
        assert!(
            !should_probe_clipboard_on_focus(&shell),
            "off releases the focus subscription on the next rebuild"
        );
    }

    #[test]
    fn task_reminder_timer_subscribed_only_while_reminders_enabled() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        assert!(
            !shell.app.task_reminders_enabled,
            "reminders are opt-in, so nothing polls at boot"
        );
        assert!(
            !should_poll_task_reminders(&shell),
            "a disabled toggle subscribes to zero timers"
        );
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::SetTaskRemindersEnabled(true)),
        );
        assert!(
            should_poll_task_reminders(&shell),
            "opting in arms the 30-second reminder timer"
        );
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::SetTaskRemindersEnabled(false)),
        );
        assert!(
            !should_poll_task_reminders(&shell),
            "opting out releases the timer on the next rebuild"
        );
    }

    #[test]
    fn task_reminder_tick_dispatches_notify_effects_without_spawning() {
        // Under cfg(test) `os_notify_task_due` is compiled out, so the real
        // shell transition never spawns `notify-send`; the toast is raised.
        let now = chrono::Local::now().naive_local();
        let due = (now + chrono::Duration::minutes(12))
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string();
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.app.task_reminders_enabled = true;
        shell.app.tasks = vec![app::SpaceTask {
            id: "t-shell".to_owned(),
            title: "Ship the release".to_owned(),
            due_label: String::new(),
            status: app::TaskStatus::Upcoming,
            capture_id: None,
            priority: None,
            updated_at: None,
            due_at: Some(due),
        }];
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::TaskReminderTick));
        let toast = shell.app.toast.clone().expect("global toast raised");
        assert!(toast.text.contains("Task due soon: Ship the release"));
        assert_eq!(shell.app.task_reminders_fired.len(), 1);
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::TaskReminderTick));
        assert_eq!(
            shell.app.task_reminders_fired.len(),
            1,
            "the second tick stays deduplicated"
        );
    }

    #[test]
    fn focus_probe_dispatch_routes_media_effect_and_off_never_advances_seq() {
        // Enabled: the probe effect routes through the media runtime and the
        // probe sequence advances, so the reply will be accepted.
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let task = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Capture(CaptureMessage::ClipboardProbeRequested)),
        );
        assert_eq!(shell.app.clipboard_probe_seq, 1);
        assert!(task.units() > 0, "probe effect produced a runtime task");

        // Disabled: no effect, no task, and the sequence never advances.
        let mut off = ShellState::new(LaunchOptions::default().boot());
        off.app.clipboard_suggest_enabled = false;
        let task = update_shell(
            &mut off,
            UiMessage::App(AppMessage::Capture(CaptureMessage::ClipboardProbeRequested)),
        );
        assert_eq!(off.app.clipboard_probe_seq, 0);
        assert_eq!(task.units(), 0, "disabled probe produces no task");
    }

    #[test]
    fn cursor_subscription_maps_only_idle_cursor_moved_events() {
        let win = WindowId::unique();
        let moved = iced::Event::Mouse(iced::mouse::Event::CursorMoved {
            position: iced::Point::new(120.0, 64.0),
        });
        assert!(matches!(
            pointer_event_message(moved.clone(), iced::event::Status::Ignored, win),
            Some(UiMessage::App(AppMessage::CursorMoved {
                x: 120.0,
                y: 64.0
            }))
        ));
        // A widget-captured move must not double-anchor the menu.
        assert!(pointer_event_message(moved, iced::event::Status::Captured, win).is_none());
        assert!(
            pointer_event_message(
                iced::Event::Mouse(iced::mouse::Event::CursorLeft),
                iced::event::Status::Ignored,
                win,
            )
            .is_none()
        );
    }

    #[test]
    fn pointer_event_message_maps_mouse_back_and_forward() {
        let win = WindowId::unique();
        let back = iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Back));
        let forward = iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
            iced::mouse::Button::Forward,
        ));
        assert!(matches!(
            pointer_event_message(back.clone(), iced::event::Status::Ignored, win),
            Some(UiMessage::MouseNavigate { window, forward: false }) if window == win
        ));
        assert!(matches!(
            pointer_event_message(forward.clone(), iced::event::Status::Ignored, win),
            Some(UiMessage::MouseNavigate { window, forward: true }) if window == win
        ));
        assert!(pointer_event_message(back, iced::event::Status::Captured, win).is_none());
        assert!(pointer_event_message(forward, iced::event::Status::Captured, win).is_none());
    }

    #[test]
    fn cursor_moved_message_flows_into_app_state_anchor() {
        let mut state = app::boot();
        let _ = update(&mut state, AppMessage::CursorMoved { x: 440.0, y: 220.0 });
        assert_eq!(state.cursor_position, (440.0, 220.0));
    }

    #[test]
    fn share_clipboard_text_mirrors_the_core_formatters_for_both_targets() {
        let state = app::boot();
        let capture = state
            .captures
            .iter()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
            .expect("seeded note");
        assert_eq!(
            share_clipboard_text(
                &state,
                &AppMessage::Capture(CaptureMessage::CopyCaptureAs {
                    capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
                    format: app::ShareFormat::Markdown,
                }),
            ),
            Some(app::format_capture_share_text(
                capture,
                app::ShareFormat::Markdown
            ))
        );
        let collection = state
            .collections
            .iter()
            .find(|c| c.id == "col-manual-1")
            .expect("seeded manual collection");
        let members: Vec<app::Capture> = app::captures_in_collection(&state, "col-manual-1")
            .into_iter()
            .cloned()
            .collect();
        assert_eq!(
            share_clipboard_text(
                &state,
                &AppMessage::Capture(CaptureMessage::CopyCollectionAs {
                    collection_id: "col-manual-1".to_owned(),
                    format: app::ShareFormat::Plaintext,
                }),
            ),
            Some(app::format_collection_share_text(
                collection,
                &members,
                app::ShareFormat::Plaintext,
            ))
        );
        // Unknown targets yield None — a stale menu writes nothing.
        assert_eq!(
            share_clipboard_text(
                &state,
                &AppMessage::Capture(CaptureMessage::CopyCaptureAs {
                    capture_id: "nope".to_owned(),
                    format: app::ShareFormat::Plaintext,
                }),
            ),
            None
        );
        assert_eq!(
            share_clipboard_text(
                &state,
                &AppMessage::Capture(CaptureMessage::CopyCollectionAs {
                    collection_id: "nope".to_owned(),
                    format: app::ShareFormat::Markdown,
                }),
            ),
            None
        );
        // Trashed captures copy too (the menu stays available inside Trash).
        let mut trashed = app::boot();
        let id = trashed.captures[0].id.clone();
        app::update(
            &mut trashed,
            AppMessage::Capture(CaptureMessage::TrashCapture(id.clone())),
        );
        let body = share_clipboard_text(
            &trashed,
            &AppMessage::Capture(CaptureMessage::CopyCaptureAs {
                capture_id: id,
                format: app::ShareFormat::Plaintext,
            }),
        );
        assert!(body.is_some_and(|text| text.contains(&trashed.trashed_captures[0].title)));
    }

    #[test]
    fn copy_capture_as_dispatch_writes_clipboard_and_closes_the_menu() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.app.context_menu = Some(app::ContextMenuState {
            target: app::ContextMenuTarget::Capture(
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            ),
            anchor: (10.0, 10.0),
            share_expanded: true,
        });
        let task = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Capture(CaptureMessage::CopyCaptureAs {
                capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
                format: app::ShareFormat::Markdown,
            })),
        );
        assert!(shell.app.context_menu.is_none(), "menu closes after copy");
        assert!(
            task.units() > 0,
            "clipboard write + core effects are dispatched"
        );
    }

    #[test]
    fn shell_hotkey_candidates_follow_saved_bindings_and_ignores_are_inert() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        // Rebind Search to Ctrl+J through the shell routing itself.
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(
                crate::app::HotkeyAction::Search,
            ))),
        );
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: HotkeyCombo {
                    command: true,
                    alt: false,
                    super_key: false,
                    shift: false,
                    key: "j".to_owned(),
                },
            })),
        );
        assert_eq!(shell.app.hotkey_bindings.search.key, "j");
        // The new combo opens Search; the old default is inert.
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: HotkeyCombo {
                    command: true,
                    alt: false,
                    super_key: false,
                    shift: false,
                    key: "j".to_owned(),
                },
            })),
        );
        assert!(shell.app.search_overlay.search_open);
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: HotkeyCombo {
                    command: true,
                    alt: false,
                    super_key: false,
                    shift: false,
                    key: "k".to_owned(),
                },
            })),
        );
        assert!(
            shell.app.search_overlay.search_open,
            "Ctrl+K is no longer bound — toggle must not fire"
        );
        // A lift label that does not match the Essential Key binding is inert.
        let _ = update_shell(&mut shell, UiMessage::KeyReleaseLabel("x".to_owned()));
        assert!(!shell.app.quick_capture_open);
    }

    #[test]
    fn workspace_loaded_boots_the_global_hotkey_runtime_once() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        assert!(!shell.global_hotkey_runtime_started);
        let task = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::WorkspaceLoaded(Err("offline".to_owned()))),
        );
        assert!(
            shell.global_hotkey_runtime_started,
            "a failed load still registers the built-in defaults"
        );
        assert!(task.units() > 0, "the runtime boot task was dispatched");
        assert!(!should_start_global_hotkey_runtime(
            &AppMessage::WorkspaceLoaded(Err("offline".to_owned())),
            true
        ));
        assert!(should_start_global_hotkey_runtime(
            &AppMessage::WorkspaceLoaded(Err("offline".to_owned())),
            false
        ));
        assert!(!should_start_global_hotkey_runtime(
            &AppMessage::ToggleSearch,
            false
        ));
    }

    #[test]
    fn global_hotkey_status_message_updates_the_backend_state() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(
                HotkeyMessage::GlobalHotkeyStatusUpdated(crate::app::GlobalHotkeyStatus {
                    backend: crate::app::GlobalHotkeyBackend::CompositorConfig,
                    detail: Some("niri".to_owned()),
                }),
            )),
        );
        assert_eq!(
            shell.app.global_hotkey_status.summary(),
            "Compositor config · niri"
        );
    }

    #[test]
    fn portal_and_niri_messages_dispatch_hotkey_family_tasks() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let task = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::OpenGlobalShortcutPortal)),
        );
        assert!(task.units() > 0, "portal effect dispatches a runtime task");
        assert_eq!(
            shell.app.global_hotkey_status,
            crate::app::GlobalHotkeyStatus::default()
        );
        // Niri Apply without a live runtime must land as honest feedback in
        // app-core state — never a silent no-op, never a config write.
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::Hotkey(HotkeyMessage::ApplyNiriGlobalHotkeys)),
        );
        let feedback = shell
            .app
            .hotkey_rebind
            .global_hotkey_rebind_feedback
            .clone()
            .expect("apply feedback");
        assert!(feedback.contains("not running"));
    }

    #[test]
    fn reapply_predicate_only_fires_for_native_backend_on_saved_changes() {
        let state = LaunchOptions::default().boot();
        let before = state.global_hotkey_bindings.clone();
        assert!(!should_reapply_global_hotkeys(&before, &state, false));
        let mut state = state;
        state.global_hotkey_status.backend = crate::app::GlobalHotkeyBackend::Native;
        assert!(
            !should_reapply_global_hotkeys(&before, &state, true),
            "unchanged table → no re-register"
        );
        state.global_hotkey_bindings.set(
            crate::app::GlobalHotkeyAction::Search,
            HotkeyCombo {
                command: false,
                super_key: true,
                alt: true,
                shift: false,
                key: "j".to_owned(),
            },
        );
        assert!(should_reapply_global_hotkeys(&before, &state, true));
        state.global_hotkey_status.backend = crate::app::GlobalHotkeyBackend::WaylandPortal;
        assert!(
            !should_reapply_global_hotkeys(&before, &state, true),
            "portal bindings stay user-owned until Configure opens the dialog"
        );
    }

    #[test]
    fn unfocused_ipc_trigger_opens_floating_overlay_instead_of_stealing_focus() {
        let main = iced::window::Id::unique();
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.main_window = Some(main);
        shell.main_window_focused = false;
        let task = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Capture));
        assert!(task.units() > 0, "popup open + capture dispatch tasks");
        assert!(shell.overlay_window.is_some(), "compact popup opens");
        assert!(shell.app.quick_capture_open, "Quick Capture card active");
        assert!(
            shell.app.quick_capture.screen_capturing,
            "screen grab still armed"
        );
        assert_eq!(
            window_title(&shell, shell.overlay_window.expect("overlay")),
            "Essencia Quick Capture",
        );
        assert_eq!(window_title(&shell, main), APP_TITLE);
    }

    #[test]
    fn second_unfocused_trigger_reuses_and_resizes_the_existing_popup() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.main_window = Some(iced::window::Id::unique());
        shell.main_window_focused = false;
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Capture));
        let overlay = shell.overlay_window.expect("capture popup");
        let task = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
        assert!(task.units() > 0, "resize + gain_focus + ToggleSearch tasks");
        assert_eq!(shell.overlay_window, Some(overlay), "popup reused");
        assert!(
            shell.app.search_overlay.search_open,
            "Spotlight card active"
        );
        assert_eq!(window_title(&shell, overlay), "Essencia Search");
    }

    #[test]
    fn focused_trigger_keeps_in_app_modal_behavior_and_never_opens_a_popup() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.main_window = Some(iced::window::Id::unique());
        shell.main_window_focused = true;
        let task = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Voice));
        assert!(task.units() > 0, "focus raise + dictation dispatch tasks");
        assert!(
            shell.overlay_window.is_none(),
            "focused main keeps the in-app modal",
        );
        assert_eq!(
            shell.app.quick_capture.voice_mode,
            VoiceCaptureMode::LongRecording,
            "Voice trigger starts long dictation in-app",
        );
    }

    #[test]
    fn focus_trigger_never_opens_an_overlay() {
        assert_eq!(overlay_kind_for_trigger(TriggerCommand::Focus), None);
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.main_window_focused = false;
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Focus));
        assert!(shell.overlay_window.is_none());
    }

    #[test]
    fn overlay_settings_are_compact_borderless_always_on_top_on_the_grid() {
        let capture = overlay_window_settings(OverlayKind::QuickCapture);
        assert_eq!(capture.size, Size::new(640.0, 400.0));
        let search = overlay_window_settings(OverlayKind::Search);
        assert_eq!(search.size, Size::new(680.0, 480.0));
        for settings in [capture, search] {
            assert!(!settings.decorations, "borderless popup");
            assert!(!settings.resizable, "fixed compact size");
            assert_eq!(settings.level, window::Level::AlwaysOnTop);
            assert!(matches!(settings.position, window::Position::Centered));
            assert!(
                !settings.exit_on_close_request,
                "overlay close is shell-owned, never auto-exits the daemon"
            );
            for dim in [settings.size.width, settings.size.height] {
                assert_eq!(dim % 4.0, 0.0, "window size rides the 4px grid");
            }
        }
        assert!(
            !main_window_settings().exit_on_close_request,
            "MAIN close routes through UiMessage::WindowEvent + iced::exit()"
        );
    }

    #[test]
    fn modal_dismissal_closes_the_overlay_window_and_never_quits() {
        let main = iced::window::Id::unique();
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.main_window = Some(main);
        shell.main_window_focused = false;
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
        assert!(shell.overlay_window.is_some());
        // Esc (CloseOverlay) closes the Spotlight card → the popup closes
        // with it and overlay state clears WITHOUT exiting the daemon.
        let task = update_shell(&mut shell, UiMessage::App(AppMessage::CloseOverlay));
        assert!(!shell.app.search_overlay.search_open);
        assert!(task.units() > 0, "popup close task emitted");
        assert!(shell.overlay_window.is_none(), "overlay state cleared");
        assert!(overlay_should_close(&shell.app));
    }

    #[test]
    fn activating_a_search_hit_closes_the_overlay_and_refocuses_main() {
        let main = iced::window::Id::unique();
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.main_window = Some(main);
        shell.main_window_focused = false;
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
        let overlay = shell.overlay_window.expect("search popup");
        let task = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::OpenSearchResult("hit-1".to_owned())),
        );
        assert!(
            !shell.app.search_overlay.search_open,
            "hit activation closes Spotlight"
        );
        assert!(
            shell.overlay_window.is_none(),
            "popup closed with the modal"
        );
        assert!(
            task.units() > 0,
            "popup close + gain_focus(main) tasks emitted",
        );
        assert_ne!(overlay, main);
    }

    #[test]
    fn per_window_focus_events_track_main_and_abort_holds_only_for_the_holder() {
        let main = iced::window::Id::unique();
        let overlay = iced::window::Id::unique();
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.main_window = Some(main);
        shell.overlay_window = Some(overlay);
        shell.app.quick_capture.voice_mode = VoiceCaptureMode::HoldRecording;
        // With the popup OPEN the capture lives there: the popup IS the
        // holder, so ITS unfocus aborts the in-flight hold recording
        // (per-window stream, gated on the window HOLDING the capture).
        let task = update_shell(
            &mut shell,
            UiMessage::WindowEvent(overlay, WindowEventKind::Unfocused),
        );
        assert!(
            task.units() > 0,
            "popup holds the capture → unfocus releases the hold recording",
        );
        assert_ne!(
            shell.app.quick_capture.voice_mode,
            VoiceCaptureMode::HoldRecording,
            "hold recording released",
        );
        assert!(!shell.main_window_focused, "popup focus never touches main");
        // With the popup gone, the MAIN window is the capture holder again:
        // its unfocus flips the flag AND aborts a freshly promoted hold.
        shell.overlay_window = None;
        shell.main_window_focused = true;
        shell.app.quick_capture.voice_mode = VoiceCaptureMode::HoldRecording;
        let task = update_shell(
            &mut shell,
            UiMessage::WindowEvent(main, WindowEventKind::Unfocused),
        );
        assert!(!shell.main_window_focused);
        assert!(task.units() > 0, "capture-holding window aborts the hold");
        assert_ne!(
            shell.app.quick_capture.voice_mode,
            VoiceCaptureMode::HoldRecording,
            "hold recording released",
        );
        // MAIN regains focus: tracked again + clipboard auto-probe dispatched
        // (toggle defaults ON in `LaunchOptions::boot()` state).
        let task = update_shell(
            &mut shell,
            UiMessage::WindowEvent(main, WindowEventKind::Focused),
        );
        assert!(shell.main_window_focused);
        assert!(
            task.units() > 0,
            "main-window focus triggers clipboard probe"
        );
        // Popup focus changes nothing.
        let task = update_shell(
            &mut shell,
            UiMessage::WindowEvent(overlay, WindowEventKind::Focused),
        );
        assert_eq!(task.units(), 0);
        assert!(shell.main_window_focused, "popup focus does not unset main");
    }

    #[test]
    fn main_window_close_exits_the_daemon_and_overlay_close_only_clears_state() {
        let main = iced::window::Id::unique();
        let overlay = iced::window::Id::unique();
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.main_window = Some(main);
        shell.overlay_window = Some(overlay);
        // CloseRequested is answered with a close task for either window.
        let task = update_shell(
            &mut shell,
            UiMessage::WindowEvent(overlay, WindowEventKind::CloseRequested),
        );
        assert!(task.units() > 0, "overlay close request honored");
        let task = update_shell(
            &mut shell,
            UiMessage::WindowEvent(overlay, WindowEventKind::Closed),
        );
        assert_eq!(task.units(), 0, "overlay Closed must NOT exit the daemon");
        assert!(shell.overlay_window.is_none(), "overlay state cleared");
        assert_eq!(shell.main_window, Some(main), "main window untouched");
        let task = update_shell(
            &mut shell,
            UiMessage::WindowEvent(main, WindowEventKind::Closed),
        );
        assert!(task.units() > 0, "main-window Closed emits the exit task");
    }

    #[test]
    fn overlay_close_predicate_follows_both_modal_dialogs() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        assert!(overlay_should_close(&shell.app), "boot state has no modals");
        shell.app.quick_capture_open = true;
        assert!(!overlay_should_close(&shell.app));
        shell.app.quick_capture_open = false;
        shell.app.search_overlay.search_open = true;
        assert!(!overlay_should_close(&shell.app));
        shell.app.search_overlay.search_open = false;
        assert!(overlay_should_close(&shell.app));
    }

    #[test]
    fn settings_tab_flag_parses_all_tabs_and_selects_settings_view() {
        let cases = [
            ("appearance", SettingsTab::Appearance),
            ("local-ai", SettingsTab::LocalAi),
            ("local-models", SettingsTab::LocalAi),
            ("hotkeys", SettingsTab::Hotkeys),
            ("storage", SettingsTab::Storage),
            ("peer-sync", SettingsTab::PeerSync),
            ("sync", SettingsTab::PeerSync),
            ("about", SettingsTab::About),
        ];
        for (flag, expected) in cases {
            let options = LaunchOptions::parse(args(&["--settings-tab", flag]));
            assert_eq!(options.settings_tab, Some(expected));
            let state = options.boot();
            assert_eq!(state.view, WorkspaceView::Settings);
            assert_eq!(state.settings_tab, Some(expected));
        }
        let invalid = LaunchOptions::parse(args(&["--settings-tab", "bogus"]));
        assert_eq!(invalid.settings_tab, None);
    }

    #[test]
    fn mascot_tick_advances_only_when_visible_focused_and_motion_enabled() {
        let mut app = LaunchOptions::default().boot();
        app.view = WorkspaceView::Trash;
        app.trashed_captures.clear();
        let mut shell = ShellState::new(app);
        assert!(shell.window_focused);
        assert!(shell.mascot_visible());

        let _ = update_shell(&mut shell, UiMessage::MascotTick);
        assert_eq!(shell.mascot_frame, 1);
        let _ = update_shell(&mut shell, UiMessage::MascotTick);
        assert_eq!(shell.mascot_frame, 2);
        let _ = update_shell(&mut shell, UiMessage::MascotTick);
        assert_eq!(shell.mascot_frame, 0);

        // View change resets mascot frame to 0.
        let _ = update_shell(&mut shell, UiMessage::MascotTick);
        assert_eq!(shell.mascot_frame, 1);
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::SelectNav(WorkspaceView::Library)),
        );
        assert_eq!(shell.mascot_frame, 0);

        // Reduced motion forces frame 0.
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::SelectNav(WorkspaceView::Trash)),
        );
        shell.app.reduced_motion = true;
        let _ = update_shell(&mut shell, UiMessage::MascotTick);
        assert_eq!(shell.mascot_frame, 0);

        // Unfocused window pauses mascot tick and resets frame.
        shell.app.reduced_motion = false;
        let main = WindowId::unique();
        shell.main_window = Some(main);
        let _ = update_shell(
            &mut shell,
            UiMessage::WindowEvent(main, WindowEventKind::Unfocused),
        );
        assert!(!shell.window_focused);
        let _ = update_shell(&mut shell, UiMessage::MascotTick);
        assert_eq!(shell.mascot_frame, 0);
    }

    #[test]
    fn pending_select_id_applies_after_workspace_loaded() {
        let mut capture = app::boot().captures[0].clone();
        capture.id = "cap-loaded-1".to_owned();
        let options = LaunchOptions::parse(args(&["--select", "cap-loaded-1"]));
        let mut shell = ShellState::with_live_runtimes(options.boot(), &options);
        let mut loaded = sample_store_data(ThemeMode::Light, SidebarMode::Docked, false);
        loaded.captures.push(capture);
        let _ = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::WorkspaceLoaded(Ok(loaded))),
        );
        assert_eq!(
            shell.app.selected_capture.as_deref(),
            Some("cap-loaded-1"),
            "pending --select id must apply once WorkspaceLoaded arrives"
        );
    }
}
