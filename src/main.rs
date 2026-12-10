//! Entry point: parses launch flags (`--dark`, `--view <dest>`,
//! `--trigger <capture|voice|search|focus>`, `--new-instance`), installs
//! tracing (env-filter), forwards triggers to an existing single-instance
//! shell over Unix socket IPC when present, and otherwise runs the Iced shell.

use open_essential::app::WorkspaceView;
use open_essential::app::ipc_runtime::{TriggerCommand, default_ipc_socket_path, send_trigger};
use open_essential::ui::{LaunchOptions, LaunchOverlay};
use tracing_subscriber::EnvFilter;

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let options = LaunchOptions::parse(std::env::args().skip(1));
    let socket_path = default_ipc_socket_path();

    if let Some(cmd) = options.trigger {
        if send_trigger(&socket_path, cmd).is_ok() {
            tracing::info!(
                trigger = cmd.as_wire(),
                "Triggered running Open Essential instance"
            );
            return Ok(());
        }
        tracing::info!(
            trigger = cmd.as_wire(),
            "No running instance found — booting Open Essential with trigger"
        );
    } else if !options.new_instance
        && options.view == WorkspaceView::ForYou
        && options.overlay == LaunchOverlay::None
        && send_trigger(&socket_path, TriggerCommand::Focus).is_ok()
    {
        tracing::info!("Focused running Open Essential instance");
        return Ok(());
    }

    tracing::info!(dark = options.dark, view = ?options.view, "Open Essential starting");

    open_essential::ui::run_with_options(options)
}
