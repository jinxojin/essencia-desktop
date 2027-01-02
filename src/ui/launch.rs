//! Command-line launch options and initial boot helpers for the desktop shell.

use crate::app::{
    self, AppMessage, AppState, CaptureMessage, SettingsTab, StoreOpenTarget, ThemeMode,
    TriggerCommand, WorkspaceView,
};
use iced::Task;

use super::{focus_quick_capture_task, focus_search_task};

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
            "local-ai" | "local-models" => Some(SettingsTab::LocalModels),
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
