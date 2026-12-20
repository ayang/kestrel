use std::sync::Arc;

#[cfg(all(unix, not(target_os = "macos")))]
use std::sync::Mutex;

use global_hotkey::hotkey::HotKey;
use global_hotkey::GlobalHotKeyManager;

#[cfg(all(unix, not(target_os = "macos")))]
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
#[cfg(all(unix, not(target_os = "macos")))]
use futures_util::StreamExt;
#[cfg(all(unix, not(target_os = "macos")))]
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

/// Parse a human-friendly accelerator such as `Ctrl+Space`, `Alt+Space` or
/// `Super+K`. The returned hotkey can be registered with `global-hotkey`.
pub fn parse_hotkey(spec: &str) -> Result<HotKey, String> {
    let mut normalized: Vec<String> = Vec::new();
    let tokens: Vec<&str> = spec
        .split('+')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return Err("Hotkey is empty".into());
    }
    for (index, token) in tokens.iter().enumerate() {
        let lower = token.to_ascii_lowercase();
        let is_last = index + 1 == tokens.len();
        let mapped = match lower.as_str() {
            "ctrl" | "control" => "control".to_string(),
            "alt" | "option" | "opt" => "alt".to_string(),
            "shift" => "shift".to_string(),
            "super" | "cmd" | "command" | "meta" | "win" | "windows" => "super".to_string(),
            "cmdorctrl" | "commandorcontrol" | "cmdorcontrol" | "commandorctrl" => {
                if cfg!(target_os = "macos") {
                    "super".to_string()
                } else {
                    "control".to_string()
                }
            }
            _ if is_last => map_key(token)?,
            _ => return Err(format!("Unknown modifier `{token}`")),
        };
        normalized.push(mapped);
    }
    normalized
        .join("+")
        .parse::<HotKey>()
        .map_err(|error| format!("Invalid hotkey: {error}"))
}

fn map_key(token: &str) -> Result<String, String> {
    let upper = token.to_ascii_uppercase();
    let mapped = match upper.as_str() {
        "SPACE" | "SPACEBAR" => "Space".to_string(),
        "ENTER" | "RETURN" => "Enter".to_string(),
        "ESC" | "ESCAPE" => "Escape".to_string(),
        "TAB" => "Tab".to_string(),
        "BACKSPACE" => "Backspace".to_string(),
        "UP" | "ARROWUP" => "ArrowUp".to_string(),
        "DOWN" | "ARROWDOWN" => "ArrowDown".to_string(),
        "LEFT" | "ARROWLEFT" => "ArrowLeft".to_string(),
        "RIGHT" | "ARROWRIGHT" => "ArrowRight".to_string(),
        "BACKTICK" | "BACKQUOTE" | "GRAVE" => "Backquote".to_string(),
        "," | "COMMA" => "Comma".to_string(),
        "." | "PERIOD" => "Period".to_string(),
        "/" | "SLASH" => "Slash".to_string(),
        ";" | "SEMICOLON" => "Semicolon".to_string(),
        "'" | "QUOTE" => "Quote".to_string(),
        "[" | "BRACKETLEFT" => "BracketLeft".to_string(),
        "]" | "BRACKETRIGHT" => "BracketRight".to_string(),
        "\\" | "BACKSLASH" => "Backslash".to_string(),
        "-" | "MINUS" => "Minus".to_string(),
        "=" | "EQUAL" => "Equal".to_string(),
        _ => token.to_string(),
    };
    Ok(mapped)
}

/// Standard display spelling for an accelerator.
pub fn display_hotkey(spec: &str) -> String {
    let mut parts = Vec::new();
    for token in spec.split('+').map(str::trim).filter(|t| !t.is_empty()) {
        let lower = token.to_ascii_lowercase();
        parts.push(match lower.as_str() {
            "control" => "Ctrl".to_string(),
            "alt" | "option" => {
                if cfg!(target_os = "macos") {
                    "Option".into()
                } else {
                    "Alt".into()
                }
            }
            "shift" => "Shift".to_string(),
            "super" | "meta" | "command" | "cmd" => {
                if cfg!(target_os = "macos") {
                    "Cmd".into()
                } else if cfg!(windows) {
                    "Win".into()
                } else {
                    "Super".into()
                }
            }
            _ => {
                let mut chars = token.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                }
            }
        });
    }
    parts.join("+")
}

/// Progress/result notifications for backends that register asynchronously
/// (currently the Wayland GlobalShortcuts portal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyStatus {
    /// The desktop accepted the shortcut. `trigger` is the user-facing
    /// description returned by the portal (it may be localized).
    Bound { requested: String, trigger: String },
    /// Registration failed or the user cancelled the portal dialog.
    Failed { requested: String, message: String },
}

fn portal_key_name(token: &str) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    let mapped = match lower.as_str() {
        "space" | "spacebar" => "space",
        "enter" | "return" => "Return",
        "esc" | "escape" => "Escape",
        "tab" => "Tab",
        "backspace" => "BackSpace",
        "up" | "arrowup" => "Up",
        "down" | "arrowdown" => "Down",
        "left" | "arrowleft" => "Left",
        "right" | "arrowright" => "Right",
        "backtick" | "backquote" | "grave" => "grave",
        "," | "comma" => "comma",
        "." | "period" => "period",
        "/" | "slash" => "slash",
        ";" | "semicolon" => "semicolon",
        "'" | "quote" => "apostrophe",
        "[" | "bracketleft" => "bracketleft",
        "]" | "bracketright" => "bracketright",
        "\\" | "backslash" => "backslash",
        "-" | "minus" => "minus",
        "=" | "equal" => "equal",
        "home" => "Home",
        "end" => "End",
        "insert" => "Insert",
        "delete" => "Delete",
        "pageup" => "Page_Up",
        "pagedown" => "Page_Down",
        "printscreen" | "print" => "Print",
        "pause" => "Pause",
        "capslock" => "Caps_Lock",
        "numlock" => "Num_Lock",
        "scrolllock" => "Scroll_Lock",
        _ => {
            if token.chars().count() == 1
                && token
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric())
            {
                return Some(token.to_ascii_lowercase());
            }
            if token
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
            {
                return Some(token.to_string());
            }
            return None;
        }
    };
    Some(mapped.to_string())
}

/// Convert Kestrel's human-friendly accelerator into the XDG shortcuts
/// specification syntax used by the GlobalShortcuts portal's
/// `preferred_trigger` field (for example `Alt+Space` -> `ALT+space`).
pub fn portal_trigger(spec: &str) -> Option<String> {
    let tokens: Vec<&str> = spec
        .split('+')
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let mut parts = Vec::with_capacity(tokens.len());
    for (index, token) in tokens.iter().enumerate() {
        let is_last = index + 1 == tokens.len();
        if is_last {
            parts.push(portal_key_name(token)?);
            continue;
        }
        let lower = token.to_ascii_lowercase();
        let modifier = match lower.as_str() {
            "ctrl" | "control" | "cmdorctrl" | "commandorcontrol" | "cmdorcontrol"
            | "commandorctrl" => "CTRL",
            "alt" | "option" | "opt" => "ALT",
            "shift" => "SHIFT",
            "super" | "cmd" | "command" | "meta" | "win" | "windows" => "LOGO",
            _ => return None,
        };
        parts.push(modifier.to_string());
    }
    Some(parts.join("+"))
}

/// Linux/egui drops the Super/Win modifier from its `Modifiers` struct. While
/// recording a shortcut, query the X11/XWayland keymap so Win+Key chords can be
/// represented as `Super+Key`.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn super_key_pressed() -> bool {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    let Ok((connection, _screen)) = x11rb::connect(None) else {
        return false;
    };
    let setup = connection.setup();
    let min_keycode = setup.min_keycode;
    let count = setup.max_keycode.saturating_sub(min_keycode) + 1;
    let Ok(cookie) = connection.get_keyboard_mapping(min_keycode, count) else {
        return false;
    };
    let Ok(mapping) = cookie.reply() else {
        return false;
    };
    let per_keycode = mapping.keysyms_per_keycode as usize;
    if per_keycode == 0 {
        return false;
    }
    let mut super_keycodes = Vec::new();
    for (index, keysyms) in mapping.keysyms.chunks(per_keycode).enumerate() {
        if keysyms
            .iter()
            .any(|keysym| matches!(*keysym, 0xffeb | 0xffec | 0xffe7 | 0xffe8))
        {
            super_keycodes.push(min_keycode.saturating_add(index as u8));
        }
    }
    if super_keycodes.is_empty() {
        return false;
    }
    let Ok(cookie) = connection.query_keymap() else {
        return false;
    };
    let Ok(keymap) = cookie.reply() else {
        return false;
    };
    super_keycodes.iter().any(|keycode| {
        let byte = (*keycode / 8) as usize;
        let bit = *keycode % 8;
        keymap
            .keys
            .get(byte)
            .is_some_and(|value| value & (1 << bit) != 0)
    })
}

/// Windows also drops the Win key from egui's `Modifiers`, so query the
/// asynchronous key state while recording a shortcut.
#[cfg(windows)]
pub fn super_key_pressed() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LWIN, VK_RWIN};
    unsafe { GetAsyncKeyState(VK_LWIN as i32) < 0 || GetAsyncKeyState(VK_RWIN as i32) < 0 }
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
pub fn super_key_pressed() -> bool {
    false
}

#[cfg(all(unix, not(target_os = "macos")))]
fn hotkey_token_keysym(token: &str) -> Option<u32> {
    let lower = token.to_ascii_lowercase();
    let named = match lower.as_str() {
        "space" | "spacebar" => 0x20,
        "enter" | "return" => 0xff0d,
        "esc" | "escape" => 0xff1b,
        "tab" => 0xff09,
        "backspace" => 0xff08,
        "up" | "arrowup" => 0xff52,
        "down" | "arrowdown" => 0xff54,
        "left" | "arrowleft" => 0xff51,
        "right" | "arrowright" => 0xff53,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "home" => 0xff50,
        "end" => 0xff57,
        "insert" => 0xff63,
        "delete" => 0xffff,
        "backtick" | "backquote" | "grave" => 0x60,
        "comma" | "," => 0x2c,
        "period" | "." => 0x2e,
        "slash" | "/" => 0x2f,
        "semicolon" | ";" => 0x3b,
        "quote" | "'" => 0x27,
        "bracketleft" | "[" => 0x5b,
        "bracketright" | "]" => 0x5d,
        "backslash" | "\\" => 0x5c,
        "minus" | "-" => 0x2d,
        "equal" | "=" => 0x3d,
        _ => 0,
    };
    if named != 0 {
        return Some(named);
    }
    let mut chars = token.chars();
    if let (Some(character), None) = (chars.next(), chars.next()) {
        if character.is_ascii_alphanumeric() {
            return Some(character as u32);
        }
    }
    if let Some(rest) = lower.strip_prefix('f') {
        if let Ok(number) = rest.parse::<u8>() {
            if (1..=24).contains(&number) {
                return Some(0xffbe + u32::from(number) - 1);
            }
        }
    }
    None
}

/// Whether the configured global shortcut's main key or any modifier is
/// currently held in X11/XWayland key state.
///
/// Returns `None` when the key state cannot be queried. After a global
/// shortcut activates, the desktop can swallow the key release while the
/// launcher window gains focus, leaving XWayland with a stuck key that repeats
/// into the search box and IME. Waiting for release before showing avoids that.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn hotkey_keys_pressed(spec: &str) -> Option<bool> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;

    let token = spec
        .split('+')
        .map(str::trim)
        .rfind(|token| !token.is_empty())?;
    let main_keysym = hotkey_token_keysym(token)?;
    let (connection, _screen) = x11rb::connect(None).ok()?;
    let setup = connection.setup();
    let first = setup.min_keycode;
    let max = setup.max_keycode;
    let count = max.checked_sub(first)?.checked_add(1)?;
    let mapping = connection
        .get_keyboard_mapping(first, count)
        .ok()?
        .reply()
        .ok()?;
    let per_keycode = usize::from(mapping.keysyms_per_keycode);
    if per_keycode == 0 {
        return None;
    }
    let keycode_count = usize::from(count).min(mapping.keysyms.len() / per_keycode);
    let find_keycode = |wanted: u32| -> Option<u8> {
        let find_column = |column: usize| -> Option<u8> {
            (0..keycode_count).find_map(|index| {
                let keysym = *mapping.keysyms.get(index * per_keycode + column)?;
                (keysym == wanted).then(|| first + index as u8)
            })
        };
        find_column(0).or_else(|| (1..per_keycode).find_map(find_column))
    };
    let main_keycode = find_keycode(main_keysym)?;
    let mut keycodes = vec![main_keycode];
    for keysym in [
        0xffe1, 0xffe2, 0xffe3, 0xffe4, 0xffe7, 0xffe8, 0xffe9, 0xffea, 0xffeb, 0xffec, 0xffed,
        0xffee,
    ] {
        if let Some(keycode) = find_keycode(keysym) {
            keycodes.push(keycode);
        }
    }
    let keymap = connection.query_keymap().ok()?.reply().ok()?;
    Some(keycodes.iter().any(|keycode| {
        let byte = usize::from(keycode / 8);
        let bit = keycode % 8;
        keymap
            .keys
            .get(byte)
            .is_some_and(|value| value & (1 << bit) != 0)
    }))
}

/// Owns the OS global hotkey registration. Registration failures are returned
/// to the caller and never crash the application.
pub struct HotkeyService {
    manager: Option<GlobalHotKeyManager>,
    current: Option<HotKey>,
    current_spec: Option<String>,
    pub error: Option<String>,
    #[cfg(all(unix, not(target_os = "macos")))]
    portal: bool,
    #[cfg(all(unix, not(target_os = "macos")))]
    portal_tx: Option<UnboundedSender<String>>,
    #[cfg(all(unix, not(target_os = "macos")))]
    portal_status: Arc<Mutex<Option<HotkeyStatus>>>,
    #[cfg(all(unix, not(target_os = "macos")))]
    activation_waker: Arc<dyn Fn(Option<String>) + Send + Sync>,
    #[cfg(all(unix, not(target_os = "macos")))]
    repaint_waker: Arc<dyn Fn() + Send + Sync>,
}

impl HotkeyService {
    pub fn new() -> Self {
        Self::with_wakers(Arc::new(|_token| {}), Arc::new(|| {}))
    }

    /// Construct the service with callbacks used by asynchronous backends.
    /// `activate` is called when the registered shortcut fires; `repaint`
    /// asks the UI to poll status changes without opening the launcher.
    pub fn with_wakers(
        activate: Arc<dyn Fn(Option<String>) + Send + Sync>,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if wayland_session_active() {
                return Self {
                    manager: None,
                    current: None,
                    current_spec: None,
                    error: None,
                    portal: true,
                    portal_tx: None,
                    portal_status: Arc::new(Mutex::new(None)),
                    activation_waker: activate,
                    repaint_waker: repaint,
                };
            }
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let _ = (&activate, &repaint);
        let (manager, error) = match GlobalHotKeyManager::new() {
            Ok(manager) => (Some(manager), None),
            Err(error) => (
                None,
                Some(format!(
                    "Global hotkeys are unavailable on this desktop session ({error}). \
                     Bind a system shortcut to `kestrel --show` instead."
                )),
            ),
        };
        Self {
            manager,
            current: None,
            current_spec: None,
            error,
            #[cfg(all(unix, not(target_os = "macos")))]
            portal: false,
            #[cfg(all(unix, not(target_os = "macos")))]
            portal_tx: None,
            #[cfg(all(unix, not(target_os = "macos")))]
            portal_status: Arc::new(Mutex::new(None)),
            #[cfg(all(unix, not(target_os = "macos")))]
            activation_waker: activate,
            #[cfg(all(unix, not(target_os = "macos")))]
            repaint_waker: repaint,
        }
    }

    /// True when the shortcut is managed by the Wayland GlobalShortcuts portal
    /// instead of an OS-level X11/Win32/macOS hotkey registration.
    pub fn is_portal(&self) -> bool {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            self.portal
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            false
        }
    }

    /// Take the latest asynchronous registration result, if any.
    pub fn take_status(&self) -> Option<HotkeyStatus> {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            self.portal_status
                .lock()
                .ok()
                .and_then(|mut status| status.take())
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            None
        }
    }

    pub fn register(&mut self, spec: &str) -> Result<(), String> {
        let hotkey = parse_hotkey(spec)?;
        let spec = spec.trim();
        #[cfg(all(unix, not(target_os = "macos")))]
        if self.portal {
            if portal_trigger(spec).is_none() {
                let message = format!(
                    "The shortcut `{spec}` cannot be expressed for the Wayland GlobalShortcuts portal. \
                     Try a combination such as Ctrl+Space or Alt+Space."
                );
                self.error = Some(message.clone());
                return Err(message);
            }
            self.error = None;
            if let Some(tx) = &self.portal_tx {
                if tx.send(spec.to_string()).is_ok() {
                    self.current_spec = Some(spec.to_string());
                    return Ok(());
                }
            }
            let (tx, rx) = mpsc::unbounded_channel();
            tx.send(spec.to_string())
                .map_err(|_| "Could not queue the Wayland shortcut request".to_string())?;
            spawn_portal_worker(
                rx,
                self.portal_status.clone(),
                self.activation_waker.clone(),
                self.repaint_waker.clone(),
            )?;
            self.portal_tx = Some(tx);
            self.current_spec = Some(spec.to_string());
            return Ok(());
        }
        if self.current == Some(hotkey) {
            return Ok(());
        }
        let Some(manager) = self.manager.as_ref() else {
            return Err(self
                .error
                .clone()
                .unwrap_or_else(|| "Global hotkeys are unavailable".into()));
        };
        if let Some(old) = self.current {
            let _ = manager.unregister(old);
        }
        match manager.register(hotkey) {
            Ok(()) => {
                self.current = Some(hotkey);
                self.current_spec = Some(spec.to_string());
                self.error = None;
                Ok(())
            }
            Err(error) => {
                let message = format!("Could not register global hotkey `{spec}`: {error}");
                self.error = Some(message.clone());
                // Try to restore the previous registration so the launcher stays usable.
                if let Some(old) = self.current {
                    let _ = manager.register(old);
                }
                Err(message)
            }
        }
    }

    pub fn current_spec(&self) -> Option<String> {
        self.current_spec
            .clone()
            .or_else(|| self.current.map(|hotkey| hotkey.into_string()))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
/// The portal stores a user's chosen shortcut per app id and shortcut id. A
/// new key combination gets a distinct id so desktops that remember the old
/// binding for an id still ask for (and apply) the new one.
fn portal_shortcut_id(spec: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in spec.trim().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("kestrel-show-{hash:016x}")
}

#[cfg(all(unix, not(target_os = "macos")))]
/// Whether the current session should route global shortcuts through the
/// Wayland GlobalShortcuts portal.
pub fn wayland_session_active() -> bool {
    let has_wayland_display = std::env::var_os("WAYLAND_DISPLAY")
        .map(|value| !value.is_empty())
        .unwrap_or(false);
    let session_is_wayland = std::env::var("XDG_SESSION_TYPE")
        .map(|value| value.eq_ignore_ascii_case("wayland"))
        .unwrap_or(false);
    // Set by main() before the window backend switches to XWayland, so portal
    // hotkeys and activation-token handling still follow the desktop session.
    let remembered_wayland = std::env::var_os("KESTREL_WAYLAND_SESSION")
        .map(|value| !value.is_empty())
        .unwrap_or(false);
    has_wayland_display || session_is_wayland || remembered_wayland
}

#[cfg(all(unix, not(target_os = "macos")))]
fn publish_portal_status(
    status: &Arc<Mutex<Option<HotkeyStatus>>>,
    value: HotkeyStatus,
    repaint: &Arc<dyn Fn() + Send + Sync>,
) {
    if let Ok(mut guard) = status.lock() {
        *guard = Some(value);
    }
    repaint();
}

#[cfg(all(unix, not(target_os = "macos")))]
fn spawn_portal_worker(
    receiver: UnboundedReceiver<String>,
    status: Arc<Mutex<Option<HotkeyStatus>>>,
    activate: Arc<dyn Fn(Option<String>) + Send + Sync>,
    repaint: Arc<dyn Fn() + Send + Sync>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("kestrel-wayland-hotkey".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    publish_portal_status(
                        &status,
                        HotkeyStatus::Failed {
                            requested: String::new(),
                            message: format!(
                                "Could not start the Wayland shortcut runtime: {error}"
                            ),
                        },
                        &repaint,
                    );
                    return;
                }
            };
            runtime.block_on(portal_task(receiver, status, activate, repaint));
        })
        .map(|_| ())
        .map_err(|error| format!("Could not start the Wayland shortcut worker: {error}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn bind_portal_shortcut<'a>(
    shortcuts: &GlobalShortcuts<'a>,
    spec: &str,
    shortcut_id: &str,
) -> Result<(ashpd::desktop::Session<'a, GlobalShortcuts<'a>>, String), String> {
    let trigger = portal_trigger(spec).ok_or_else(|| {
        format!("The shortcut `{spec}` cannot be expressed for the Wayland GlobalShortcuts portal.")
    })?;
    let session = shortcuts
        .create_session()
        .await
        .map_err(|error| format!("Could not create a Wayland shortcut session: {error}"))?;
    let shortcut = NewShortcut::new(shortcut_id, "Show or hide Kestrel")
        .preferred_trigger(Some(trigger.as_str()));
    let request = match shortcuts.bind_shortcuts(&session, &[shortcut], None).await {
        Ok(request) => request,
        Err(error) => {
            let _ = session.close().await;
            return Err(format!("Could not request a Wayland shortcut: {error}"));
        }
    };
    let bound = match request.response() {
        Ok(bound) => bound,
        Err(error) => {
            let _ = session.close().await;
            return Err(format!(
                "The Wayland shortcut request was not completed: {error}"
            ));
        }
    };
    if !bound
        .shortcuts()
        .iter()
        .any(|shortcut| shortcut.id() == shortcut_id)
    {
        let _ = session.close().await;
        return Err(
            "The desktop did not bind a shortcut. Choose another key combination, or bind a \
             system shortcut to `kestrel --show`."
                .into(),
        );
    }
    let trigger = bound
        .shortcuts()
        .iter()
        .find(|shortcut| shortcut.id() == shortcut_id)
        .map(|shortcut| shortcut.trigger_description().to_string())
        .filter(|description| !description.trim().is_empty())
        .unwrap_or_else(|| display_hotkey(spec));
    Ok((session, trigger))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn prepare_portal_desktop_entry() -> Result<(), String> {
    crate::platform::portal_identity::ensure_portal_desktop_entry().map_err(|error| {
        format!("Could not prepare Kestrel's desktop entry for the Wayland portal: {error}")
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn portal_task(
    mut commands: UnboundedReceiver<String>,
    status: Arc<Mutex<Option<HotkeyStatus>>>,
    activate: Arc<dyn Fn(Option<String>) + Send + Sync>,
    repaint: Arc<dyn Fn() + Send + Sync>,
) {
    let Some(mut current_spec) = commands.recv().await else {
        return;
    };
    if let Err(message) = prepare_portal_desktop_entry() {
        publish_portal_status(
            &status,
            HotkeyStatus::Failed {
                requested: current_spec,
                message,
            },
            &repaint,
        );
        return;
    }
    let shortcuts = match GlobalShortcuts::new().await {
        Ok(shortcuts) => shortcuts,
        Err(error) => {
            publish_portal_status(
                &status,
                HotkeyStatus::Failed {
                    requested: current_spec,
                    message: format!(
                        "The Wayland GlobalShortcuts portal is unavailable ({error}). \
                         Bind a system shortcut to `kestrel --show`, or use a desktop that \
                         supports the portal."
                    ),
                },
                &repaint,
            );
            return;
        }
    };
    if let Err(message) =
        crate::platform::portal_identity::register_host_app(shortcuts.connection()).await
    {
        publish_portal_status(
            &status,
            HotkeyStatus::Failed {
                requested: current_spec,
                message,
            },
            &repaint,
        );
        return;
    }
    let activated = match shortcuts.receive_activated().await {
        Ok(stream) => stream,
        Err(error) => {
            publish_portal_status(
                &status,
                HotkeyStatus::Failed {
                    requested: current_spec,
                    message: format!("Could not listen for Wayland shortcut activations: {error}"),
                },
                &repaint,
            );
            return;
        }
    };
    let deactivated = match shortcuts.receive_deactivated().await {
        Ok(stream) => stream,
        Err(error) => {
            publish_portal_status(
                &status,
                HotkeyStatus::Failed {
                    requested: current_spec,
                    message: format!("Could not listen for Wayland shortcut releases: {error}"),
                },
                &repaint,
            );
            return;
        }
    };
    let mut current_id = portal_shortcut_id(&current_spec);
    let mut active_session = None;
    match bind_portal_shortcut(&shortcuts, &current_spec, &current_id).await {
        Ok((session, trigger)) => {
            active_session = Some(session);
            publish_portal_status(
                &status,
                HotkeyStatus::Bound {
                    requested: current_spec.clone(),
                    trigger,
                },
                &repaint,
            );
        }
        Err(message) => {
            publish_portal_status(
                &status,
                HotkeyStatus::Failed {
                    requested: current_spec.clone(),
                    message,
                },
                &repaint,
            );
        }
    }
    tokio::pin!(activated);
    tokio::pin!(deactivated);
    let mut deactivated_ended = false;
    let mut pending_activation: Option<(Option<String>, tokio::time::Instant)> = None;
    loop {
        let pending_deadline = pending_activation.as_ref().map(|(_, deadline)| *deadline);
        tokio::select! {
            event = activated.next() => {
                match event {
                    Some(event) if event.shortcut_id() == current_id.as_str() => {
                        let activation_token = event
                            .options()
                            .get("activation_token")
                            .and_then(|value| value.downcast_ref::<&str>().ok())
                            .map(str::to_owned);
                        // Wait for the matching Deactivated signal so the
                        // shortcut key and modifiers are released before the
                        // launcher takes focus. Showing while the key is down
                        // can leave XWayland/XIM with a stuck key that repeats
                        // into the search box.
                        pending_activation = Some((
                            activation_token,
                            tokio::time::Instant::now() + std::time::Duration::from_millis(600),
                        ));
                    }
                    Some(_) => {}
                    None => {
                        publish_portal_status(
                            &status,
                            HotkeyStatus::Failed {
                                requested: current_spec,
                                message: "The Wayland shortcut signal stream ended. Bind a system \
                                          shortcut to `kestrel --show` if the launcher stops \
                                          responding to the global shortcut."
                                    .into(),
                            },
                            &repaint,
                        );
                        break;
                    }
                }
            }
            event = deactivated.next(), if !deactivated_ended => {
                match event {
                    Some(event) if event.shortcut_id() == current_id.as_str() => {
                        if let Some((token, _)) = pending_activation.take() {
                            activate(token);
                        }
                    }
                    Some(_) => {}
                    None => {
                        deactivated_ended = true;
                    }
                }
            }
            () = async move {
                match pending_deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                if let Some((token, _)) = pending_activation.take() {
                    activate(token);
                }
            }
            command = commands.recv() => {
                let Some(spec) = command else { break; };
                pending_activation = None;
                current_spec = spec;
                current_id = portal_shortcut_id(&current_spec);
                // Close the previous session first: a desktop portal may keep
                // returning the old trigger while another session is active.
                if let Some(previous) = active_session.take() {
                    let _ = previous.close().await;
                }
                match bind_portal_shortcut(&shortcuts, &current_spec, &current_id).await {
                    Ok((session, trigger)) => {
                        active_session = Some(session);
                        publish_portal_status(
                            &status,
                            HotkeyStatus::Bound {
                                requested: current_spec.clone(),
                                trigger,
                            },
                            &repaint,
                        );
                    }
                    Err(message) => {
                        publish_portal_status(
                            &status,
                            HotkeyStatus::Failed {
                                requested: current_spec.clone(),
                                message,
                            },
                            &repaint,
                        );
                    }
                }
            }
        }
    }
    if let Some(session) = active_session {
        let _ = session.close().await;
    }
}

impl Default for HotkeyService {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn maps_hotkey_tokens_to_x11_keysyms() {
        assert_eq!(hotkey_token_keysym("Z"), Some(0x5a));
        assert_eq!(hotkey_token_keysym("z"), Some(0x7a));
        assert_eq!(hotkey_token_keysym("Space"), Some(0x20));
        assert_eq!(hotkey_token_keysym("F9"), Some(0xffc6));
        assert_eq!(hotkey_token_keysym("not-a-key"), None);
    }

    #[test]
    fn parses_common_accelerators() {
        assert!(parse_hotkey("Ctrl+Space").is_ok());
        assert!(parse_hotkey("Alt+Space").is_ok());
        assert!(parse_hotkey("CmdOrCtrl+Shift+K").is_ok());
        assert!(parse_hotkey("super+space").is_ok());
    }

    #[test]
    fn win_super_is_a_valid_accelerator() {
        assert!(parse_hotkey("Win+Space").is_ok());
        assert!(parse_hotkey("Super+K").is_ok());
        assert_eq!(portal_trigger("Win+Space").as_deref(), Some("LOGO+space"));
    }

    #[test]
    fn rejects_bad_accelerators() {
        assert!(parse_hotkey("").is_err());
        assert!(parse_hotkey("Ctrl+NotAKey").is_err());
        assert!(parse_hotkey("Ctrl+Alt").is_err());
    }

    #[test]
    fn display_is_readable() {
        assert_eq!(display_hotkey("control+space"), "Ctrl+Space");
        assert!(display_hotkey("alt+space").contains("Space"));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn portal_shortcut_ids_are_stable_and_differ_per_combination() {
        assert_eq!(
            portal_shortcut_id("Alt+Space"),
            portal_shortcut_id("Alt+Space")
        );
        assert_ne!(
            portal_shortcut_id("Alt+Space"),
            portal_shortcut_id("Ctrl+Shift+K")
        );
        assert!(portal_shortcut_id("Alt+Space").starts_with("kestrel-show-"));
    }

    #[test]
    fn portal_triggers_follow_xdg_shortcut_syntax() {
        assert_eq!(portal_trigger("Alt+Space").as_deref(), Some("ALT+space"));
        assert_eq!(
            portal_trigger("Ctrl+Shift+K").as_deref(),
            Some("CTRL+SHIFT+k")
        );
        assert_eq!(
            portal_trigger("Super+Return").as_deref(),
            Some("LOGO+Return")
        );
        assert_eq!(
            portal_trigger("CmdOrCtrl+ArrowUp").as_deref(),
            Some("CTRL+Up")
        );
        assert_eq!(
            portal_trigger("Ctrl+PageUp").as_deref(),
            Some("CTRL+Page_Up")
        );
        assert!(portal_trigger("").is_none());
    }
}
