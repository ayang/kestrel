//! Kestrel core library: a local-first launcher engine and extension runtime.

pub mod app;
pub mod calculator;
pub mod cli;
pub mod complete;
pub mod config;
pub mod extensions;
pub mod fileindex;
pub mod fonts;
pub mod fuzzy;
pub mod i18n;
pub mod icons;
pub mod ipc;
pub mod model;
pub mod pinyin;
pub mod platform;
pub mod preview;
pub mod search;
pub mod theme;
pub mod tools;
pub mod usage;
pub mod util;

/// Reverse-DNS application ID shared by the window, desktop entry and Wayland
/// portal host registration.
pub const APP_ID: &str = "dev.kestrel.Kestrel";

pub mod version {
    pub const VERSION: &str = env!("CARGO_PKG_VERSION");
}
