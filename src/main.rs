use std::sync::Arc;

use eframe::egui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = kestrel::cli::run(&args) {
        std::process::exit(code);
    }

    // Show an existing instance instead of creating a second launcher. This is
    // what makes a system shortcut bound to `kestrel --show` fast and reliable.
    if kestrel::ipc::send(kestrel::ipc::IpcMessage::Show) {
        return;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    if kestrel::platform::hotkey::wayland_session_active() {
        if let Err(error) = kestrel::platform::portal_identity::ensure_portal_desktop_entry() {
            eprintln!("kestrel: could not prepare the Wayland portal desktop entry: {error}");
        }
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Kestrel")
            .with_app_id(kestrel::APP_ID)
            .with_inner_size([760.0, 580.0])
            .with_min_inner_size([680.0, 500.0])
            .with_resizable(true)
            .with_decorations(false)
            .with_transparent(true)
            .with_taskbar(true)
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
