//! Entry point: parses launch flags (`--dark`, `--view <dest>`), installs
//! tracing (env-filter), and runs the Iced shell.

use open_essential::ui::LaunchOptions;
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
    tracing::info!(dark = options.dark, view = ?options.view, "Open Essential starting");

    open_essential::ui::run_with_options(options)
}
