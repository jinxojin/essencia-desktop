//! Wayland/X11/desktop screenshot adapter.
//!
//! `capture_screen` resolves the destination to an absolute path, ensures
//! its parent directory exists, then tries the platform's screenshot tools
//! in priority order (Niri first when its socket is exposed, then Grim,
//! Spectacle, and GNOME Shell). The backend plan and command lines are pure
//! functions so they can be unit-tested without a display server.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::process::Command;

/// How long to wait for Niri's asynchronous screenshot file write.
const NIRI_WRITE_TIMEOUT: Duration = Duration::from_millis(1_500);
/// Poll interval while waiting for the screenshot file to appear.
const FILE_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// A screenshot-capable backend tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenshotBackend {
    /// Niri wayland compositor (`niri msg action screenshot-screen`).
    Niri,
    /// Wayland grim (`grim`).
    Grim,
    /// KDE Spectacle CLI (`spectacle`).
    Spectacle,
    /// GNOME Shell screenshot tool (`gnome-screenshot`).
    GnomeScreenshot,
    /// macOS `screencapture`.
    Screencapture,
}

/// Any failure surfaced by the screenshot adapter.
#[derive(Debug)]
pub enum ScreenshotError {
    /// The current OS has no supported screenshot backend.
    UnsupportedPlatform,
    /// Every candidate command failed or produced no file.
    CommandFailed(String),
    /// Preparing the destination path failed.
    Io(std::io::Error),
}

impl fmt::Display for ScreenshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScreenshotError::UnsupportedPlatform => {
                write!(f, "no screenshot backend supported on this platform")
            }
            ScreenshotError::CommandFailed(message) => {
                write!(f, "screenshot command failed: {message}")
            }
            ScreenshotError::Io(err) => write!(f, "screenshot path error: {err}"),
        }
    }
}

impl std::error::Error for ScreenshotError {}

impl From<std::io::Error> for ScreenshotError {
    fn from(err: std::io::Error) -> Self {
        ScreenshotError::Io(err)
    }
}

/// Pure, unit-testable backend priority list for one OS.
///
/// On Linux Niri runs first only when `NIRI_SOCKET` is present; otherwise
/// Grim → Spectacle → GNOME Shell. macOS uses `screencapture`; every other
/// OS yields an empty plan (unsupported).
pub fn backend_plan(os: &str, niri_socket_present: bool) -> Vec<ScreenshotBackend> {
    match os {
        "linux" => {
            let mut plan = Vec::new();
            if niri_socket_present {
                plan.push(ScreenshotBackend::Niri);
            }
            plan.extend([
                ScreenshotBackend::Grim,
                ScreenshotBackend::Spectacle,
                ScreenshotBackend::GnomeScreenshot,
            ]);
            plan
        }
        "macos" => vec![ScreenshotBackend::Screencapture],
        _ => Vec::new(),
    }
}

/// Pure, unit-testable command line for one backend targeting an absolute
/// destination path: `(program, args)`.
pub fn backend_command(
    backend: &ScreenshotBackend,
    dest_abs: &Path,
) -> (&'static str, Vec<String>) {
    let dest = dest_abs.display().to_string();
    match backend {
        ScreenshotBackend::Niri => (
            "niri",
            vec![
                "msg".to_owned(),
                "action".to_owned(),
                "screenshot-screen".to_owned(),
                "--path".to_owned(),
                dest,
                "--show-pointer".to_owned(),
                "false".to_owned(),
            ],
        ),
        ScreenshotBackend::Grim => ("grim", vec![dest]),
        ScreenshotBackend::Spectacle => (
            "spectacle",
            vec!["-b".to_owned(), "-n".to_owned(), "-o".to_owned(), dest],
        ),
        ScreenshotBackend::GnomeScreenshot => ("gnome-screenshot", vec!["-f".to_owned(), dest]),
        ScreenshotBackend::Screencapture => ("screencapture", vec!["-x".to_owned(), dest]),
    }
}

/// Resolve `dest` to an absolute path without requiring it to exist yet.
pub fn absolute_dest(dest: &Path) -> PathBuf {
    std::path::absolute(dest).unwrap_or_else(|_| dest.to_path_buf())
}

/// Capture the current screen into `dest` and return the absolute path of
/// the produced PNG file.
pub async fn capture_screen(dest: &Path) -> Result<PathBuf, ScreenshotError> {
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(parent).await?;
    }
    let dest_abs = absolute_dest(dest);
    let plan = backend_plan(
        std::env::consts::OS,
        std::env::var_os("NIRI_SOCKET").is_some(),
    );
    if plan.is_empty() {
        return Err(ScreenshotError::UnsupportedPlatform);
    }

    let mut last_failure = String::from("no screenshot backend produced a file");
    for backend in plan {
        let (program, args) = backend_command(&backend, &dest_abs);
        match Command::new(program).args(&args).status().await {
            Ok(status) if status.success() => {
                if wait_for_file(&dest_abs, NIRI_WRITE_TIMEOUT).await {
                    return Ok(dest_abs);
                }
                last_failure = format!("{program} exited successfully but wrote no file");
            }
            Ok(status) => {
                last_failure = format!("{program} exited with status {status}");
            }
            Err(err) => {
                last_failure = format!("{program} could not be run: {err}");
            }
        }
    }
    Err(ScreenshotError::CommandFailed(last_failure))
}

/// Poll `path` until it exists with non-zero size (Niri writes the
/// screenshot asynchronously after reporting success).
async fn wait_for_file(path: &Path, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Ok(metadata) = tokio::fs::metadata(path).await
            && metadata.len() > 0
        {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(FILE_POLL_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::{ScreenshotBackend, absolute_dest, backend_command, backend_plan};
    use std::path::Path;

    #[test]
    fn linux_plan_prefers_niri_only_when_socket_is_set() {
        assert_eq!(
            backend_plan("linux", true),
            vec![
                ScreenshotBackend::Niri,
                ScreenshotBackend::Grim,
                ScreenshotBackend::Spectacle,
                ScreenshotBackend::GnomeScreenshot,
            ]
        );
        assert_eq!(
            backend_plan("linux", false),
            vec![
                ScreenshotBackend::Grim,
                ScreenshotBackend::Spectacle,
                ScreenshotBackend::GnomeScreenshot,
            ]
        );
    }

    #[test]
    fn macos_uses_screencapture_and_other_platforms_are_empty() {
        assert_eq!(
            backend_plan("macos", true),
            vec![ScreenshotBackend::Screencapture]
        );
        assert_eq!(backend_plan("windows", true), Vec::new());
    }

    #[test]
    fn backend_command_lines_match_contract_flags() {
        let dest = Path::new("/tmp/open-essential/shot.png");
        let (program, args) = backend_command(&ScreenshotBackend::Niri, dest);
        assert_eq!(program, "niri");
        assert_eq!(
            args,
            vec![
                "msg",
                "action",
                "screenshot-screen",
                "--path",
                "/tmp/open-essential/shot.png",
                "--show-pointer",
                "false",
            ]
        );

        let (program, args) = backend_command(&ScreenshotBackend::Grim, dest);
        assert_eq!(program, "grim");
        assert_eq!(args, vec!["/tmp/open-essential/shot.png"]);

        let (program, args) = backend_command(&ScreenshotBackend::Spectacle, dest);
        assert_eq!(program, "spectacle");
        assert_eq!(args, vec!["-b", "-n", "-o", "/tmp/open-essential/shot.png"]);

        let (program, args) = backend_command(&ScreenshotBackend::GnomeScreenshot, dest);
        assert_eq!(program, "gnome-screenshot");
        assert_eq!(args, vec!["-f", "/tmp/open-essential/shot.png"]);

        let (program, args) = backend_command(&ScreenshotBackend::Screencapture, dest);
        assert_eq!(program, "screencapture");
        assert_eq!(args, vec!["-x", "/tmp/open-essential/shot.png"]);
    }

    #[test]
    fn absolute_dest_passes_through_absolute_paths() {
        assert_eq!(
            absolute_dest(Path::new("/tmp/open-essential/shot.png")).to_str(),
            Some("/tmp/open-essential/shot.png")
        );
        let resolved = absolute_dest(Path::new("shot.png"));
        assert!(
            resolved.is_absolute(),
            "relative dest must resolve to absolute"
        );
    }
}
