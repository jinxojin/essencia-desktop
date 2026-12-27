//! Layer 2 — Iced 0.14 UI shell.
//!
//! Depends on [`crate::app`] and `iced` only. This layer must never import
//! `crate::database`, `crate::integrations`, or `crate::services`.

pub mod components;
mod focus;
pub mod icons;
pub mod keyboard;
mod launch;
pub mod motion;
mod shell;
#[cfg(test)]
mod tests;
pub mod theme;
mod update;
pub mod views;
mod windows;

pub use focus::*;
pub use launch::*;
pub use shell::*;
pub use update::*;
pub use windows::*;
