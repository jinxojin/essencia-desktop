//! Embedded synthetic sample imagery for the Essential Space views.
//!
//! The five PNG assets under `assets/samples/` are 100% synthetic, generic,
//! and generated locally (no personal or copyrighted material). They are
//! embedded with `include_bytes!` so the demo runs fully offline and the
//! images stay in lockstep with the sample dataset in
//! `crate::integrations::mock`.

use std::sync::OnceLock;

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

/// Return a cached `iced` image handle for one synthetic sample key.
///
/// `Handle::from_bytes` mints a new unique `Id` on every call; caching each
/// handle in a process-wide [`OnceLock`] keeps the `Id` stable across frames
/// so Iced's GPU texture cache never evicts, re-decodes, or flickers images
/// during animations or typing.
///
/// Returns `None` for unknown keys so callers can fall back gracefully.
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
        _ => return None,
    };
    Some(handle.clone())
}

#[cfg(test)]
mod tests {
    use super::{IMAGE_KEYS, sample_image_bytes, sample_image_handle};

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
}
