//! Wayland/X11/desktop screenshot adapter.
//!
//! `capture_screen` resolves the destination to an absolute path, ensures
//! its parent directory exists, then tries the platform's screenshot tools
//! in priority order (Niri first when its socket is exposed, then Grim,
//! Spectacle, the XDG Desktop Portal, and GNOME Shell). The portal backend
//! works on GNOME 42+ — where `gnome-screenshot` no longer ships — and on
//! any Wayland desktop with `xdg-desktop-portal`. The backend plan and
//! command lines are pure functions so they can be unit-tested without a
//! display server.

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
    /// XDG Desktop Portal (`org.freedesktop.portal.Screenshot` via `ashpd`):
    /// works on GNOME 42+ (no `gnome-screenshot`) and any Wayland DE with
    /// `xdg-desktop-portal`. No external command is spawned.
    XdgPortal,
    /// GNOME Shell screenshot tool (`gnome-screenshot`).
    GnomeScreenshot,
    /// macOS `screencapture`.
    Screencapture,
    /// Windows GDI virtual-screen capture via built-in PowerShell
    /// (`System.Windows.Forms` + `System.Drawing`).
    WindowsGdi,
}

/// PowerShell script executed on Windows to capture the full virtual screen as
/// a PNG without external binaries. Reads the target path strictly from
/// `$env:ESSENCIA_SCREENSHOT_DEST` so paths are never interpolated into source.
pub const WINDOWS_SCREENSHOT_SCRIPT: &str = "\
$ErrorActionPreference = 'Stop'; \
Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
$bounds = [System.Windows.Forms.SystemInformation]::VirtualScreen; \
$bitmap = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height; \
$graphics = $null; \
try { \
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap); \
    $graphics.CopyFromScreen($bounds.Left, $bounds.Top, 0, 0, $bounds.Size); \
    $bitmap.Save($env:ESSENCIA_SCREENSHOT_DEST, [System.Drawing.Imaging.ImageFormat]::Png); \
} finally { \
    if ($null -ne $graphics) { $graphics.Dispose(); } \
    $bitmap.Dispose(); \
}";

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
/// Grim → Spectacle → XDG portal → GNOME Shell (the portal comes before
/// `gnome-screenshot` so modern GNOME 42+ installs capture even though the
/// tool no longer ships there). macOS uses `screencapture`; Windows uses
/// built-in PowerShell + GDI (`WindowsGdi`); every other OS yields an empty
/// plan (unsupported).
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
                ScreenshotBackend::XdgPortal,
                ScreenshotBackend::GnomeScreenshot,
            ]);
            plan
        }
        "macos" => vec![ScreenshotBackend::Screencapture],
        "windows" => vec![ScreenshotBackend::WindowsGdi],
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
        // Informational only: the portal backend talks D-Bus directly (see
        // `capture_via_xdg_portal`) instead of spawning a process.
        ScreenshotBackend::XdgPortal => ("xdg-desktop-portal", Vec::new()),
        ScreenshotBackend::GnomeScreenshot => ("gnome-screenshot", vec!["-f".to_owned(), dest]),
        ScreenshotBackend::Screencapture => ("screencapture", vec!["-x".to_owned(), dest]),
        ScreenshotBackend::WindowsGdi => (
            "powershell.exe",
            vec![
                "-NoProfile".to_owned(),
                "-NonInteractive".to_owned(),
                "-WindowStyle".to_owned(),
                "Hidden".to_owned(),
                "-Command".to_owned(),
                WINDOWS_SCREENSHOT_SCRIPT.to_owned(),
            ],
        ),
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
        #[cfg(target_os = "linux")]
        if backend == ScreenshotBackend::XdgPortal {
            match capture_via_xdg_portal(&dest_abs).await {
                Ok(()) => return Ok(dest_abs),
                Err(message) => last_failure = message,
            }
            continue;
        }
        let (program, args) = backend_command(&backend, &dest_abs);
        let mut cmd = Command::new(program);
        cmd.args(&args);
        if backend == ScreenshotBackend::WindowsGdi {
            cmd.env("ESSENCIA_SCREENSHOT_DEST", &dest_abs);
            #[cfg(target_os = "windows")]
            cmd.creation_flags(0x0800_0000);
        }
        match cmd.status().await {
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

/// Convert a portal screenshot `file://` URI into a local path, decoding
/// percent-encoded UTF-8 bytes (spaces as `%20`, non-ASCII file names as
/// multi-byte escapes) and dropping any `file://host/` authority. Returns
/// `None` for non-`file:` URIs, missing paths, or malformed escapes.
///
/// Pure and unit-testable on every platform.
pub fn screenshot_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = if rest.starts_with('/') {
        rest
    } else {
        &rest[rest.find('/')?..]
    };
    let bytes = path.as_bytes();
    let mut decoded: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(decoded).ok()?))
}

/// Capture via the XDG Desktop Portal (`org.freedesktop.portal.Screenshot`),
/// the fallback that works on GNOME 42+ where `gnome-screenshot` no longer
/// ships and on any Wayland DE exposing `xdg-desktop-portal`. The request is
/// non-interactive, so the portal writes a PNG to a temporary `file://` URI
/// which we copy to `dest`.
#[cfg(target_os = "linux")]
async fn capture_via_xdg_portal(dest: &Path) -> Result<(), String> {
    use ashpd::desktop::screenshot::Screenshot;

    let response = Screenshot::request()
        .interactive(false)
        .modal(false)
        .send()
        .await
        .map_err(|err| format!("xdg-desktop-portal screenshot request failed: {err}"))?
        .response()
        .map_err(|err| format!("xdg-desktop-portal screenshot failed: {err}"))?;

    let uri = response.uri().as_str();
    let source = screenshot_uri_to_path(uri)
        .ok_or_else(|| format!("unsupported portal screenshot URI: {uri}"))?;
    tokio::fs::copy(&source, dest)
        .await
        .map_err(|err| format!("portal screenshot copy to destination failed: {err}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        ScreenshotBackend, absolute_dest, backend_command, backend_plan, screenshot_uri_to_path,
    };
    use std::path::{Path, PathBuf};

    #[test]
    fn linux_plan_prefers_niri_only_when_socket_is_set() {
        assert_eq!(
            backend_plan("linux", true),
            vec![
                ScreenshotBackend::Niri,
                ScreenshotBackend::Grim,
                ScreenshotBackend::Spectacle,
                ScreenshotBackend::XdgPortal,
                ScreenshotBackend::GnomeScreenshot,
            ]
        );
        assert_eq!(
            backend_plan("linux", false),
            vec![
                ScreenshotBackend::Grim,
                ScreenshotBackend::Spectacle,
                ScreenshotBackend::XdgPortal,
                ScreenshotBackend::GnomeScreenshot,
            ]
        );
    }

    #[test]
    fn macos_and_windows_plans_match_and_other_platforms_are_empty() {
        assert_eq!(
            backend_plan("macos", true),
            vec![ScreenshotBackend::Screencapture]
        );
        assert_eq!(
            backend_plan("windows", false),
            vec![ScreenshotBackend::WindowsGdi]
        );
        assert_eq!(
            backend_plan("windows", true),
            vec![ScreenshotBackend::WindowsGdi]
        );
        assert_eq!(backend_plan("freebsd", false), Vec::new());
    }

    #[test]
    fn backend_command_lines_match_contract_flags() {
        let dest = Path::new("/tmp/essencia/shot.png");
        let (program, args) = backend_command(&ScreenshotBackend::Niri, dest);
        assert_eq!(program, "niri");
        assert_eq!(
            args,
            vec![
                "msg",
                "action",
                "screenshot-screen",
                "--path",
                "/tmp/essencia/shot.png",
                "--show-pointer",
                "false",
            ]
        );

        let (program, args) = backend_command(&ScreenshotBackend::Grim, dest);
        assert_eq!(program, "grim");
        assert_eq!(args, vec!["/tmp/essencia/shot.png"]);

        let (program, args) = backend_command(&ScreenshotBackend::Spectacle, dest);
        assert_eq!(program, "spectacle");
        assert_eq!(args, vec!["-b", "-n", "-o", "/tmp/essencia/shot.png"]);

        let (program, args) = backend_command(&ScreenshotBackend::XdgPortal, dest);
        assert_eq!(program, "xdg-desktop-portal");
        assert!(args.is_empty(), "the portal backend spawns no command");

        let (program, args) = backend_command(&ScreenshotBackend::GnomeScreenshot, dest);
        assert_eq!(program, "gnome-screenshot");
        assert_eq!(args, vec!["-f", "/tmp/essencia/shot.png"]);

        let (program, args) = backend_command(&ScreenshotBackend::Screencapture, dest);
        assert_eq!(program, "screencapture");
        assert_eq!(args, vec!["-x", "/tmp/essencia/shot.png"]);

        let injected = Path::new("/tmp/essencia/it's; shot.png");
        let (program, args) = backend_command(&ScreenshotBackend::WindowsGdi, injected);
        assert_eq!(program, "powershell.exe");
        assert_eq!(
            &args[..5],
            [
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
            ]
        );
        assert_eq!(args.len(), 6);
        assert!(args[5].contains("$env:ESSENCIA_SCREENSHOT_DEST"));
        assert!(args[5].contains("finally"));
        assert!(
            !args[5].contains("it's; shot.png"),
            "destination path must not be interpolated into the PowerShell script"
        );
    }

    #[test]
    fn absolute_dest_passes_through_absolute_paths() {
        // A platform-native absolute path ("/tmp/..." is only absolute on
        // Unix; Windows resolves it against the current drive instead).
        let shot = std::env::temp_dir().join("essencia").join("shot.png");
        assert!(shot.is_absolute());
        assert_eq!(absolute_dest(&shot), shot);
        let resolved = absolute_dest(Path::new("shot.png"));
        assert!(
            resolved.is_absolute(),
            "relative dest must resolve to absolute"
        );
    }

    #[test]
    fn portal_file_uris_decode_to_local_paths() {
        assert_eq!(
            screenshot_uri_to_path("file:///home/u/shot.png"),
            Some(PathBuf::from("/home/u/shot.png"))
        );
        assert_eq!(
            screenshot_uri_to_path("file:///home/u/Pic%20One.png"),
            Some(PathBuf::from("/home/u/Pic One.png"))
        );
        assert_eq!(
            screenshot_uri_to_path("file:///home/u/%C3%A9.png"),
            Some(PathBuf::from("/home/u/é.png"))
        );
        assert_eq!(
            screenshot_uri_to_path("file://localhost/tmp/x.png"),
            Some(PathBuf::from("/tmp/x.png"))
        );
    }

    #[test]
    fn portal_uris_that_are_not_local_files_are_rejected() {
        assert_eq!(screenshot_uri_to_path("http://example.com/x.png"), None);
        assert_eq!(screenshot_uri_to_path("file://"), None);
        assert_eq!(screenshot_uri_to_path("file://no-authority-path"), None);
        assert_eq!(screenshot_uri_to_path("file:///tmp/%zz.png"), None);
        assert_eq!(screenshot_uri_to_path("file:///tmp/trailing%"), None);
    }
}
