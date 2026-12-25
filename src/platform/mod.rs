//! Cross-cutting platform utilities — OS target detection, native app-data
//! path resolution, and the media capture adapters (screenshot, audio,
//! clipboard). Pure `std`/cpal/arboard/tokio; imported by `services` only.

pub mod audio;
pub mod clipboard;
pub mod file_picker;
pub mod global_hotkeys;
pub mod hardware;
pub mod ipc;
pub mod notifications;
pub mod screenshot;

use std::path::{Path, PathBuf};

/// Application directory name under the OS user data root.
pub const APP_DATA_DIR_NAME: &str = "essencia";

/// Default SQLite database filename inside the application data directory.
pub const DEFAULT_DB_FILENAME: &str = "essencia.db";

/// Pre-rename application directory name (`open-essential`, used by builds
/// before the Essencia rename). Kept only for [`migrate_legacy_data_dir`].
pub const LEGACY_APP_DATA_DIR_NAME: &str = "open-essential";

/// Pre-rename default database filename. Kept only for
/// [`migrate_legacy_data_dir`].
pub const LEGACY_DB_FILENAME: &str = "open-essential.db";

/// Subdirectory of the application data directory holding captured media.
pub const MEDIA_DIR_NAME: &str = "media";

/// Subdirectory of the application data directory holding the BLAKE3
/// content-addressed media blob store (Phase B3 / D9).
pub const BLOBS_DIR_NAME: &str = "blobs";

/// Subdirectory of the application data directory holding timestamped
/// workspace backup exports (Markdown tree + lossless `backup.json`).
pub const EXPORTS_DIR_NAME: &str = "exports";

/// The detected platform target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformTarget {
    /// Operating system identifier (`std::env::consts::OS`).
    pub os: &'static str,
}

impl PlatformTarget {
    /// Detects the current OS at compile time via std constants.
    pub fn detect() -> Self {
        Self {
            os: std::env::consts::OS,
        }
    }
}

/// Resolve the OS-native Essencia data directory using `std::env`.
///
/// * Linux / BSD: `$XDG_DATA_HOME/essencia`, falling back to
///   `$HOME/.local/share/essencia`.
/// * macOS: `$HOME/Library/Application Support/essencia`.
/// * Windows: `%LOCALAPPDATA%\essencia`, falling back to
///   `%USERPROFILE%\AppData\Local\essencia`.
///
/// Falls back to `./essencia-data` only if the OS provides none of the
/// expected environment variables.
pub fn default_data_dir() -> PathBuf {
    resolve_data_dir(
        std::env::consts::OS,
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        std::env::var_os("USERPROFILE").map(PathBuf::from),
    )
}

/// Resolve the default SQLite database file path inside [`default_data_dir`].
pub fn default_db_path() -> PathBuf {
    default_data_dir().join(DEFAULT_DB_FILENAME)
}

/// Resolve the default captured-media directory (`<data dir>/media`) where
/// screenshots, recordings, and clipboard images are written.
pub fn default_media_dir() -> PathBuf {
    default_data_dir().join(MEDIA_DIR_NAME)
}

/// Resolve the BLAKE3 blob-store directory (`<data dir>/blobs`) where
/// content-addressed media blobs live (Phase B3 / D9). Sync payloads carry
/// only the hash; each device resolves it against its own blobs directory.
pub fn default_blobs_dir() -> PathBuf {
    default_data_dir().join(BLOBS_DIR_NAME)
}

/// Resolve the local AI models directory (`<data dir>/models`) where the
/// curated GGUF/ggml catalog artifacts are downloaded.
pub fn default_models_dir() -> PathBuf {
    default_data_dir().join("models")
}

/// Resolve the engine-runtime bin directory (`<data dir>/bin`) where
/// `llama-server` / whisper binaries are installed by the 1-click installer.
pub fn default_bin_dir() -> PathBuf {
    default_data_dir().join("bin")
}

/// Resolve the workspace-backup exports directory (`<data dir>/exports`)
/// where the 1-click Markdown + JSON backup writes timestamped folders.
pub fn default_exports_dir() -> PathBuf {
    default_data_dir().join(EXPORTS_DIR_NAME)
}

/// Rename the pre-rename `open-essential` data directory — and its legacy
/// `open-essential.db` plus SQLite `-wal`/`-shm` sidecars — to the new
/// `essencia` location so existing user data upgrades seamlessly.
///
/// Idempotent: a no-op when the `essencia` directory already exists (never
/// clobbers live data) or when no legacy directory is present. Returns
/// `Ok(true)` only when data was actually migrated.
pub fn migrate_legacy_data_dir() -> std::io::Result<bool> {
    migrate_legacy_data_dir_at(&default_data_dir())
}

/// Pure, unit-testable core of [`migrate_legacy_data_dir`]: the legacy
/// directory is the sibling of `new_dir` named [`LEGACY_APP_DATA_DIR_NAME`].
pub fn migrate_legacy_data_dir_at(new_dir: &Path) -> std::io::Result<bool> {
    if new_dir.exists() {
        return Ok(false);
    }
    let legacy_dir = new_dir.with_file_name(LEGACY_APP_DATA_DIR_NAME);
    if !legacy_dir.is_dir() {
        return Ok(false);
    }
    std::fs::rename(&legacy_dir, new_dir)?;
    rename_legacy_db_files(new_dir)?;
    Ok(true)
}

/// Rename legacy `open-essential.db` plus its SQLite `-wal`/`-shm` sidecars
/// inside `dir` to the new `essencia.db` names. Missing files are skipped.
pub fn rename_legacy_db_files(dir: &Path) -> std::io::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let legacy = dir.join(format!("{LEGACY_DB_FILENAME}{suffix}"));
        if legacy.exists() {
            std::fs::rename(&legacy, dir.join(format!("{DEFAULT_DB_FILENAME}{suffix}")))?;
        }
    }
    Ok(())
}

/// Pure, unit-testable path resolver parameterized by OS and environment values.
pub fn resolve_data_dir(
    os: &str,
    xdg_data_home: Option<PathBuf>,
    home: Option<PathBuf>,
    local_app_data: Option<PathBuf>,
    user_profile: Option<PathBuf>,
) -> PathBuf {
    let non_empty = |p: Option<PathBuf>| p.filter(|path| !path.as_os_str().is_empty());

    match os {
        "macos" => {
            if let Some(home) = non_empty(home) {
                return home
                    .join("Library")
                    .join("Application Support")
                    .join(APP_DATA_DIR_NAME);
            }
        }
        "windows" => {
            if let Some(local) = non_empty(local_app_data) {
                return local.join(APP_DATA_DIR_NAME);
            }
            if let Some(profile) = non_empty(user_profile) {
                return profile
                    .join("AppData")
                    .join("Local")
                    .join(APP_DATA_DIR_NAME);
            }
        }
        _ => {
            if let Some(xdg) = non_empty(xdg_data_home) {
                return xdg.join(APP_DATA_DIR_NAME);
            }
            if let Some(home) = non_empty(home) {
                return home.join(".local").join("share").join(APP_DATA_DIR_NAME);
            }
        }
    }

    PathBuf::from(format!("{APP_DATA_DIR_NAME}-data"))
}

fn validate_external_url(url: &str) -> Result<(), String> {
    if url.starts_with("https://") || url.starts_with("http://") {
        Ok(())
    } else {
        Err(format!("unsupported external URL scheme: {url}"))
    }
}

/// Open an `http://` or `https://` URL in the user's default browser without
/// blocking the caller or adding any crate dependencies.
pub fn open_external_url(url: &str) -> Result<(), String> {
    validate_external_url(url)?;
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        return Err("opening external URLs is not supported on this platform".to_owned());
    }
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("failed to open external URL: {err}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_prefers_xdg_data_home_then_falls_back_to_home() {
        let with_xdg = resolve_data_dir(
            "linux",
            Some(PathBuf::from("/custom/xdg")),
            Some(PathBuf::from("/home/alice")),
            None,
            None,
        );
        assert_eq!(with_xdg, PathBuf::from("/custom/xdg/essencia"));

        let empty_xdg = resolve_data_dir(
            "linux",
            Some(PathBuf::new()),
            Some(PathBuf::from("/home/alice")),
            None,
            None,
        );
        assert_eq!(
            empty_xdg,
            PathBuf::from("/home/alice/.local/share/essencia")
        );
    }

    #[test]
    fn macos_uses_library_application_support() {
        let dir = resolve_data_dir(
            "macos",
            Some(PathBuf::from("/ignored")),
            Some(PathBuf::from("/Users/alice")),
            None,
            None,
        );
        assert_eq!(
            dir,
            PathBuf::from("/Users/alice/Library/Application Support/essencia")
        );
    }

    #[test]
    fn windows_prefers_local_app_data_then_user_profile() {
        let with_local = resolve_data_dir(
            "windows",
            None,
            None,
            Some(PathBuf::from("C:/Users/Alice/AppData/Local")),
            Some(PathBuf::from("C:/Users/Alice")),
        );
        assert_eq!(
            with_local,
            PathBuf::from("C:/Users/Alice/AppData/Local/essencia")
        );

        let with_profile = resolve_data_dir(
            "windows",
            None,
            None,
            None,
            Some(PathBuf::from("C:/Users/Alice")),
        );
        assert_eq!(
            with_profile,
            PathBuf::from("C:/Users/Alice/AppData/Local/essencia")
        );
    }

    #[test]
    fn missing_env_falls_back_gracefully() {
        assert_eq!(
            resolve_data_dir("linux", None, None, None, None),
            PathBuf::from("essencia-data")
        );
        assert!(default_db_path().ends_with(DEFAULT_DB_FILENAME));
    }

    #[test]
    fn default_media_dir_is_the_media_subdirectory_of_the_data_dir() {
        let media = default_media_dir();
        assert!(media.starts_with(default_data_dir()));
        assert!(media.ends_with(MEDIA_DIR_NAME));
    }

    #[test]
    fn default_blobs_dir_is_the_blobs_subdirectory_of_the_data_dir() {
        let blobs = default_blobs_dir();
        assert!(blobs.starts_with(default_data_dir()));
        assert!(blobs.ends_with(BLOBS_DIR_NAME));
    }

    #[test]
    fn default_exports_dir_is_the_exports_subdirectory_of_the_data_dir() {
        let exports = default_exports_dir();
        assert!(exports.starts_with(default_data_dir()));
        assert!(exports.ends_with(EXPORTS_DIR_NAME));
    }

    fn unique_temp_root(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("wall clock after 1970")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "essencia-migrate-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create temp root");
        root
    }

    #[test]
    fn migrate_legacy_data_dir_renames_dir_and_db_files() {
        let root = unique_temp_root("rename");
        let new_dir = root.join(APP_DATA_DIR_NAME);
        let legacy_dir = root.join(LEGACY_APP_DATA_DIR_NAME);
        std::fs::create_dir_all(legacy_dir.join(MEDIA_DIR_NAME)).expect("legacy media dir");
        std::fs::write(legacy_dir.join(LEGACY_DB_FILENAME), b"db").expect("legacy db");
        std::fs::write(legacy_dir.join(format!("{LEGACY_DB_FILENAME}-wal")), b"wal").expect("wal");
        std::fs::write(legacy_dir.join(format!("{LEGACY_DB_FILENAME}-shm")), b"shm").expect("shm");

        assert!(migrate_legacy_data_dir_at(&new_dir).expect("migrate"));
        assert!(!legacy_dir.exists(), "legacy directory renamed away");
        assert!(new_dir.join(DEFAULT_DB_FILENAME).exists());
        assert!(new_dir.join(format!("{DEFAULT_DB_FILENAME}-wal")).exists());
        assert!(new_dir.join(format!("{DEFAULT_DB_FILENAME}-shm")).exists());
        assert!(
            new_dir.join(MEDIA_DIR_NAME).is_dir(),
            "media/ survives migration"
        );

        assert!(
            !migrate_legacy_data_dir_at(&new_dir).expect("second migrate"),
            "migration is idempotent",
        );
        std::fs::remove_dir_all(&root).expect("cleanup temp root");
    }

    #[test]
    fn migrate_legacy_data_dir_is_noop_without_legacy_directory() {
        let root = unique_temp_root("noop");
        let new_dir = root.join(APP_DATA_DIR_NAME);
        assert!(!migrate_legacy_data_dir_at(&new_dir).expect("noop"));
        assert!(!new_dir.exists(), "no directory invented by the no-op");
        std::fs::remove_dir_all(&root).expect("cleanup temp root");
    }

    #[test]
    fn migrate_legacy_data_dir_never_clobbers_existing_essencia_dir() {
        let root = unique_temp_root("clobber");
        let new_dir = root.join(APP_DATA_DIR_NAME);
        let legacy_dir = root.join(LEGACY_APP_DATA_DIR_NAME);
        std::fs::create_dir_all(&new_dir).expect("new dir");
        std::fs::create_dir_all(&legacy_dir).expect("legacy dir");
        std::fs::write(new_dir.join(DEFAULT_DB_FILENAME), b"new").expect("new db");
        std::fs::write(legacy_dir.join(LEGACY_DB_FILENAME), b"old").expect("legacy db");

        assert!(!migrate_legacy_data_dir_at(&new_dir).expect("skip"));
        assert!(legacy_dir.exists(), "legacy directory left untouched");
        assert_eq!(
            std::fs::read(new_dir.join(DEFAULT_DB_FILENAME)).expect("read new db"),
            "new".as_bytes(),
            "live data untouched",
        );
        std::fs::remove_dir_all(&root).expect("cleanup temp root");
    }

    #[test]
    fn validate_external_url_allows_only_http_and_https() {
        assert!(validate_external_url("https://github.com/jinxojin/essencia-desktop").is_ok());
        assert!(validate_external_url("http://127.0.0.1:8080").is_ok());
        assert!(validate_external_url("").is_err());
        assert!(validate_external_url("file:///etc/passwd").is_err());
        assert!(validate_external_url("javascript:alert(1)").is_err());
    }
}
