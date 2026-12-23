//! PixHarbor library root. The binary in `main.rs` is a thin launcher.

// Several service/helper APIs exist for parity with GitNest and are used by
// the UI or by tests; keep them even when the current binary path does not
// call every one of them.
#![allow(dead_code)]

pub mod accounts;
pub mod logging;
pub mod config;
pub mod database;
pub mod image_cache;
pub mod images;
pub mod providers;
pub mod security;
pub mod services;
pub mod theme;
pub mod ui;
