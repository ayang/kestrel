//! No system tray integration on this platform (macOS). The launcher falls
//! back to minimizing into the Dock.

pub fn set_taskbar_tab_visible(_visible: bool) -> bool {
    true
}

pub fn minimize_to_tray() {}
