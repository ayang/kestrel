#![cfg(all(unix, not(target_os = "macos")))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kestrel::platform::hotkey::{HotkeyService, HotkeyStatus};

fn wait_for_bound(service: &mut HotkeyService, expected: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        if let Some(status) = service.take_status() {
            match status {
                HotkeyStatus::Bound { requested, trigger } => {
                    assert_eq!(requested, expected, "bound an unexpected request");
                    return trigger;
                }
                HotkeyStatus::Failed { requested, message } => {
                    panic!("portal failed for {requested}: {message}");
                }
            }
        }
        if Instant::now() >= deadline {
            panic!(
                "timed out waiting for the Wayland GlobalShortcuts portal; \
                 the desktop may be showing a confirmation dialog"
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wait_for_activation(activated: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !activated.load(Ordering::SeqCst) {
        if Instant::now() >= deadline {
            panic!("portal bound the shortcut but no Activated signal arrived");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Manual integration probe for desktops that implement the XDG
/// GlobalShortcuts portal. Run it inside a Wayland session (or a headless
/// compositor with the portal backend active):
///
/// ```text
/// WAYLAND_DISPLAY=wayland-0 cargo test --test portal_probe -- --ignored --nocapture
/// ```
///
/// The desktop may display a confirmation dialog, so this is intentionally not
/// part of the regular test run. Test fixtures can set
/// `KESTREL_PORTAL_PROBE_EXPECT_ACTIVATION=1` and
/// `KESTREL_PORTAL_PROBE_REBIND=1` when they also synthesize Activated signals
/// and a second BindShortcuts request.
///
/// Without a real desktop, the Python fixture
/// `tests/fixtures/mock_global_shortcuts.py` auto-accepts the portal calls and
/// emits an `activation_token`; run it in a session bus and set
/// `KESTREL_PORTAL_PROBE_EXPECT_TOKEN=1` to verify token capture too. The
/// fixture needs the optional `dbus-python` and `PyGObject` packages.
#[test]
#[ignore = "requires a live Wayland GlobalShortcuts portal"]
fn wayland_portal_binds_preferred_shortcut() {
    let activated = Arc::new(AtomicBool::new(false));
    let activated_by_shortcut = activated.clone();
    let activation_tokens = Arc::new(Mutex::new(Vec::<String>::new()));
    let tokens_for_waker = activation_tokens.clone();
    let mut service = HotkeyService::with_wakers(
        Arc::new(move |token: Option<String>| {
            if let Some(token) = token {
                tokens_for_waker
                    .lock()
                    .expect("activation token lock")
                    .push(token);
            }
            activated_by_shortcut.store(true, Ordering::SeqCst);
        }),
        Arc::new(|| {}),
    );
    assert!(
        service.is_portal(),
        "set WAYLAND_DISPLAY to a live Wayland session before running this probe"
    );
    service.register("Alt+Space").expect("queue portal request");
    let trigger = wait_for_bound(&mut service, "Alt+Space");
    eprintln!("portal bound Alt+Space as {trigger}");
    let expect_activation = std::env::var_os("KESTREL_PORTAL_PROBE_EXPECT_ACTIVATION").is_some();
    if expect_activation {
        wait_for_activation(&activated);
        eprintln!("portal activation signal reached the waker");
    }
    if std::env::var_os("KESTREL_PORTAL_PROBE_EXPECT_TOKEN").is_some() {
        let tokens = activation_tokens.lock().expect("activation token lock");
        assert!(
            tokens.iter().any(|token| !token.is_empty()),
            "Activated arrived without an activation token"
        );
        eprintln!("activation token reached the waker: {tokens:?}");
    }
    if std::env::var_os("KESTREL_PORTAL_PROBE_REBIND").is_some() {
        activated.store(false, Ordering::SeqCst);
        service
            .register("Ctrl+Shift+K")
            .expect("queue rebind request");
        let trigger = wait_for_bound(&mut service, "Ctrl+Shift+K");
        eprintln!("portal rebound Ctrl+Shift+K as {trigger}");
        if expect_activation {
            wait_for_activation(&activated);
            eprintln!("rebound shortcut activation reached the waker");
        }
    }
}
