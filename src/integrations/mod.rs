//! Layer 4 (boundary stub) — external integrations (MCP, HTTP, keyring).
//! No implementation in Phase 1; `ui` must not import this layer.

/// Registry placeholder for enabled integrations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntegrationRegistry {
    /// Names of enabled integrations (empty in Phase 1).
    pub enabled: Vec<&'static str>,
}

impl IntegrationRegistry {
    /// An empty registry — no integrations enabled in Phase 1.
    pub fn new() -> Self {
        Self::default()
    }
}
