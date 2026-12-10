//! Layer 2 — Iced 0.14 UI shell.
//!
//! Depends on [`crate::app`] and `iced` only. This layer must never import
//! `crate::database`, `crate::integrations`, or `crate::services`.

pub mod components;
pub mod keyboard;
pub mod motion;
pub mod theme;
pub mod views;

use crate::app::{
    self, APP_TITLE, AiRuntime, AppEffect, AppMessage, AppState, IpcServer, McpRuntime,
    QuickCaptureField, SidebarMode, StoreOpenTarget, StoreRuntime, ThemeMode, TriggerCommand,
    VoiceCaptureMode, WorkspaceView, default_ipc_socket_path, trigger_to_app_message,
};
use crate::ui::keyboard::keyboard_event_to_message;
use crate::ui::motion::{MotionState, is_active_pulse};
use iced::Element;
use iced::Task;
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
                            "open-essential: --view expects \
                             for-you|library|collections|search|settings"
                        )
                    }
                },
                "--overlay" => match args.next().as_deref().and_then(Self::parse_overlay) {
                    Some(overlay) => options.overlay = overlay,
                    None => {
                        eprintln!("open-essential: --overlay expects quick-capture|search")
                    }
                },
                "--query" => match args.next() {
                    Some(value) => options.query = value,
                    None => eprintln!("open-essential: --query expects a search text value"),
                },
                "--select" => match args.next().filter(|value| !value.trim().is_empty()) {
                    Some(value) => options.selected_capture = Some(value),
                    None => eprintln!("open-essential: --select expects a capture id"),
                },
                "--no-motion" => options.no_motion = true,
                "--db" => match args.next().filter(|value| !value.trim().is_empty()) {
                    Some(value) => options.db_path = Some(value),
                    None => eprintln!("open-essential: --db expects a database file path"),
                },
                "--memory" => options.memory = true,
                "--trigger" | "-t" => {
                    match args.next().as_deref().and_then(TriggerCommand::parse_str) {
                        Some(cmd) => options.trigger = Some(cmd),
                        None => eprintln!(
                            "open-essential: --trigger expects capture|voice|search|focus"
                        ),
                    }
                }
                "--new-instance" => options.new_instance = true,
                other => eprintln!("open-essential: ignoring unknown argument '{other}'"),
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
        match self.overlay {
            LaunchOverlay::None => {}
            LaunchOverlay::QuickCapture => state.quick_capture_open = true,
            LaunchOverlay::Search => state.search_open = true,
        }
        if !self.query.is_empty() {
            state.search_query = self.query.clone();
        }
        if let Some(capture_id) = &self.selected_capture {
            app::update(&mut state, AppMessage::SelectCapture(capture_id.clone()));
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
    state_after.search_open && (query_changed || index_before != state_after.search_selected_index)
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
    if !state_after.search_open {
        return false;
    }
    let opened = !open_before;
    let cleared_to_empty =
        !query_before.trim().is_empty() && state_after.search_query.trim().is_empty();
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
    /// Optional opaque live Essential MCP runtime (`None` in pure unit tests).
    mcp: Option<McpRuntime>,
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
    /// (`$XDG_RUNTIME_DIR/open-essential.sock`, OS data-dir fallback).
    /// Zero-IO on construction: env resolution only.
    pub ipc_socket_path: std::path::PathBuf,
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
            mcp: None,
            store: None,
            ai_runtime: AiRuntime::new(),
            cli: LaunchOptions::default(),
            essential_hold_seq: 0,
            essential_key_down: false,
            essential_promoted_to_hold: false,
            ipc_socket_path: default_ipc_socket_path(),
        }
    }

    /// Wrap `app` with the live OS-keyring-backed Essential MCP runtime
    /// and the local [`StoreRuntime`] opened for `options.store_target()`.
    pub fn with_live_runtimes(app: AppState, options: &LaunchOptions) -> Self {
        let mut shell = Self::new(app);
        shell.cli = options.clone();
        match McpRuntime::new_default() {
            Ok(runtime) => shell.mcp = Some(runtime),
            Err(err) => {
                tracing::warn!(%err, "Essential MCP runtime unavailable on boot");
            }
        }
        shell.store = Some(StoreRuntime::new(options.store_target()));
        shell
    }

    /// Wrap `app` with the live OS-keyring-backed Essential MCP runtime enabled.
    pub fn with_live_mcp(app: AppState) -> Self {
        let mut shell = Self::new(app);
        match McpRuntime::new_default() {
            Ok(runtime) => shell.mcp = Some(runtime),
            Err(err) => {
                tracing::warn!(%err, "Essential MCP runtime unavailable on boot");
            }
        }
        shell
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
    /// Essential Key (`Ctrl/Cmd+N`) press: arms the hold timer and resolves
    /// into a tap or a promoted hold on release.
    EssentialKeyPressed,
    /// Essential Key release: tap (< threshold) opens the text capture bar,
    /// hold (>= threshold) finishes the hold recording.
    EssentialKeyReleased,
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
            && !state.search_open
            && !state.quick_capture_open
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
        shell.mcp.as_ref(),
        shell.store.as_ref(),
        &shell.ai_runtime,
        ui_task.map(UiMessage::App),
        effects,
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

/// True while opening Settings must immediately probe hardware & preset
/// installs: the shell dispatches a follow-up `AiRefreshManagedStatus`
/// exactly when a `SelectNav(WorkspaceView::Settings)` lands while the live
/// managed-AI status snapshot is still unknown. Pure and testable.
pub fn should_probe_managed_status(message: &AppMessage, state: &AppState) -> bool {
    matches!(message, AppMessage::SelectNav(WorkspaceView::Settings))
        && state.managed_ai_status.is_none()
}

/// True exactly while the shell must subscribe to `iced::window::frames()`:
/// a spring is still converging OR a live pulse needs per-frame polling
/// (voice recording telemetry / AI-processing cue) AND reduced motion is
/// off. Settled, pulse-idle or reduced-motion shells subscribe to nothing
/// but the keyboard (0% idle CPU).
pub fn should_request_frames(shell: &ShellState) -> bool {
    (shell.motion.is_animating() || is_active_pulse(&shell.app)) && !shell.app.reduced_motion
}

/// Runs the Iced application with default launch options (Light theme,
/// For-you view). Kept for compatibility with the Phase 1 entry point.
pub fn run() -> iced::Result {
    run_with_options(LaunchOptions::default())
}

/// Root view mapped into shell messages: the `fn` item (rather than a
/// closure) keeps the output lifetime general over every `&ShellState`
/// borrow, which `iced::application`'s `ViewFn` requires.
fn root_mapped(shell: &ShellState) -> Element<'_, UiMessage> {
    views::root_with_motion(&shell.app, &shell.motion).map(UiMessage::App)
}

/// Runs the Iced application with explicit launch options: the bundled OFL
/// fonts are registered, the token-derived theme is wired to state, keyboard
/// shortcuts (`Esc`, `Ctrl/Cmd+K`, `Ctrl/Cmd+N`, `Ctrl/Cmd+B`) drive overlays
/// and the sidebar layout, spring frames are subscribed only while
/// [`should_request_frames`] holds, and Geist stays the default family.
pub fn run_with_options(options: LaunchOptions) -> iced::Result {
    let mut app = iced::application(
        move || {
            let shell = ShellState::with_live_runtimes(options.boot(), &options);
            let mut boot_tasks = vec![options.boot_task().map(UiMessage::App)];
            if let Some(mcp) = shell.mcp.clone() {
                boot_tasks.push(Task::perform(mcp.boot_auto_sync(), |opt| {
                    opt.map_or(UiMessage::Noop, UiMessage::App)
                }));
            }
            if let Some(store) = shell.store.clone() {
                boot_tasks.push(Task::perform(store.boot_load(), UiMessage::App));
            }
            if let Some(cmd) = options.trigger {
                // No running instance handled `--trigger`, so this fresh
                // window runs it on startup through the same IPC path.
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
    .theme(|shell: &ShellState| theme::theme_for(shell.app.theme))
    .title(APP_TITLE);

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
/// `Ctrl/Cmd+V` pastes the clipboard into the open Essential bar,
/// `Ctrl/Cmd+B` flips the sidebar Dock/Undock state, `Ctrl/Cmd+1/2/3`
/// navigate For you/Library/Collections, and `Ctrl/Cmd+,` opens Settings.
/// While Search is open, `↑`/`↓`/`Enter` drive the result cursor
/// ([`search_nav_message`]); while it is closed those keys flow through
/// untouched. `Tab`/`Shift+Tab` map to the Quick Capture field cycle
/// ([`quick_capture_tab_message`]) — dropped in [`update`] unless Quick
/// Capture is open, so native focus traversal is never hijacked elsewhere.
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
    subscriptions.push(iced::event::listen_with(|event, status, _window| {
        cursor_moved_message(event, status).map(UiMessage::App)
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
    subscriptions.push(
        iced::Subscription::run_with(shell.ipc_socket_path.clone(), ipc_trigger_stream)
            .map(UiMessage::IpcTrigger),
    );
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

/// Streams UI messages for the app-core cursor anchor: an idle
/// `mouse::Event::CursorMoved` becomes [`AppMessage::CursorMoved`] so a later
/// right-press can anchor the context menu at the pointer. Events a widget
/// already captured are ignored (they flow through that widget instead), and
/// every other event maps to `None`. Pure — unit-tested without a window.
fn cursor_moved_message(event: iced::Event, status: iced::event::Status) -> Option<AppMessage> {
    match event {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position })
            if status == iced::event::Status::Ignored =>
        {
            Some(AppMessage::CursorMoved {
                x: position.x,
                y: position.y,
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
/// while the matching overlay is closed the mapped messages are dropped before
/// touching app state — the focused widget still receives its own key event
/// normally, so nothing is ever swallowed.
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
        AppMessage::CopyCaptureAs { capture_id, format } => state
            .captures
            .iter()
            .chain(state.trashed_captures.iter())
            .find(|capture| capture.id == *capture_id)
            .map(|capture| app::format_capture_share_text(capture, *format)),
        AppMessage::CopyCollectionAs {
            collection_id,
            format,
        } => {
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

fn update_app(state: &mut AppState, message: AppMessage) -> (Task<AppMessage>, Vec<AppEffect>) {
    // Copy-to-clipboard is executed by the shell (the core transition is a
    // deliberate no-op): iced text is not mouse-selectable, so this is the
    // only way users can lift error strings out of banners.
    if let AppMessage::CopyToClipboard(text) = message {
        return (iced::clipboard::write(text), Vec::new());
    }
    // Slice 3: the Share submenu's Copy as Plaintext / Markdown is formatted
    // by the pure core and written here — capture BEFORE the core transition
    // mutates state (the copy messages close the menu but leave lists intact).
    let share_copy = share_clipboard_text(state, &message);
    if !state.search_open
        && matches!(
            message,
            AppMessage::SearchMoveSelection(_) | AppMessage::SearchActivateSelected
        )
    {
        return (Task::none(), Vec::new());
    }
    if !state.quick_capture_open && matches!(message, AppMessage::QuickCaptureCycleField { .. }) {
        return (Task::none(), Vec::new());
    }
    let open_before = state.search_open;
    let capture_before = state.quick_capture_open;
    let query_before = state.search_query.clone();
    let index_before = state.search_selected_index;
    let query_changed = matches!(message, AppMessage::SearchQueryChanged(_));
    let field_cycled = matches!(message, AppMessage::QuickCaptureCycleField { .. });
    let effects = crate::app::update_with_effects(state, message);

    let mut tasks: Vec<Task<AppMessage>> = Vec::new();
    if let Some(text) = share_copy {
        tasks.push(iced::clipboard::write(text));
    }
    if let Some(target) = focus_target(open_before, capture_before, &query_before, state) {
        tasks.push(focus_task_for(target));
    }
    if field_cycled && state.quick_capture_open {
        tasks.push(quick_capture_field_focus_task(state.quick_capture_field));
    }
    if search_scroll_follow_needed(index_before, query_changed, state) {
        let query = state.search_query.trim();
        let total =
            app::search_captures(state, query).len() + app::search_tasks(state, query).len();
        tasks.push(search_scroll_snap_task(search_scroll_ratio(
            state.search_selected_index,
            total,
        )));
    }
    (Task::batch(tasks), effects)
}

fn batch_effects(
    mcp: Option<&McpRuntime>,
    store: Option<&StoreRuntime>,
    ai: &AiRuntime,
    ui_task: Task<UiMessage>,
    effects: Vec<AppEffect>,
    start_loopback: bool,
) -> Task<UiMessage> {
    let mut tasks = vec![ui_task];
    if let Some(runtime) = mcp {
        if start_loopback {
            let rt = runtime.clone();
            tasks.push(Task::perform(rt.await_loopback(), |opt| {
                opt.map_or(UiMessage::Noop, UiMessage::App)
            }));
        }
        for effect in effects.iter().filter(|effect| effect.is_mcp()) {
            let rt = runtime.clone();
            tasks.push(Task::perform(rt.execute(effect.clone()), UiMessage::App));
        }
    }
    if let Some(runtime) = store {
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
    Task::batch(tasks)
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
        UiMessage::IpcTrigger(cmd) => {
            // A global desktop hotkey fired from an external `--trigger`
            // process: raise/focus the existing window (Wayland compositors
            // only honor focus requests from the app itself), then dispatch
            // the mapped core transition, if any.
            let focus = iced::window::oldest().and_then(iced::window::gain_focus::<UiMessage>);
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
            if shell.app.ai_download_active.is_some()
                && let Some((label, fraction)) = shell.ai_runtime.live_download_progress()
            {
                shell.app.ai_download_active = Some((label, fraction));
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
        UiMessage::EssentialKeyPressed => {
            // Arm the hold timer for THIS press; the release resolves the
            // gesture either way, and the threshold only promotes while the
            // same press is still held (`seq` guards stale timer replies).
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
        UiMessage::EssentialKeyHoldThreshold(seq) => {
            if shell.essential_key_down
                && seq == shell.essential_hold_seq
                && !shell.essential_promoted_to_hold
            {
                shell.essential_promoted_to_hold = true;
                dispatch_app(shell, AppMessage::EssentialKeyHoldVoiceStart)
            } else {
                Task::none()
            }
        }
        UiMessage::EssentialKeyReleased => {
            if !shell.essential_key_down {
                // Plain `n` typed into an input: no gesture was armed.
                return Task::none();
            }
            shell.essential_key_down = false;
            if shell.essential_promoted_to_hold {
                shell.essential_promoted_to_hold = false;
                dispatch_app(shell, AppMessage::EssentialKeyHoldVoiceRelease)
            } else if shell.app.quick_capture_open
                && shell.app.quick_capture.voice_mode == VoiceCaptureMode::Idle
            {
                // Tap toggle: a second tap closes an open Idle text bar.
                dispatch_app(shell, AppMessage::CloseOverlay)
            } else {
                dispatch_app(shell, AppMessage::EssentialKeyTapText)
            }
        }
        UiMessage::WindowUnfocused => {
            if shell.essential_key_down
                || shell.app.quick_capture.voice_mode == VoiceCaptureMode::HoldRecording
            {
                shell.essential_key_down = false;
                shell.essential_promoted_to_hold = false;
                dispatch_app(shell, AppMessage::EssentialKeyHoldVoiceRelease)
            } else {
                Task::none()
            }
        }
        UiMessage::ClipboardPasteHotkey => {
            if shell.app.quick_capture_open {
                dispatch_app(shell, AppMessage::QuickCapturePasteClipboard)
            } else {
                Task::none()
            }
        }
        UiMessage::App(message) => {
            let start_loopback = matches!(
                message,
                AppMessage::McpOAuthStarted {
                    loopback_active: true,
                    ..
                }
            );
            let workspace_loaded_ok = matches!(message, AppMessage::WorkspaceLoaded(Ok(_)));
            // Captured BEFORE the message moves into the core update: opening
            // Settings with an unknown managed status probes hardware & preset
            // installs immediately instead of waiting for a manual Refresh.
            let probe_managed_status = should_probe_managed_status(&message, &shell.app);
            let (ui_task, effects) = update_app(&mut shell.app, message);
            if workspace_loaded_ok && (shell.cli.dark || shell.cli.no_motion) {
                // Session-only CLI overrides beat the persisted preferences
                // loaded from the store, without touching what is saved.
                if shell.cli.dark {
                    shell.app.theme = ThemeMode::dark_tier(shell.app.extra_dark_preferred);
                }
                if shell.cli.no_motion {
                    shell.app.reduced_motion = true;
                }
            }
            // Resync after any override; reduced motion snaps so the boot
            // load never plays an intro animation.
            shell.motion.sync_targets(&shell.app);
            let task = batch_effects(
                shell.mcp.as_ref(),
                shell.store.as_ref(),
                &shell.ai_runtime,
                ui_task.map(UiMessage::App),
                effects,
                start_loopback,
            );
            if probe_managed_status {
                Task::batch(vec![
                    task,
                    dispatch_app(shell, AppMessage::AiRefreshManagedStatus),
                ])
            } else {
                task
            }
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
        assert!(shell.app.search_open);
        shell.app.search_query = "held".to_owned();
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
        assert!(shell.app.search_open, "an open Spotlight stays untouched");
        assert_eq!(shell.app.search_query, "held");
    }

    #[test]
    fn ipc_trigger_focus_changes_no_app_state() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Focus));
        assert!(!shell.app.quick_capture_open);
        assert!(!shell.app.search_open);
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
        assert!(!qc.boot().search_open);

        let search = LaunchOptions::parse(args(&["--dark", "--overlay", "search"]));
        assert_eq!(search.overlay, LaunchOverlay::Search);
        assert!(search.boot().search_open);
        assert!(!search.boot().quick_capture_open);
        assert!(search.boot().search_query.is_empty());
    }

    #[test]
    fn query_flag_prefills_the_search_dialog_on_boot() {
        let expanded = LaunchOptions::parse(args(&["--overlay", "search", "--query", "launch"]));
        assert_eq!(expanded.query, "launch");
        let state = expanded.boot();
        assert!(state.search_open);
        assert_eq!(state.search_query, "launch");
    }

    #[test]
    fn query_flag_without_value_or_unknown_args_keep_defaults() {
        let missing = LaunchOptions::parse(args(&["--query"]));
        assert_eq!(missing, LaunchOptions::default());
        assert!(missing.boot().search_query.is_empty());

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
        let open_before = state.search_open;
        let query_before = state.search_query.clone();
        let _ = update(&mut state, AppMessage::ToggleSearch);
        assert!(state.search_open);
        assert!(search_should_refocus(open_before, &query_before, &state));

        // Ordinary typing while open never refocuses (caret stays put).
        let open_before = state.search_open;
        let query_before = state.search_query.clone();
        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("launch".to_owned()),
        );
        assert!(state.search_open);
        assert!(!search_should_refocus(open_before, &query_before, &state));

        // More typing ("launch" → "launch pad") also never refocuses.
        let open_before = state.search_open;
        let query_before = state.search_query.clone();
        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("launch pad".to_owned()),
        );
        assert!(!search_should_refocus(open_before, &query_before, &state));

        // Clear inside Search (query → empty while open) refocuses.
        let open_before = state.search_open;
        let query_before = state.search_query.clone();
        let _ = update(&mut state, AppMessage::SearchQueryChanged(String::new()));
        assert!(state.search_open);
        assert!(search_should_refocus(open_before, &query_before, &state));

        // Closing paths never refocus: ToggleSearch close, ESC, result open.
        let open_before = state.search_open;
        let query_before = state.search_query.clone();
        let _ = update(&mut state, AppMessage::ToggleSearch);
        assert!(!state.search_open);
        assert!(!search_should_refocus(open_before, &query_before, &state));

        let _ = update(&mut state, AppMessage::ToggleSearch);
        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("note".to_owned()),
        );
        let open_before = state.search_open;
        let query_before = state.search_query.clone();
        let _ = update(&mut state, AppMessage::CloseOverlay);
        assert!(!search_should_refocus(open_before, &query_before, &state));

        let _ = update(&mut state, AppMessage::ToggleSearch);
        let _ = update(
            &mut state,
            AppMessage::SearchQueryChanged("note".to_owned()),
        );
        let open_before = state.search_open;
        let query_before = state.search_query.clone();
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
        let _ = update(&mut state, AppMessage::ToggleQuickCapture);
        assert!(state.quick_capture_open);
        assert_eq!(
            focus_target(false, false, "", &state),
            Some(FocusTarget::QuickCapture),
            "opening Quick Capture must focus TITLE"
        );

        // Typing inside the drawer never refocuses (caret stays put).
        let _ = update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Idea".to_owned()),
        );
        assert_eq!(
            focus_target(false, true, "", &state),
            None,
            "typing must never steal focus back to TITLE"
        );

        // Closing dispatches nothing.
        let _ = update(&mut state, AppMessage::ToggleQuickCapture);
        assert!(!state.quick_capture_open);
        assert_eq!(focus_target(false, true, "", &state), None);

        // Switching from Search to Quick Capture refocuses onto TITLE.
        let mut state = LaunchOptions::default().boot();
        let _ = update(&mut state, AppMessage::ToggleSearch);
        let _ = update(&mut state, AppMessage::ToggleQuickCapture);
        assert!(state.quick_capture_open && !state.search_open);
        assert_eq!(
            focus_target(true, false, "", &state),
            Some(FocusTarget::QuickCapture)
        );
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

        // Combines with every other flag and never records pending changes.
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
        assert!(state.search_open);
        assert_eq!(state.search_query, "voice");
        assert!(state.pending_changes.is_empty());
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
    fn update_shell_forwards_app_messages_and_syncs_every_spring() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleSearch));
        assert!(shell.app.search_open);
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
            UiMessage::App(AppMessage::ToggleTaskComplete(task_id.clone())),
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
        let _ = update(&mut capturing, AppMessage::ToggleQuickCapture);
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
        assert!(shell.mcp.is_none(), "new() must not build the MCP runtime");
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
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleLongVoice));
        assert_eq!(
            shell.app.quick_capture.voice_mode,
            VoiceCaptureMode::LongRecording
        );
        assert!(shell.app.quick_capture_open);
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleLongVoice));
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
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleLongVoice));
        assert!(is_active_pulse(&shell.app));
        assert!(should_request_frames(&shell));
        let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleLongVoice));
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
        shell.app.ai_download_active = Some(("gemma-4-e2b-q4.gguf".to_owned(), 0.0));
        assert!(is_active_pulse(&shell.app));
        assert!(should_request_frames(&shell));
        // A frame polls the live download headlessly: the supervisor is not
        // actually downloading, so the poll yields `None` and the last known
        // `(label, fraction)` pair survives the tick.
        let _ = update_shell(&mut shell, UiMessage::Frame(Instant::now()));
        assert_eq!(
            shell.app.ai_download_active,
            Some(("gemma-4-e2b-q4.gguf".to_owned(), 0.0))
        );
        // Once the download finishes the pulse self-releases to 0% idle CPU.
        shell.app.ai_download_active = None;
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
        assert!(shell.app.managed_ai_status.is_none());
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
            UiMessage::App(AppMessage::AiRefreshManagedStatus),
        );
        assert_eq!(shell.app.view, WorkspaceView::Settings);
    }

    fn sample_store_data(
        theme: ThemeMode,
        sidebar_mode: SidebarMode,
        reduced_motion: bool,
    ) -> Box<LocalWorkspaceData> {
        Box::new(LocalWorkspaceData {
            captures: Vec::new(),
            tasks: Vec::new(),
            events: Vec::new(),
            collections: Vec::new(),
            trashed_captures: Vec::new(),
            clipboard_preview: Some(ClipboardPreview {
                text: "copied snippet".to_owned(),
                source_label: "Clipboard · store".to_owned(),
            }),
            theme,
            extra_dark_preferred: theme == ThemeMode::ExtraDark,
            sidebar_mode,
            reduced_motion,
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
            UiMessage::App(AppMessage::ToggleTaskComplete(task_id)),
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
            UiMessage::App(AppMessage::ToggleTaskComplete(task_id)),
        );
        assert_eq!(live.app.tasks[0].status, app::TaskStatus::Completed);
    }

    #[test]
    fn cursor_subscription_maps_only_idle_cursor_moved_events() {
        let moved = iced::Event::Mouse(iced::mouse::Event::CursorMoved {
            position: iced::Point::new(120.0, 64.0),
        });
        assert_eq!(
            cursor_moved_message(moved.clone(), iced::event::Status::Ignored),
            Some(AppMessage::CursorMoved { x: 120.0, y: 64.0 })
        );
        // A widget-captured move must not double-anchor the menu.
        assert_eq!(
            cursor_moved_message(moved, iced::event::Status::Captured),
            None
        );
        assert_eq!(
            cursor_moved_message(
                iced::Event::Mouse(iced::mouse::Event::CursorLeft),
                iced::event::Status::Ignored,
            ),
            None
        );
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
            .find(|c| c.id == "cap-note-1")
            .expect("seeded note");
        assert_eq!(
            share_clipboard_text(
                &state,
                &AppMessage::CopyCaptureAs {
                    capture_id: "cap-note-1".to_owned(),
                    format: app::ShareFormat::Markdown,
                },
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
                &AppMessage::CopyCollectionAs {
                    collection_id: "col-manual-1".to_owned(),
                    format: app::ShareFormat::Plaintext,
                },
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
                &AppMessage::CopyCaptureAs {
                    capture_id: "nope".to_owned(),
                    format: app::ShareFormat::Plaintext,
                },
            ),
            None
        );
        assert_eq!(
            share_clipboard_text(
                &state,
                &AppMessage::CopyCollectionAs {
                    collection_id: "nope".to_owned(),
                    format: app::ShareFormat::Markdown,
                },
            ),
            None
        );
        // Trashed captures copy too (the menu stays available inside Trash).
        let mut trashed = app::boot();
        let id = trashed.captures[0].id.clone();
        app::update(&mut trashed, AppMessage::TrashCapture(id.clone()));
        let body = share_clipboard_text(
            &trashed,
            &AppMessage::CopyCaptureAs {
                capture_id: id,
                format: app::ShareFormat::Plaintext,
            },
        );
        assert!(body.is_some_and(|text| text.contains(&trashed.trashed_captures[0].title)));
    }

    #[test]
    fn copy_capture_as_dispatch_writes_clipboard_and_closes_the_menu() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.app.context_menu = Some(app::ContextMenuState {
            target: app::ContextMenuTarget::Capture("cap-note-1".to_owned()),
            anchor: (10.0, 10.0),
            share_expanded: true,
        });
        let task = update_shell(
            &mut shell,
            UiMessage::App(AppMessage::CopyCaptureAs {
                capture_id: "cap-note-1".to_owned(),
                format: app::ShareFormat::Markdown,
            }),
        );
        assert!(shell.app.context_menu.is_none(), "menu closes after copy");
        assert!(
            task.units() > 0,
            "clipboard write + core effects are dispatched"
        );
    }
}
