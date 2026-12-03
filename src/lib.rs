//! Open Essential — Phase 1 scaffold.
//!
//! Five strict layers:
//! - [`app`] — pure Rust application core (state, messages, transitions). No Iced,
//!   no database, no integration imports.
//! - [`ui`] — Iced 0.14 shell: theme tokens, components, views. Never imports
//!   [`database`] or [`integrations`].
//! - [`services`] — business-logic boundary stub.
//! - [`database`] — persistence boundary stub.
//! - [`integrations`] — external integration (MCP, HTTP, keyring) boundary stub.
//! - [`platform`] — OS/wayland/window-system boundary stub.

pub mod app;
pub mod database;
pub mod integrations;
pub mod platform;
pub mod services;
pub mod ui;
