//! Window settings, overlay lifecycle, application boot, and event subscriptions.

use crate::app::ipc_runtime::next_hotkey_trigger;
use crate::app::{APP_TITLE, AppMessage, AppState, IpcServer, TriggerCommand};
use crate::ui::keyboard::keyboard_event_to_message;
use crate::ui::theme;
use iced::window::{self, Id as WindowId, Settings as WindowSettings};
use iced::{Element, Size, Task};
use std::time::{Duration, Instant};

use super::launch::LaunchOptions;
use super::shell::{
    ShellState, UiMessage, should_poll_live_timer, should_poll_task_reminders,
    should_request_frames, should_track_sidebar_hover,
};
use super::update::update_shell;
use crate::ui::motion;
use crate::ui::views;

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
pub(super) fn root_mapped(shell: &ShellState, window: WindowId) -> Element<'_, UiMessage> {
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
pub(super) fn subscription(shell: &ShellState) -> iced::Subscription<UiMessage> {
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
    // Reduced-motion live poll (ADR-0111 parity): frames() is gated off,
    // but an active meeting recording or in-flight AI job still needs its
    // meter/clock/badge to advance — one honest 200 ms timer, nothing more.
    if should_poll_live_timer(shell) {
        subscriptions.push(
            iced::time::every(Duration::from_millis(200)).map(|_| UiMessage::Frame(Instant::now())),
        );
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
pub(super) fn ipc_trigger_stream(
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
pub(super) fn hotkey_trigger_stream() -> impl iced::futures::Stream<Item = TriggerCommand> + use<> {
    iced::futures::stream::unfold((), |()| async move {
        next_hotkey_trigger().await.map(|cmd| (cmd, ()))
    })
}

/// Streams UI messages for idle pointer events: `CursorMoved` becomes
/// [`AppMessage::CursorMoved`] so a later right-press can anchor the context
/// menu at the pointer, and mouse `Back`/`Forward` side buttons become
/// [`UiMessage::MouseNavigate`]. Events a widget already captured are ignored.
pub(super) fn pointer_event_message(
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
