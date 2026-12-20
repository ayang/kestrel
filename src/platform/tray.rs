//! Linux StatusNotifierItem (AppIndicator) integration.
//!
//! GNOME only shows these icons when the AppIndicator/KStatusNotifierItem
//! shell extension is installed and enabled. The tray icon toggles the
//! launcher; on Wayland it forwards the host's XDG activation token so the
//! compositor can restore a minimized window.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use ksni::blocking::TrayMethods;
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Icon, Tray};

type ToggleCallback = Arc<dyn Fn(Option<String>) + Send + Sync>;
type SettingsCallback = Arc<dyn Fn(Option<String>) + Send + Sync>;
type QuitCallback = Arc<dyn Fn() + Send + Sync>;

/// Taskbar-tab visibility is controlled by the window's skip-taskbar attribute
/// on X11/Wayland; there is no portable runtime hook to toggle it later.
pub fn set_taskbar_tab_visible(_visible: bool) -> bool {
    true
}

/// On X11/Wayland the regular minimize viewport command already hides the
/// window from the screen; skip-taskbar at creation keeps it out of the panel.
pub fn minimize_to_tray() {}

struct KestrelTray {
    toggle: ToggleCallback,
    settings: SettingsCallback,
    quit: QuitCallback,
    icons: Vec<Icon>,
}

impl KestrelTray {
    fn new(toggle: ToggleCallback, settings: SettingsCallback, quit: QuitCallback) -> Self {
        Self {
            toggle,
            settings,
            quit,
            icons: tray_icons(),
        }
    }
}

fn argb_icon(size: u32) -> Icon {
    let icon = crate::icons::app_icon_sized(size);
    let data = icon
        .rgba
        .chunks_exact(4)
        .flat_map(|pixel| [pixel[3], pixel[0], pixel[1], pixel[2]])
        .collect();
    Icon {
        width: icon.width as i32,
        height: icon.height as i32,
        data,
    }
}

fn tray_icons() -> Vec<Icon> {
    [16, 22, 24, 32, 48, 64, 256]
        .into_iter()
        .map(argb_icon)
        .collect()
}

fn event_activation_token() -> Option<String> {
    ksni::current_xdg_activation_token().or_else(|| {
        // KDE may deliver the token just after the tray event.
        std::thread::sleep(Duration::from_millis(1));
        ksni::current_xdg_activation_token()
    })
}

impl Tray for KestrelTray {
    const MENU_ON_ACTIVATE: bool = false;

    fn id(&self) -> String {
        crate::APP_ID.into()
    }

    fn title(&self) -> String {
        "Kestrel".into()
    }

    /// Leave the themed icon name empty: Kestrel ships no system-wide icon
    /// theme entry on most Linux installs, so hosts that prefer `IconName`
    /// would show a missing-icon placeholder (often three dots) instead of
    /// our ARGB pixmaps.
    fn icon_name(&self) -> String {
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Kestrel".into(),
            description: crate::i18n::tr("Kestrel launcher").into(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let token = event_activation_token();
        (self.toggle)(token);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: crate::i18n::tr("Show / Hide Kestrel").into(),
                activate: Box::new(|tray: &mut KestrelTray| {
                    let token = event_activation_token();
                    (tray.toggle)(token);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: crate::i18n::tr("Settings…").into(),
                activate: Box::new(|tray: &mut KestrelTray| {
                    let token = event_activation_token();
                    (tray.settings)(token);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: crate::i18n::tr("Quit Kestrel").into(),
                activate: Box::new(|tray: &mut KestrelTray| (tray.quit)()),
                ..Default::default()
            }
            .into(),
        ]
    }
}

static TRAY_SERVICE: OnceLock<Mutex<Option<ksni::blocking::Handle<KestrelTray>>>> = OnceLock::new();

/// Start the StatusNotifierItem service. The returned handle is kept in a
/// process-lifetime slot so dropping it cannot stop the tray service.
pub fn spawn(
    toggle: ToggleCallback,
    settings: SettingsCallback,
    quit: QuitCallback,
) -> Result<(), String> {
    let slot = TRAY_SERVICE.get_or_init(|| Mutex::new(None));
    let mut guard = slot
        .lock()
        .map_err(|_| "the tray service lock is poisoned".to_string())?;
    if guard.is_some() {
        return Ok(());
    }
    let tray = KestrelTray::new(toggle, settings, quit);
    let spawned = if crate::platform::portal_identity::running_in_sandbox() {
        tray.disable_dbus_name(true).spawn()
    } else {
        tray.spawn()
    };
    let handle = spawned.map_err(|error| {
        format!(
            "System tray icon unavailable ({error}). On GNOME, install and enable \
             the AppIndicator/KStatusNotifierItem extension \
             (for example gnome-shell-extension-appindicator)."
        )
    })?;
    *guard = Some(handle);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn test_tray(
        toggles: Arc<AtomicUsize>,
        settings: Arc<AtomicUsize>,
        quits: Arc<AtomicUsize>,
    ) -> KestrelTray {
        let toggle: ToggleCallback = {
            let toggles = toggles.clone();
            Arc::new(move |_token| {
                toggles.fetch_add(1, Ordering::SeqCst);
            })
        };
        let settings: SettingsCallback = Arc::new(move |_token| {
            settings.fetch_add(1, Ordering::SeqCst);
        });
        let quit: QuitCallback = Arc::new(move || {
            quits.fetch_add(1, Ordering::SeqCst);
        });
        KestrelTray::new(toggle, settings, quit)
    }

    #[test]
    fn tray_uses_pixmaps_without_a_missing_theme_icon_name() {
        let tray = test_tray(
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        assert!(tray.icon_name().is_empty());
        assert!(!tray.icon_pixmap().is_empty());
    }

    #[test]
    fn pixmaps_are_argb_and_cover_panel_sizes() {
        let tray = test_tray(
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        let icons = tray.icon_pixmap();
        assert!(icons.iter().any(|icon| icon.width == 22));
        assert!(icons.iter().any(|icon| icon.width == 256));
        for icon in &icons {
            assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
        }
        let source = crate::icons::app_icon_sized(16);
        let center = (8 * 16 + 8) * 4;
        let pixmap = icons.iter().find(|icon| icon.width == 16).unwrap();
        assert_eq!(pixmap.data[center], source.rgba[center + 3]);
        assert_eq!(pixmap.data[center + 1], source.rgba[center]);
        assert_eq!(pixmap.data[center + 2], source.rgba[center + 1]);
        assert_eq!(pixmap.data[center + 3], source.rgba[center + 2]);
    }

    #[test]
    fn activate_and_menu_toggle_settings_or_quit() {
        let toggles = Arc::new(AtomicUsize::new(0));
        let settings = Arc::new(AtomicUsize::new(0));
        let quits = Arc::new(AtomicUsize::new(0));
        let mut tray = test_tray(toggles.clone(), settings.clone(), quits.clone());
        tray.activate(0, 0);
        assert_eq!(toggles.load(Ordering::SeqCst), 1);

        let menu = tray.menu();
        assert!(matches!(
            &menu[0],
            MenuItem::Standard(item) if item.label == "Show / Hide Kestrel"
        ));
        assert!(matches!(
            &menu[1],
            MenuItem::Standard(item) if item.label == "Settings…"
        ));
        assert!(matches!(&menu[2], MenuItem::Separator));
        assert!(matches!(
            &menu[3],
            MenuItem::Standard(item) if item.label == "Quit Kestrel"
        ));

        if let MenuItem::Standard(item) = &menu[0] {
            (item.activate)(&mut tray);
        }
        if let MenuItem::Standard(item) = &menu[1] {
            (item.activate)(&mut tray);
        }
        if let MenuItem::Standard(item) = &menu[3] {
            (item.activate)(&mut tray);
        }
        assert_eq!(toggles.load(Ordering::SeqCst), 2);
        assert_eq!(settings.load(Ordering::SeqCst), 1);
        assert_eq!(quits.load(Ordering::SeqCst), 1);
    }
}
