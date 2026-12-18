pub mod apps;
pub mod autostart;
pub mod clipboard;
pub mod hotkey;
pub mod open;
pub mod paths;
#[cfg(all(unix, not(target_os = "macos")))]
pub mod portal_identity;
pub mod system;
#[cfg(all(unix, not(target_os = "macos")))]
pub mod tray;
#[cfg(windows)]
#[path = "tray_windows.rs"]
pub mod tray;
#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
#[path = "tray_stub.rs"]
pub mod tray;
#[cfg(all(unix, not(target_os = "macos")))]
pub mod wayland_activation;
