//! Kestrel core library: a local-first launcher engine and plugin runtime.

pub mod app;
pub mod calculator;
pub mod cli;
pub mod config;
pub mod fileindex;
pub mod fonts;
pub mod fuzzy;
pub mod icons;
pub mod ipc;
pub mod model;
pub mod platform;
pub mod search;
pub mod theme;
pub mod usage;
pub mod util;
pub mod workflows;

/// Reverse-DNS application ID shared by the window, desktop entry and Wayland
/// portal host registration.
pub const APP_ID: &str = "dev.kestrel.Kestrel";

pub mod version {
    pub const VERSION: &str = env!("CARGO_PKG_VERSION");
    /// Alfred-compatible workflow ABI version reported to plugin scripts.
    pub const ALFRED_ABI_VERSION: &str = "6.0.6";
}
