#![cfg(all(unix, not(target_os = "macos")))]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Manual integration probe for the Linux StatusNotifierItem tray service.
///
/// Run inside a session with a StatusNotifierWatcher, for example the
/// AppIndicator extension's watcher or the fixture in
/// `tests/fixtures/mock_status_notifier_watcher.py`:
///
/// ```text
/// python3 tests/fixtures/mock_status_notifier_watcher.py &
/// cargo test --test tray_probe -- --ignored --nocapture
/// ```
#[test]
#[ignore = "requires a StatusNotifierWatcher on the session bus"]
fn tray_registers_with_status_notifier_watcher() {
    let toggles = Arc::new(AtomicUsize::new(0));
    let quits = Arc::new(AtomicUsize::new(0));
    let toggle: Arc<dyn Fn(Option<String>) + Send + Sync> = {
        let toggles = toggles.clone();
        Arc::new(move |_token| {
            toggles.fetch_add(1, Ordering::SeqCst);
        })
    };
    let quit: Arc<dyn Fn() + Send + Sync> = {
        let quits = quits.clone();
        Arc::new(move || {
            quits.fetch_add(1, Ordering::SeqCst);
        })
    };

    let settings: Arc<dyn Fn(Option<String>) + Send + Sync> = Arc::new(|_token| {});
    kestrel::platform::tray::spawn(toggle.clone(), settings.clone(), quit.clone())
        .expect("the StatusNotifierWatcher must accept the tray item");
    kestrel::platform::tray::spawn(toggle, settings, quit)
        .expect("tray spawning must be idempotent");
    // Give ksni's background service a moment to finish registration before
    // this short-lived test process exits.
    std::thread::sleep(Duration::from_millis(500));
    println!("tray registered with the StatusNotifierWatcher");
}
