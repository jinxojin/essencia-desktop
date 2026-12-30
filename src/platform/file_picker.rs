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

/// Open a native file dialog with a single primary filter plus `All files`.
///
/// Returns `Ok(None)` when the user cancels the dialog.
pub async fn pick_file(
    title: &str,
    filter_label: &str,
    globs: &[&str],
) -> Result<Option<PathBuf>, String> {
    #[cfg(target_os = "linux")]
    {
        pick_linux(title, filter_label, globs).await
    }
    #[cfg(target_os = "macos")]
    {
        let _ = filter_label;
        pick_macos(title, globs).await
    }
    #[cfg(target_os = "windows")]
    {
        pick_windows(title, filter_label, globs).await
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (title, filter_label, globs);
        Err("native file picker is not supported on this platform".to_owned())
    }
}

/// Open a native file dialog to pick an Essencia `backup.json` file.
///
/// Returns `Ok(None)` when the user cancels the dialog.
pub async fn pick_backup_file() -> Result<Option<PathBuf>, String> {
    pick_file(
        "Select Essencia backup.json",
        "Essencia backup (backup.json)",
        &["backup.json", "*.json"],
    )
    .await
}

/// Open a native file dialog to pick an ESSAKEY1 recovery key file
/// (`.essencia-key`, mobile ADR-0110). Returns `Ok(None)` on cancel.
pub async fn pick_recovery_key_file() -> Result<Option<PathBuf>, String> {
    pick_file(
        "Select Essencia recovery key",
        "Essencia recovery key (.essencia-key)",
        &[".essencia-key", "*.essencia-key"],
    )
    .await
}

/// Open a native save dialog for a new `.essencia-key` recovery file
/// (mobile ADR-0110 export: one file, user-chosen location — the caller
/// writes it; nothing else ships). Returns `Ok(None)` on cancel.
pub async fn pick_recovery_save_file() -> Result<Option<PathBuf>, String> {
    save_file(
        "Save Essencia recovery key",
        "Essencia recovery key (.essencia-key)",
        ".essencia-key",
    )
    .await
}

/// Open a native save dialog with a suggested file name.
///
/// Returns `Ok(None)` when the user cancels the dialog.
async fn save_file(
    title: &str,
    filter_label: &str,
    suggested: &str,
) -> Result<Option<PathBuf>, String> {
    #[cfg(target_os = "linux")]
    {
        save_linux(title, filter_label, suggested).await
    }
    #[cfg(target_os = "macos")]
    {
        let _ = filter_label;
        save_macos(title, suggested).await
    }
    #[cfg(target_os = "windows")]
    {
        save_windows(title, filter_label, suggested).await
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (title, filter_label, suggested);
        Err("native file picker is not supported on this platform".to_owned())
    }
}

#[cfg(target_os = "linux")]
async fn save_linux(
    title: &str,
    filter_label: &str,
    suggested: &str,
) -> Result<Option<PathBuf>, String> {
    let mut failures: Vec<String> = Vec::new();

    match save_via_xdg_portal(title, suggested).await {
        PortalOutcome::Selected(path) => return Ok(path),
        PortalOutcome::Fatal(err) => return Err(err),
        PortalOutcome::Unavailable(err) => failures.push(format!("xdg-desktop-portal: {err}")),
    }

    match save_via_zenity(title, filter_label, suggested).await {
        Ok(path) => return Ok(path),
        Err(err) => failures.push(format!("zenity: {err}")),
    }

    match save_via_kdialog(filter_label, suggested).await {
        Ok(path) => return Ok(path),
        Err(err) => failures.push(format!("kdialog: {err}")),
    }

    Err(format!(
        "no native save dialog backend succeeded ({})",
        failures.join("; ")
    ))
}

#[cfg(target_os = "linux")]
async fn save_via_xdg_portal(title: &str, suggested: &str) -> PortalOutcome {
    use ashpd::desktop::ResponseError;
    use ashpd::desktop::file_chooser::SelectedFiles;

    let request = match SelectedFiles::save_file()
        .title(title)
        .accept_label("Save")
        .current_name(suggested)
        .modal(true)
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
async fn save_via_zenity(
    title: &str,
    filter_label: &str,
    suggested: &str,
) -> Result<Option<PathBuf>, String> {
    let title_arg = format!("--title={title}");
    let filter_arg = format!("--file-filter={filter_label} | {suggested}");
    let output = tokio::process::Command::new("zenity")
        .args([
            "--file-selection",
            "--save",
            "--filename",
            suggested,
            &title_arg,
            &filter_arg,
            "--file-filter=All files | *",
        ])
        .output()
        .await
        .map_err(|err| format!("failed to spawn: {err}"))?;

    if output.status.success() {
        Ok(parse_dialog_stdout(&output.stdout))
    } else if output.status.code() == Some(1) {
        Ok(None)
    } else {
        Err(format!(
            "exited with status {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(target_os = "linux")]
async fn save_via_kdialog(filter_label: &str, suggested: &str) -> Result<Option<PathBuf>, String> {
    let start_dir = std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| ".".to_owned());
    let filter_arg = format!("{suggested} | {filter_label}");
    let output = tokio::process::Command::new("kdialog")
        .args(["--getsavefilename", &start_dir, &filter_arg])
        .output()
        .await
        .map_err(|err| format!("failed to spawn: {err}"))?;

    if output.status.success() {
        Ok(parse_dialog_stdout(&output.stdout))
    } else if output.status.code() == Some(1) {
        Ok(None)
    } else {
        Err(format!(
            "exited with status {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(target_os = "macos")]
async fn save_macos(title: &str, suggested: &str) -> Result<Option<PathBuf>, String> {
    let safe_title = title.replace('\\', "\\\\").replace('"', "\\\"");
    let safe_name = suggested.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "POSIX path of (choose file name with prompt \"{safe_title}\" default name \"{safe_name}\")"
    );
    let output = tokio::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
        .await
        .map_err(|err| format!("osascript failed to spawn: {err}"))?;

    if output.status.success() {
        Ok(parse_dialog_stdout(&output.stdout))
    } else {
        let lower = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
        if lower.contains("-128")
            || lower.contains("user canceled")
            || lower.contains("user cancelled")
        {
            Ok(None)
        } else {
            Err(format!(
                "osascript exited with status {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }
}

#[cfg(target_os = "windows")]
async fn save_windows(
    title: &str,
    filter_label: &str,
    suggested: &str,
) -> Result<Option<PathBuf>, String> {
    let safe_title = title.replace('\'', "''");
    let safe_label = filter_label.replace('\'', "''");
    let safe_name = suggested.replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.SaveFileDialog; $d.Title = '{safe_title}'; $d.Filter = '{safe_label} ({safe_name})|{safe_name}|All files (*.*)|*.*'; $d.FileName = '{safe_name}'; if ($d.ShowDialog() -eq 'OK') {{ Write-Output $d.FileName }}"
    );
    let output = tokio::process::Command::new("powershell")
        .args(["-NoProfile", "-STA", "-Command", &script])
        .output()
        .await
        .map_err(|err| format!("failed to spawn: {err}"))?;

    if output.status.success() {
        Ok(parse_dialog_stdout(&output.stdout))
    } else {
        Err(format!(
            "powershell exited with status {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// Filter preset for [`pick_custom_path_file`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomPathFilter {
    /// `.gguf` weights or vision projector.
    GgufModel,
    /// whisper.cpp GGML `.bin` speech model.
    WhisperModel,
    /// Executable engine binary (`llama-server`, `whisper-cli`, etc.).
    EngineBinary,
    /// Speaker diarization ONNX model (`.onnx`).
    OnnxModel,
}

/// Open a native file dialog to pick a custom AI model or engine binary path.
///
/// Returns `Ok(None)` when the user cancels the dialog.
pub async fn pick_custom_path_file(filter: CustomPathFilter) -> Result<Option<PathBuf>, String> {
    match filter {
        CustomPathFilter::GgufModel => {
            pick_file(
                "Select GGUF model (.gguf)",
                "GGUF model (*.gguf)",
                &["*.gguf"],
            )
            .await
        }
        CustomPathFilter::WhisperModel => {
            pick_file(
                "Select Whisper GGML model (.bin)",
                "Whisper GGML model (*.bin)",
                &["*.bin"],
            )
            .await
        }
        CustomPathFilter::EngineBinary => {
            pick_file("Select engine binary", "All files", &["*"]).await
        }
        CustomPathFilter::OnnxModel => {
            pick_file(
                "Select ONNX model (.onnx)",
                "ONNX model (*.onnx)",
                &["*.onnx"],
            )
            .await
        }
    }
}

#[cfg(target_os = "linux")]
enum PortalOutcome {
    Selected(Option<PathBuf>),
    Unavailable(String),
    Fatal(String),
}

#[cfg(target_os = "linux")]
async fn pick_linux(
    title: &str,
    filter_label: &str,
    globs: &[&str],
) -> Result<Option<PathBuf>, String> {
    let mut failures: Vec<String> = Vec::new();

    match pick_via_xdg_portal(title, filter_label, globs).await {
        PortalOutcome::Selected(path) => return Ok(path),
        PortalOutcome::Fatal(err) => return Err(err),
        PortalOutcome::Unavailable(err) => failures.push(format!("xdg-desktop-portal: {err}")),
    }

    match pick_via_zenity(title, filter_label, globs).await {
        Ok(path) => return Ok(path),
        Err(err) => failures.push(format!("zenity: {err}")),
    }

    match pick_via_kdialog(filter_label, globs).await {
        Ok(path) => return Ok(path),
        Err(err) => failures.push(format!("kdialog: {err}")),
    }

    Err(format!(
        "no native file picker backend succeeded ({})",
        failures.join("; ")
    ))
}

#[cfg(target_os = "linux")]
async fn pick_via_xdg_portal(title: &str, filter_label: &str, globs: &[&str]) -> PortalOutcome {
    use ashpd::desktop::ResponseError;
    use ashpd::desktop::file_chooser::{FileFilter, SelectedFiles};

    let mut primary = FileFilter::new(filter_label);
    for glob in globs {
        primary = primary.glob(glob);
    }
    let request = match SelectedFiles::open_file()
        .title(title)
        .modal(true)
        .multiple(false)
        .filter(primary)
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
async fn pick_via_zenity(
    title: &str,
    filter_label: &str,
    globs: &[&str],
) -> Result<Option<PathBuf>, String> {
    let title_arg = format!("--title={title}");
    let filter_arg = format!("--file-filter={filter_label} | {}", globs.join(" "));
    let output = tokio::process::Command::new("zenity")
        .args([
            "--file-selection",
            &title_arg,
            &filter_arg,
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
async fn pick_via_kdialog(filter_label: &str, globs: &[&str]) -> Result<Option<PathBuf>, String> {
    let start_dir = std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| ".".to_owned());
    let filter_arg = format!("{} | {filter_label}", globs.join(" "));
    let output = tokio::process::Command::new("kdialog")
        .args(["--getopenfilename", &start_dir, &filter_arg])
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

/// Convert glob filters into AppleScript `of type` extension entries
/// (`"ext"` quoted). Globs without a dot (e.g. `*`) are skipped; repeated
/// extensions deduplicate while first-seen order is preserved.
#[cfg(any(target_os = "macos", test))]
fn macos_extensions_from_globs(globs: &[&str]) -> Vec<String> {
    let mut exts: Vec<String> = Vec::new();
    for glob in globs {
        if let Some((_, ext)) = glob.rsplit_once('.') {
            let entry = format!("\"{ext}\"");
            if !exts.contains(&entry) {
                exts.push(entry);
            }
        }
    }
    exts
}

#[cfg(target_os = "macos")]
async fn pick_macos(title: &str, globs: &[&str]) -> Result<Option<PathBuf>, String> {
    let safe_title = title.replace('\\', "\\\\").replace('"', "\\\"");
    let exts = macos_extensions_from_globs(globs);
    let script = if exts.is_empty() {
        format!("POSIX path of (choose file with prompt \"{safe_title}\")")
    } else {
        format!(
            "POSIX path of (choose file with prompt \"{safe_title}\" of type {{{}}})",
            exts.join(", ")
        )
    };
    let output = tokio::process::Command::new("osascript")
        .args(["-e", &script])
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
async fn pick_windows(
    title: &str,
    filter_label: &str,
    globs: &[&str],
) -> Result<Option<PathBuf>, String> {
    let safe_title = title.replace('\'', "''");
    let safe_label = filter_label.replace('\'', "''");
    let pattern = globs.join(";");
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = '{safe_title}'; $d.Filter = '{safe_label} ({pattern})|{pattern}|All files (*.*)|*.*'; if ($d.ShowDialog() -eq 'OK') {{ Write-Output $d.FileName }}"
    );
    let output = tokio::process::Command::new("powershell")
        .args(["-NoProfile", "-STA", "-Command", &script])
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
    use super::{file_uri_to_path, macos_extensions_from_globs};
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

    #[test]
    fn macos_extensions_from_globs_dedups_recovery_key_filter() {
        assert_eq!(
            macos_extensions_from_globs(&[".essencia-key", "*.essencia-key"]),
            vec!["\"essencia-key\""]
        );
    }

    #[test]
    fn macos_extensions_from_globs_dedups_backup_json_filter() {
        assert_eq!(
            macos_extensions_from_globs(&["backup.json", "*.json"]),
            vec!["\"json\""]
        );
    }

    #[test]
    fn macos_extensions_from_globs_preserves_first_seen_order() {
        assert_eq!(
            macos_extensions_from_globs(&["notes.md", "photo.png", "*.txt", "archive.md"]),
            vec!["\"md\"", "\"png\"", "\"txt\""]
        );
    }
}
