//! Native OS file picker adapter for selecting an Essencia `backup.json`.
//!
//! * Linux: XDG Desktop Portal (`org.freedesktop.portal.FileChooser` via
//!   `ashpd`), falling back to `zenity`, then `kdialog` when the portal is
//!   unavailable.
//! * macOS: `osascript` `choose file`.
//! * Windows: PowerShell `System.Windows.Forms.OpenFileDialog` (`-STA`).
//!
//! Zero extra crates; URI decoding is handled by pure [`file_uri_to_path`].

use std::path::PathBuf;

/// Convert a `file://` URI into a local [`PathBuf`], decoding percent-encoded
/// UTF-8 bytes (such as `%20`) and dropping any `file://host/` authority.
/// Returns `None` for non-`file:` URIs, missing paths, invalid UTF-8, or
/// malformed `%XX` escapes.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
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

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn parse_dialog_stdout(stdout: &[u8]) -> Option<PathBuf> {
    let text = String::from_utf8_lossy(stdout);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// Open a native file dialog to pick an Essencia `backup.json` file.
///
/// Returns `Ok(None)` when the user cancels the dialog.
pub async fn pick_backup_file() -> Result<Option<PathBuf>, String> {
    #[cfg(target_os = "linux")]
    {
        pick_linux().await
    }
    #[cfg(target_os = "macos")]
    {
        pick_macos().await
    }
    #[cfg(target_os = "windows")]
    {
        pick_windows().await
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        Err("native file picker is not supported on this platform".to_owned())
    }
}

#[cfg(target_os = "linux")]
enum PortalOutcome {
    Selected(Option<PathBuf>),
    Unavailable(String),
    Fatal(String),
}

#[cfg(target_os = "linux")]
async fn pick_linux() -> Result<Option<PathBuf>, String> {
    let mut failures: Vec<String> = Vec::new();

    match pick_via_xdg_portal().await {
        PortalOutcome::Selected(path) => return Ok(path),
        PortalOutcome::Fatal(err) => return Err(err),
        PortalOutcome::Unavailable(err) => failures.push(format!("xdg-desktop-portal: {err}")),
    }

    match pick_via_zenity().await {
        Ok(path) => return Ok(path),
        Err(err) => failures.push(format!("zenity: {err}")),
    }

    match pick_via_kdialog().await {
        Ok(path) => return Ok(path),
        Err(err) => failures.push(format!("kdialog: {err}")),
    }

    Err(format!(
        "no native file picker backend succeeded ({})",
        failures.join("; ")
    ))
}

#[cfg(target_os = "linux")]
async fn pick_via_xdg_portal() -> PortalOutcome {
    use ashpd::desktop::ResponseError;
    use ashpd::desktop::file_chooser::{FileFilter, SelectedFiles};

    let request = match SelectedFiles::open_file()
        .title("Select Essencia backup.json")
        .modal(true)
        .multiple(false)
        .filter(
            FileFilter::new("Essencia backup (backup.json)")
                .glob("backup.json")
                .glob("*.json"),
        )
        .filter(FileFilter::new("All files").glob("*"))
        .send()
        .await
    {
        Ok(request) => request,
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => {
            return PortalOutcome::Selected(None);
        }
        Err(err) => return PortalOutcome::Unavailable(err.to_string()),
    };

    match request.response() {
        Ok(files) => {
            let Some(uri) = files.uris().first() else {
                return PortalOutcome::Selected(None);
            };
            match file_uri_to_path(uri.as_str()) {
                Some(path) => PortalOutcome::Selected(Some(path)),
                None => {
                    PortalOutcome::Fatal(format!("unsupported file picker URI: {}", uri.as_str()))
                }
            }
        }
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => PortalOutcome::Selected(None),
        Err(err) => PortalOutcome::Unavailable(err.to_string()),
    }
}

#[cfg(target_os = "linux")]
async fn pick_via_zenity() -> Result<Option<PathBuf>, String> {
    let output = tokio::process::Command::new("zenity")
        .args([
            "--file-selection",
            "--title=Select Essencia backup.json",
            "--file-filter=Backup JSON | backup.json *.json",
            "--file-filter=All files | *",
        ])
        .output()
        .await
        .map_err(|err| format!("failed to spawn: {err}"))?;

    if output.status.success() {
        return Ok(parse_dialog_stdout(&output.stdout));
    }
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    Err(format!(
        "exited with status {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

#[cfg(target_os = "linux")]
async fn pick_via_kdialog() -> Result<Option<PathBuf>, String> {
    let start_dir = std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| ".".to_owned());
    let output = tokio::process::Command::new("kdialog")
        .args([
            "--getopenfilename",
            &start_dir,
            "backup.json *.json | Backup JSON",
        ])
        .output()
        .await
        .map_err(|err| format!("failed to spawn: {err}"))?;

    if output.status.success() {
        return Ok(parse_dialog_stdout(&output.stdout));
    }
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    Err(format!(
        "exited with status {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

#[cfg(target_os = "macos")]
async fn pick_macos() -> Result<Option<PathBuf>, String> {
    let output = tokio::process::Command::new("osascript")
        .args([
            "-e",
            "POSIX path of (choose file with prompt \"Select Essencia backup.json\" of type {\"json\"})",
        ])
        .output()
        .await
        .map_err(|err| format!("osascript failed to spawn: {err}"))?;

    if output.status.success() {
        return Ok(parse_dialog_stdout(&output.stdout));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let lower = stderr.to_ascii_lowercase();
    if stderr.contains("-128")
        || lower.contains("user canceled")
        || lower.contains("user cancelled")
    {
        return Ok(None);
    }
    Err(format!(
        "osascript exited with status {}: {}",
        output.status,
        stderr.trim()
    ))
}

#[cfg(target_os = "windows")]
async fn pick_windows() -> Result<Option<PathBuf>, String> {
    const SCRIPT: &str = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = 'Select Essencia backup.json'; $d.Filter = 'Backup JSON (*.json)|*.json|All files (*.*)|*.*'; if ($d.ShowDialog() -eq 'OK') { Write-Output $d.FileName }";
    let output = tokio::process::Command::new("powershell")
        .args(["-NoProfile", "-STA", "-Command", SCRIPT])
        .output()
        .await
        .map_err(|err| format!("powershell failed to spawn: {err}"))?;

    if output.status.success() {
        return Ok(parse_dialog_stdout(&output.stdout));
    }
    Err(format!(
        "powershell exited with status {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

#[cfg(test)]
mod tests {
    use super::file_uri_to_path;
    use std::path::PathBuf;

    #[test]
    fn file_uri_to_path_decodes_standard_and_percent_encoded_uris() {
        assert_eq!(
            file_uri_to_path("file:///home/user/backup.json"),
            Some(PathBuf::from("/home/user/backup.json"))
        );
        assert_eq!(
            file_uri_to_path("file:///home/user/My%20Backups/backup.json"),
            Some(PathBuf::from("/home/user/My Backups/backup.json"))
        );
        assert_eq!(
            file_uri_to_path("file://localhost/tmp/essencia%20export/backup.json"),
            Some(PathBuf::from("/tmp/essencia export/backup.json"))
        );
        assert_eq!(
            file_uri_to_path("file:///tmp/caf%C3%A9.json"),
            Some(PathBuf::from("/tmp/café.json"))
        );
    }

    #[test]
    fn file_uri_to_path_rejects_non_file_and_malformed_uris() {
        assert_eq!(file_uri_to_path("https://example.com/backup.json"), None);
        assert_eq!(file_uri_to_path("content://provider/backup.json"), None);
        assert_eq!(file_uri_to_path("/home/user/backup.json"), None);
        assert_eq!(file_uri_to_path("file://"), None);
        assert_eq!(file_uri_to_path("file://localhost"), None);
        assert_eq!(file_uri_to_path("file:///bad%2Gescape.json"), None);
        assert_eq!(file_uri_to_path("file:///truncated%2"), None);
        assert_eq!(file_uri_to_path("file:///invalid%FFutf8.json"), None);
    }
}
