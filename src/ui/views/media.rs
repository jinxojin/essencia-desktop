//! Embedded synthetic sample imagery AND real disk-captured images for the
//! Essential Space views.
//!
//! The five PNG assets under `assets/samples/` are 100% synthetic, generic,
//! and generated locally (no personal or copyrighted material). They are
//! embedded with `include_bytes!` so the demo runs fully offline and the
//! images stay in lockstep with the sample dataset in
//! `crate::integrations::mock`. Unknown keys that name an existing file on
//! disk (real captured screenshots) resolve to a cached
//! `Handle::from_path`, so Library cards and the Detail Inspector render
//! real media without texture churn.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use iced::widget::image::Handle;

/// Keys of every embedded synthetic sample image.
pub const IMAGE_KEYS: [&str; 5] = [
    "calendar_invite",
    "code_snippet",
    "espresso_recipe",
    "benchmark_chart",
    "desk_blueprint",
];

const CALENDAR_INVITE: &[u8] = include_bytes!("../../../assets/samples/calendar_invite.png");
const CODE_SNIPPET: &[u8] = include_bytes!("../../../assets/samples/code_snippet.png");
const ESPRESSO_RECIPE: &[u8] = include_bytes!("../../../assets/samples/espresso_recipe.png");
const BENCHMARK_CHART: &[u8] = include_bytes!("../../../assets/samples/benchmark_chart.png");
const DESK_BLUEPRINT: &[u8] = include_bytes!("../../../assets/samples/desk_blueprint.png");

static CALENDAR_INVITE_HANDLE: OnceLock<Handle> = OnceLock::new();
static CODE_SNIPPET_HANDLE: OnceLock<Handle> = OnceLock::new();
static ESPRESSO_RECIPE_HANDLE: OnceLock<Handle> = OnceLock::new();
static BENCHMARK_CHART_HANDLE: OnceLock<Handle> = OnceLock::new();
static DESK_BLUEPRINT_HANDLE: OnceLock<Handle> = OnceLock::new();

/// Process-wide cache of disk-image handles keyed by the path string, so
/// every frame reuses the same `Handle` (and therefore the same texture
/// `Id`) for a captured PNG instead of re-decoding it.
static DISK_HANDLE_CACHE: OnceLock<Mutex<HashMap<String, Handle>>> = OnceLock::new();

/// Raw embedded bytes for one sample image key, if the key is known.
#[cfg(test)]
fn sample_image_bytes(key: &str) -> Option<&'static [u8]> {
    match key {
        "calendar_invite" => Some(CALENDAR_INVITE),
        "code_snippet" => Some(CODE_SNIPPET),
        "espresso_recipe" => Some(ESPRESSO_RECIPE),
        "benchmark_chart" => Some(BENCHMARK_CHART),
        "desk_blueprint" => Some(DESK_BLUEPRINT),
        _ => None,
    }
}

/// Return a cached `iced` image handle for one synthetic sample key or,
/// when the key names an existing file on disk, for that captured image.
///
/// `Handle::from_bytes` mints a new unique `Id` on every call; caching each
/// handle in a process-wide [`OnceLock`] keeps the `Id` stable across frames
/// so Iced's GPU texture cache never evicts, re-decodes, or flickers images
/// during animations or typing. Disk paths are cached in a shared map for
/// the same reason.
///
/// Returns `None` for unknown keys that are not readable files so callers
/// can fall back gracefully.
pub fn sample_image_handle(key: &str) -> Option<Handle> {
    let handle = match key {
        "calendar_invite" => {
            CALENDAR_INVITE_HANDLE.get_or_init(|| Handle::from_bytes(CALENDAR_INVITE))
        }
        "code_snippet" => CODE_SNIPPET_HANDLE.get_or_init(|| Handle::from_bytes(CODE_SNIPPET)),
        "espresso_recipe" => {
            ESPRESSO_RECIPE_HANDLE.get_or_init(|| Handle::from_bytes(ESPRESSO_RECIPE))
        }
        "benchmark_chart" => {
            BENCHMARK_CHART_HANDLE.get_or_init(|| Handle::from_bytes(BENCHMARK_CHART))
        }
        "desk_blueprint" => {
            DESK_BLUEPRINT_HANDLE.get_or_init(|| Handle::from_bytes(DESK_BLUEPRINT))
        }
        _ => return disk_image_handle(key),
    };
    Some(handle.clone())
}

/// Resolve a real capture path on disk to a stable cached image `Handle`.
///
/// Paths with a file extension use `Handle::from_path`; extensionless files
/// (such as content-addressed BLAKE3 peer-sync blobs under `blobs/<hex>`) are
/// loaded via `Handle::from_bytes` so Iced decodes from magic bytes (JPEG,
/// PNG, WebP, etc.) instead of failing extension-based format detection.
fn disk_image_handle(key: &str) -> Option<Handle> {
    let path = Path::new(key);
    if !path.is_file() {
        return None;
    }
    let cache = DISK_HANDLE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    // A poisoned cache only means some earlier caller panicked mid-insert;
    // the handles already cached are still valid, so keep serving them.
    let mut map = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(handle) = map.get(key) {
        return Some(handle.clone());
    }
    let handle = if path.extension().is_some() {
        Handle::from_path(path.to_path_buf())
    } else {
        let bytes = std::fs::read(path).ok()?;
        Handle::from_bytes(bytes)
    };
    map.insert(key.to_owned(), handle.clone());
    Some(handle)
}

#[cfg(test)]
mod tests {
    use super::{IMAGE_KEYS, sample_image_bytes, sample_image_handle};

    /// Minimal valid 1x1 transparent PNG used for disk-handle tests.
    const MINIMAL_TEST_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xfc,
        0xcf, 0xc0, 0x50, 0x0f, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xa9, 0x8c, 0x21, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn every_embedded_asset_starts_with_a_png_header() {
        for key in IMAGE_KEYS {
            let bytes = sample_image_bytes(key).expect("embedded asset for key");
            assert!(bytes.len() > 1_000, "asset too small: {key}");
            assert_eq!(
                &bytes[..8],
                b"\x89PNG\r\n\x1a\n",
                "bad PNG signature for {key}"
            );
        }
    }

    #[test]
    fn handles_are_built_for_all_five_keys_and_rejected_otherwise() {
        for key in IMAGE_KEYS {
            let first = sample_image_handle(key).expect("handle for key");
            let second = sample_image_handle(key).expect("cached handle for key");
            assert_eq!(
                first.id(),
                second.id(),
                "handle id must remain stable across frames to prevent GPU texture flicker for {key}"
            );
        }
        assert!(sample_image_handle("no-such-image").is_none());
    }

    #[test]
    fn real_disk_png_paths_get_stable_cached_handles() {
        let path =
            std::env::temp_dir().join(format!("essencia-disk-image-{}.png", std::process::id()));
        std::fs::write(&path, MINIMAL_TEST_PNG).expect("write temp png");
        let key = path.to_str().expect("utf-8 temp path");

        let first = sample_image_handle(key).expect("handle for disk path");
        let second = sample_image_handle(key).expect("cached disk handle");
        assert_eq!(
            first.id(),
            second.id(),
            "disk handle id must remain stable across frames to prevent texture flicker"
        );

        let _ = std::fs::remove_file(&path);
        assert!(sample_image_handle("/nonexistent/capture/none.png").is_none());
    }
}
