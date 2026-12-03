//! Layer 5 (boundary stub) — business services above persistence and
//! integrations. `app` coordinates through this layer in later phases.

/// Placeholder registry for application services.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServiceRegistry;

impl ServiceRegistry {
    /// An empty registry — no services registered in Phase 1.
    pub fn new() -> Self {
        Self
    }
}
