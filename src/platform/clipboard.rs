use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::platform::paths;
use crate::util::{atomic_write, truncate_bytes};

const MAX_CLIP_BYTES: usize = 200_000;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClipKind {
    #[default]
    Text,
    Image,
    Files,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Clip {
    #[serde(default)]
    pub kind: ClipKind,
    #[serde(default)]
    pub text: String,
    /// File name inside `data/clip-images` for image clips.
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub copied_at: u64,
}

impl Clip {
    pub fn files(&self) -> Vec<String> {
        if self.kind != ClipKind::Files {
            return Vec::new();
        }
        self.text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()
    }

    pub fn image_path(&self) -> Option<PathBuf> {
        self.image
            .as_deref()
            .map(|name| paths::clipboard_images_dir().join(name))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClipboardHistory {
    #[serde(default)]
    pub items: Vec<Clip>,
}

impl ClipboardHistory {
    pub fn load() -> Self {
        fs::read_to_string(paths::clipboard_file())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let bytes = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        atomic_write(&paths::clipboard_file(), &bytes)
    }

    /// Insert a clip at the front, de-duplicating by exact text and enforcing
    /// the configured count and age bounds. Returns true when the history changed.
    pub fn add(&mut self, text: String, now: u64, limit: usize, retention_days: u32) -> bool {
        if text.is_empty() {
            return false;
        }
        let text = if text.len() > MAX_CLIP_BYTES {
            truncate_bytes(&text, MAX_CLIP_BYTES).to_string()
        } else {
            text
        };
        self.insert(
            Clip {
                kind: ClipKind::Text,
                text,
                image: None,
                copied_at: now,
            },
            now,
            limit,
            retention_days,
        )
    }

    pub fn add_image(
        &mut self,
        file_name: String,
        now: u64,
        limit: usize,
        retention_days: u32,
    ) -> bool {
        if file_name.is_empty() {
            return false;
        }
        self.insert(
            Clip {
                kind: ClipKind::Image,
                text: String::new(),
                image: Some(file_name),
                copied_at: now,
            },
            now,
            limit,
            retention_days,
        )
    }

    pub fn add_files(
        &mut self,
        files: Vec<String>,
        now: u64,
        limit: usize,
        retention_days: u32,
    ) -> bool {
        if files.is_empty() {
            return false;
        }
        let text = files.join("\n");
        self.insert(
            Clip {
                kind: ClipKind::Files,
                text,
                image: None,
                copied_at: now,
            },
            now,
            limit,
            retention_days,
        )
    }

    fn insert(&mut self, clip: Clip, now: u64, limit: usize, retention_days: u32) -> bool {
        self.items.retain(|existing| {
            !(existing.kind == clip.kind
                && existing.text == clip.text
                && existing.image == clip.image)
        });
        self.items.insert(0, clip);
        self.enforce(now, limit, retention_days);
        true
    }

    pub fn enforce(&mut self, now: u64, limit: usize, retention_days: u32) {
        if retention_days > 0 {
            let max_age = u64::from(retention_days).saturating_mul(86_400);
            self.items.retain(|clip| {
                clip.copied_at == 0 || now.saturating_sub(clip.copied_at) <= max_age
            });
        }
        if self.items.len() > limit {
            self.items.truncate(limit);
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Delete cached images that no longer belong to a history entry.
    pub fn cleanup_images(&self) {
        let dir = paths::clipboard_images_dir();
        let keep: std::collections::HashSet<&str> = self
            .items
            .iter()
            .filter_map(|clip| clip.image.as_deref())
            .collect();
        let Ok(read_dir) = fs::read_dir(&dir) else {
            return;
        };
        for entry in read_dir.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !keep.contains(name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Clipboard monitor events. Images are PNG-encoded on the watcher thread so the
/// UI thread only performs a bounded file write.
#[derive(Clone, Debug)]
pub enum ClipEvent {
    Text(String),
    Image { file_name: String, png: Vec<u8> },
}

type Wake = Arc<dyn Fn() + Send + Sync>;

fn sample_hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.len().hash(&mut hasher);
    if bytes.len() <= 8192 {
        bytes.hash(&mut hasher);
    } else {
        bytes[..4096].hash(&mut hasher);
        let mid = bytes.len() / 2;
        bytes[mid..mid + 4096].hash(&mut hasher);
        bytes[bytes.len() - 4096..].hash(&mut hasher);
    }
    hasher.finish()
}

fn encode_png(width: usize, height: usize, rgba: &[u8]) -> Option<Vec<u8>> {
    let image = image::RgbaImage::from_raw(width as u32, height as u32, rgba.to_vec())?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    image.write_to(&mut cursor, image::ImageFormat::Png).ok()?;
    Some(cursor.into_inner())
}

/// Start the background clipboard watcher. It only touches the clipboard while
/// `enabled` is true, and never blocks the UI thread.
pub fn spawn_monitor(
    enabled: Arc<AtomicBool>,
    wake: Wake,
) -> (JoinHandle<()>, crossbeam_channel::Receiver<ClipEvent>) {
    let (tx, rx) = crossbeam_channel::unbounded();
    let handle = thread::Builder::new()
        .name("kestrel-clipboard".into())
        .spawn(move || {
            let mut clipboard: Option<arboard::Clipboard> = None;
            let mut last_seen_text: Option<String> = None;
            let mut last_seen_image: Option<u64> = None;
            loop {
                if !enabled.load(Ordering::Relaxed) {
                    last_seen_text = None;
                    last_seen_image = None;
                    thread::sleep(Duration::from_millis(400));
                    continue;
                }
                if clipboard.is_none() {
                    match arboard::Clipboard::new() {
                        Ok(instance) => clipboard = Some(instance),
                        Err(_) => {
                            thread::sleep(Duration::from_secs(2));
                            continue;
                        }
                    }
                }
                if let Some(instance) = clipboard.as_mut() {
                    match instance.get_text() {
                        Ok(text) => {
                            if !text.is_empty() && last_seen_text.as_deref() != Some(text.as_str())
                            {
                                last_seen_text = Some(text.clone());
                                last_seen_image = None;
                                let _ = tx.send(ClipEvent::Text(text));
                                wake();
                            }
                        }
                        Err(_) => {
                            match instance.get_image() {
                                Ok(image) => {
                                    let hash = sample_hash(&image.bytes);
                                    if last_seen_image != Some(hash) {
                                        last_seen_image = Some(hash);
                                        last_seen_text = None;
                                        if let Some(png) =
                                            encode_png(image.width, image.height, &image.bytes)
                                        {
                                            let file_name = format!("clip-{hash:016x}.png");
                                            let _ = tx.send(ClipEvent::Image { file_name, png });
                                            wake();
                                        }
                                    }
                                }
                                Err(_) => {
                                    // Empty clipboard or a format arboard cannot read.
                                }
                            }
                        }
                    }
                }
                thread::sleep(Duration::from_millis(300));
            }
        })
        .expect("spawn clipboard monitor");
    (handle, rx)
}

/// Recognise copied file lists (file:// URIs or one absolute existing path per
/// line). Returns `None` for ordinary text.
pub fn parse_file_list(text: &str) -> Option<Vec<String>> {
    let mut files = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let path = if let Some(rest) = line.strip_prefix("file://") {
            let decoded = percent_decode(rest.trim_start_matches("localhost"));
            let decoded = decoded.strip_prefix('/').unwrap_or(&decoded);
            // Keep POSIX absolute paths; Windows URIs look like /C:/...
            if cfg!(windows) {
                PathBuf::from(decoded)
            } else {
                PathBuf::from("/").join(decoded)
            }
        } else {
            let path = PathBuf::from(line);
            if !path.is_absolute() {
                return None;
            }
            path
        };
        if !path.exists() {
            return None;
        }
        files.push(path.display().to_string());
    }
    if files.is_empty() || files.len() > 500 {
        return None;
    }
    Some(files)
}

fn percent_decode(input: &str) -> String {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                out.push(high << 4 | low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Write PNG bytes for a captured image into the clipboard image cache.
pub fn store_image(file_name: &str, png: &[u8]) -> Result<PathBuf, String> {
    let dir = paths::clipboard_images_dir();
    fs::create_dir_all(&dir).map_err(|error| format!("Could not create image cache: {error}"))?;
    let safe_name: String = file_name
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        .collect();
    let path = dir.join(if safe_name.is_empty() {
        "clip.png".to_string()
    } else {
        safe_name
    });
    if !path.exists() {
        fs::write(&path, png)
            .map_err(|error| format!("Could not save clipboard image: {error}"))?;
    }
    Ok(path)
}

pub fn set_image_from_file(handle: &mut arboard::Clipboard, path: &Path) -> Result<(), String> {
    let image = image::open(path)
        .map_err(|error| format!("Could not read image {}: {error}", path.display()))?
        .to_rgba8();
    let (width, height) = image.dimensions();
    handle
        .set_image(arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: Cow::Owned(image.into_raw()),
        })
        .map_err(|error| format!("Could not write image to clipboard: {error}"))
}

/// Copy a file list to the system clipboard. Platforms with a native file-list
/// clipboard format use it; the Linux fallback writes newline-separated paths.
pub fn copy_files(
    handle: &mut Option<arboard::Clipboard>,
    files: &[PathBuf],
) -> Result<(), String> {
    if files.is_empty() {
        return Err("No files to copy".into());
    }
    let _ = handle;
    #[cfg(windows)]
    {
        let paths = files
            .iter()
            .map(|path| format!("'{}'", path.display().to_string().replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(",");
        let script = format!("Set-Clipboard -LiteralPath @({paths})");
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("powershell");
        command
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        command.creation_flags(0x0800_0000);
        let status = command
            .status()
            .map_err(|error| format!("Could not copy files to clipboard: {error}"))?;
        if !status.success() {
            return Err("PowerShell could not copy the file list to the clipboard".into());
        }
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let items = files
            .iter()
            .map(|path| {
                format!(
                    "POSIX file \"{}\"",
                    path.display()
                        .to_string()
                        .replace('\\', "\\\\")
                        .replace('"', "\\\"")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let script = format!("set the clipboard to {{{items}}}");
        let status = Command::new("osascript")
            .args(["-e", &script])
            .status()
            .map_err(|error| format!("Could not copy files to clipboard: {error}"))?;
        if !status.success() {
            return Err("osascript could not copy the file list to the clipboard".into());
        }
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = handle;
        let text = files
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        return set_text(handle, &text);
    }
    #[allow(unreachable_code)]
    Err("Copying file lists is not supported on this platform".into())
}

pub fn set_text(handle: &mut Option<arboard::Clipboard>, text: &str) -> Result<(), String> {
    if handle.is_none() {
        *handle = arboard::Clipboard::new().ok();
    }
    let Some(handle) = handle.as_mut() else {
        return Err("Clipboard is unavailable on this desktop session".into());
    };
    handle
        .set_text(text.to_string())
        .map_err(|error| format!("Could not write to clipboard: {error}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
const XK_CONTROL_L: u32 = 0xffe3;
#[cfg(all(unix, not(target_os = "macos")))]
const XK_V: u32 = 0x76;

#[cfg(all(unix, not(target_os = "macos")))]
fn is_wayland_session() -> bool {
    std::env::var("XDG_SESSION_TYPE")
        .map(|value| value.trim().eq_ignore_ascii_case("wayland"))
        .unwrap_or(false)
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
}

/// Whether automatic paste is available without opening a desktop
/// remote-control session or relying on external input-injection tools.
///
/// On Linux this intentionally stays X11-only: native Wayland compositors do
/// not allow ordinary applications to synthesize arbitrary key events, and
/// Kestrel avoids the XDG RemoteDesktop portal for clipboard paste.
pub fn auto_paste_supported() -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        !is_wayland_session()
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        true
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn keycode_for_keysym(
    first_keycode: u8,
    max_keycode: u8,
    keysyms_per_keycode: usize,
    keysyms: &[u32],
    wanted: &[u32],
) -> Option<u8> {
    if keysyms_per_keycode == 0 || first_keycode > max_keycode {
        return None;
    }
    let keycode_count = usize::from(max_keycode - first_keycode) + 1;
    let available = keysyms.len() / keysyms_per_keycode;
    let count = keycode_count.min(available);
    let find_in_column = |column: usize| -> Option<u8> {
        (0..count).find_map(|index| {
            let keysym = *keysyms.get(index * keysyms_per_keycode + column)?;
            wanted
                .contains(&keysym)
                .then(|| first_keycode + index as u8)
        })
    };
    find_in_column(0).or_else(|| (1..keysyms_per_keycode).find_map(find_in_column))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn x11_xtest_paste() -> Result<(), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
    use x11rb::protocol::xtest::ConnectionExt as _;

    let (connection, screen_number) = x11rb::connect(None)
        .map_err(|error| format!("could not connect to the X11 display ({error})"))?;
    let screen = connection
        .setup()
        .roots
        .get(screen_number)
        .ok_or_else(|| "the X11 screen is unavailable".to_string())?;
    let root = screen.root;
    let setup = connection.setup();
    let first = setup.min_keycode;
    let max = setup.max_keycode;
    let count = max
        .checked_sub(first)
        .and_then(|difference| difference.checked_add(1))
        .ok_or_else(|| "the X11 keyboard range is invalid".to_string())?;
    let mapping = connection
        .get_keyboard_mapping(first, count)
        .map_err(|error| format!("could not query the X11 keyboard mapping ({error})"))?
        .reply()
        .map_err(|error| format!("could not query the X11 keyboard mapping ({error})"))?;
    let columns = usize::from(mapping.keysyms_per_keycode);
    let control = keycode_for_keysym(first, max, columns, &mapping.keysyms, &[XK_CONTROL_L])
        .ok_or_else(|| "the X11 keyboard has no Control_L key".to_string())?;
    let v = keycode_for_keysym(first, max, columns, &mapping.keysyms, &[XK_V])
        .ok_or_else(|| "the X11 keyboard has no v key".to_string())?;

    // Like CopyQ, never turn Ctrl+V into Super+Ctrl+V when the hotkey
    // modifier is still held while the launcher is closing.
    const MODIFIER_KEYSYMS: [u32; 12] = [
        0xffe1, 0xffe2, 0xffe3, 0xffe4, 0xffe7, 0xffe8, 0xffe9, 0xffea, 0xffeb, 0xffec, 0xffed,
        0xffee,
    ];
    let modifier_keycodes: Vec<u8> = MODIFIER_KEYSYMS
        .iter()
        .filter_map(|keysym| keycode_for_keysym(first, max, columns, &mapping.keysyms, &[*keysym]))
        .collect();
    let deadline = std::time::Instant::now() + Duration::from_millis(800);
    loop {
        let keymap = connection
            .query_keymap()
            .map_err(|error| format!("could not query the X11 key state ({error})"))?
            .reply()
            .map_err(|error| format!("could not query the X11 key state ({error})"))?;
        let held = modifier_keycodes.iter().any(|keycode| {
            let byte = usize::from(keycode / 8);
            let bit = keycode % 8;
            keymap
                .keys
                .get(byte)
                .is_some_and(|value| value & (1 << bit) != 0)
        });
        if !held {
            break;
        }
        if std::time::Instant::now() >= deadline {
            return Err("modifier keys are still pressed".into());
        }
        thread::sleep(Duration::from_millis(20));
    }

    for (event_type, keycode) in [
        (KEY_PRESS_EVENT, control),
        (KEY_PRESS_EVENT, v),
        (KEY_RELEASE_EVENT, v),
        (KEY_RELEASE_EVENT, control),
    ] {
        connection
            .xtest_fake_input(event_type, keycode, x11rb::CURRENT_TIME, root, 0, 0, 0)
            .map_err(|error| format!("could not synthesize the X11 key event ({error})"))?;
        connection
            .flush()
            .map_err(|error| format!("could not flush the X11 key event ({error})"))?;
        thread::sleep(Duration::from_millis(12));
    }
    Ok(())
}

/// Send a native paste keystroke to the previously focused application.
pub fn simulate_paste() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::mem::size_of;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_V,
        };
        fn key(vk: u16, up: bool) -> INPUT {
            let mut input: INPUT = unsafe { std::mem::zeroed() };
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous.ki = KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            };
            input
        }
        let inputs = [
            key(VK_CONTROL, false),
            key(VK_V, false),
            key(VK_V, true),
            key(VK_CONTROL, true),
        ];
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        };
        if sent == inputs.len() as u32 {
            return Ok(());
        }
        return Err("SendInput could not synthesize Ctrl+V".into());
    }
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("osascript")
            .args([
                "-e",
                "tell application \"System Events\" to keystroke \"v\" using command down",
            ])
            .status()
            .map_err(|error| format!("Could not send paste keystroke: {error}"))?;
        if status.success() {
            return Ok(());
        }
        return Err(
            "Could not paste automatically; grant Accessibility permission to Kestrel".into(),
        );
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use crate::platform::open::command_exists;
        use std::sync::Mutex;

        static PASTE_LOCK: Mutex<()> = Mutex::new(());
        let Ok(_guard) = PASTE_LOCK.try_lock() else {
            return Ok(());
        };
        let x11_issue = match x11_xtest_paste() {
            Ok(()) => return Ok(()),
            Err(message) => message,
        };
        if command_exists("ydotool") {
            let status = Command::new("ydotool")
                .args(["key", "29:1", "47:1", "47:0", "29:0"])
                .status();
            if status.is_ok_and(|status| status.success()) {
                return Ok(());
            }
        }
        if command_exists("xdotool") {
            let status = Command::new("xdotool")
                .args(["key", "--clearmodifiers", "ctrl+v"])
                .status();
            if status.is_ok_and(|status| status.success()) {
                return Ok(());
            }
        }
        return Err(format!(
            "Auto-paste could not synthesize Ctrl+V ({x11_issue}); \
             press Ctrl+V manually or install xdotool as a fallback"
        ));
    }
    #[allow(unreachable_code)]
    Err("Auto-paste is not supported on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_and_limit() {
        let mut history = ClipboardHistory::default();
        assert!(history.add("one".into(), 100, 2, 0));
        assert!(history.add("two".into(), 101, 2, 0));
        assert!(history.add("one".into(), 102, 2, 0));
        assert_eq!(history.items.len(), 2);
        assert_eq!(history.items[0].text, "one");
        assert!(!history.add(String::new(), 103, 2, 0));
    }

    #[test]
    fn retention_prunes_old_clips() {
        let mut history = ClipboardHistory::default();
        history.add("old".into(), 1, 10, 1);
        history.add("new".into(), 2 * 86_400 + 10, 10, 1);
        history.enforce(2 * 86_400 + 10, 10, 1);
        assert_eq!(history.items.len(), 1);
        assert_eq!(history.items[0].text, "new");
    }

    #[test]
    fn image_and_file_clips_are_kept_apart() {
        let mut history = ClipboardHistory::default();
        assert!(history.add_image("clip-1.png".into(), 1, 10, 0));
        assert!(history.add_files(vec!["/tmp/a".into()], 2, 10, 0));
        assert_eq!(history.items[0].kind, ClipKind::Files);
        assert_eq!(history.items[0].files(), vec!["/tmp/a".to_string()]);
        assert_eq!(history.items[1].kind, ClipKind::Image);
        assert!(history.add_image("clip-1.png".into(), 3, 10, 0));
        assert_eq!(history.items.len(), 2, "same image must dedupe");
        assert_eq!(history.items[0].kind, ClipKind::Image);
        assert_eq!(history.items[1].kind, ClipKind::Files);
    }

    #[test]
    fn file_list_detection_requires_existing_absolute_paths() {
        let temp = std::env::temp_dir().join("kestrel-clipboard-test.txt");
        fs::write(&temp, "hello").unwrap();
        let text = temp.display().to_string();
        assert_eq!(parse_file_list(&text), Some(vec![text.clone()]));
        assert!(parse_file_list("just some text").is_none());
        assert!(parse_file_list(&format!("{text}\nrelative/path")).is_none());
        let _ = fs::remove_file(&temp);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn x11_keycode_lookup_prefers_unshifted_keysyms() {
        let keysyms = [0, 0, XK_V, 0x56, XK_CONTROL_L, 0, 0, 0];
        assert_eq!(keycode_for_keysym(8, 11, 2, &keysyms, &[XK_V]), Some(9));
        assert_eq!(
            keycode_for_keysym(8, 11, 2, &keysyms, &[XK_CONTROL_L]),
            Some(10)
        );
        assert_eq!(keycode_for_keysym(8, 11, 2, &keysyms, &[0x1234]), None);
        assert_eq!(keycode_for_keysym(8, 11, 0, &keysyms, &[XK_V]), None);
        assert_eq!(keycode_for_keysym(10, 8, 2, &keysyms, &[XK_V]), None);
        let shifted_group = [0, 0, 0, XK_V];
        assert_eq!(
            keycode_for_keysym(8, 9, 2, &shifted_group, &[XK_V]),
            Some(9)
        );
    }
}
