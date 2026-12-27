//! Essencia Desktop — local-first workspace in Iced 0.14 + SQLite.
//!
//! Five strict layers:
//! - [`app`] — pure Rust application core (state, messages, transitions). No Iced,
//!   no database, no integration imports.
//! - [`ui`] — Iced 0.14 shell: theme tokens, components, views. Never imports
//!   [`database`] or [`integrations`].
//! - [`services`] — business logic coordinating persistence, AI, sync, and OS adapters.
//! - [`database`] — local-first SQLite + FTS5 persistence layer.
//! - [`integrations`] — external world (HTTP downloads, OS keyring, local AI, peer transport).
//! - [`platform`] — OS/window-system adapters (screenshots, audio, clipboard, hardware, IPC).

pub mod app;
pub mod database;
pub mod integrations;
pub mod platform;
pub mod services;
#[cfg(test)]
mod test_support;
pub mod ui;
