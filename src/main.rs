#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::sync::Arc;

use eframe::egui;

#[cfg(all(windows, not(debug_assertions)))]
mod windows_console {
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{
        GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        AttachConsole, FreeConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS,
        STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    fn invalid(handle: HANDLE) -> bool {
        handle.is_null() || handle == INVALID_HANDLE_VALUE
    }

    fn open_device(name: &str, access: u32) -> HANDLE {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            CreateFileW(
                wide.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null_mut(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        }
    }

    /// A release build uses the GUI subsystem so no console window appears.
    /// When a command is run from a terminal, reattach the standard streams to
    /// the parent console so CLI output still works.
    pub fn attach_parent_console() {
        unsafe {
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                return;
            }
            let stdout = GetStdHandle(STD_OUTPUT_HANDLE);
            if invalid(stdout) {
                let handle = open_device("CONOUT$", GENERIC_READ | GENERIC_WRITE);
                if !invalid(handle) {
                    SetStdHandle(STD_OUTPUT_HANDLE, handle);
                    SetStdHandle(STD_ERROR_HANDLE, handle);
                }
            }
            let stdin = GetStdHandle(STD_INPUT_HANDLE);
            if invalid(stdin) {
                let handle = open_device("CONIN$", GENERIC_READ | GENERIC_WRITE);
                if !invalid(handle) {
                    SetStdHandle(STD_INPUT_HANDLE, handle);
                }
            }
        }
    }

    pub fn detach_console() {
        unsafe {
            FreeConsole();
        }
    }
}

/// Run the window under XWayland when both Wayland and an X server are
/// available. winit's Wayland backend cannot unmap or reliably re-show an
/// existing root window, whereas XWayland windows keep normal X11
/// hide/show/focus semantics. Wayland portals (GlobalShortcuts, tray) are
/// still used for the session-level integrations.
#[cfg(all(unix, not(target_os = "macos")))]
fn prefer_xwayland_for_window() {
    let native_wayland = std::env::var("KESTREL_NATIVE_WAYLAND")
        .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes"))
        .unwrap_or(false);
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY")
        .map(|value| !value.is_empty())
        .unwrap_or(false);
    let has_x11 = std::env::var_os("DISPLAY")
        .map(|value| !value.is_empty())
        .unwrap_or(false);
    if native_wayland || !has_wayland || !has_x11 {
        return;
    }
    if x11rb::connect(None).is_err() {
        return;
    }
    std::env::set_var("KESTREL_WAYLAND_SESSION", "1");
    std::env::set_var("KESTREL_XWAYLAND_WINDOW", "1");
    std::env::remove_var("WAYLAND_DISPLAY");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(all(windows, not(debug_assertions)))]
    let attached_console = !args.is_empty() && {
        windows_console::attach_parent_console();
        true
    };
    if let Some(code) = kestrel::cli::run(&args) {
        std::process::exit(code);
    }
    #[cfg(all(windows, not(debug_assertions)))]
    if attached_console {
        windows_console::detach_console();
    }

    // Show an existing instance instead of creating a second launcher. This is
    // what makes a system shortcut bound to `kestrel --show` fast and reliable.
    if kestrel::ipc::send(kestrel::ipc::IpcMessage::Show) {
        return;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    prefer_xwayland_for_window();

    #[cfg(all(unix, not(target_os = "macos")))]
    if kestrel::platform::hotkey::wayland_session_active() {
        if let Err(error) = kestrel::platform::portal_identity::ensure_portal_desktop_entry() {
            eprintln!("kestrel: could not prepare the Wayland portal desktop entry: {error}");
        }
    }

    let wayland_session = {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            kestrel::platform::hotkey::wayland_session_active()
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            false
        }
    };
    let tray_platform = cfg!(any(windows, all(unix, not(target_os = "macos"))));
    let config = kestrel::config::Config::load();
    let xwayland_window = std::env::var_os("KESTREL_XWAYLAND_WINDOW").is_some();
    let hide_taskbar = kestrel::app::hide_to_tray_enabled(
        config.hide_to_tray,
        tray_platform,
        wayland_session && !xwayland_window,
    );
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Kestrel")
            .with_app_id(kestrel::APP_ID)
            .with_inner_size(kestrel::app::COMPACT_WINDOW_SIZE)
            .with_min_inner_size([480.0, 84.0])
            .with_resizable(true)
            .with_decorations(false)
            .with_transparent(true)
            .with_taskbar(!hide_taskbar)
            .with_icon(Arc::new(kestrel::icons::app_icon()))
            .with_always_on_top()
            .with_active(true),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Kestrel",
        options,
        Box::new(|cc| Ok(Box::new(kestrel::app::KestrelApp::new(cc)))),
    );
    if let Err(error) = result {
        eprintln!("kestrel: could not start the graphical interface: {error}");
        std::process::exit(1);
    }
}
