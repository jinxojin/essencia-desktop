//! Layer boundary stub — OS / Wayland / window-system detection.
//! Later phases may use `wayland-client`/xkb knowledge here; Phase 1 only
//! exposes a minimal target description.

/// The detected platform target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformTarget {
    /// Operating system identifier (std::env::consts::OS).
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
