//! The egui desktop application: launcher overlay, settings, extension runtime
//! orchestration and background helpers.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui::{
    self, Align, Align2, Button, Color32, Context, CornerRadius, Frame, Id, Layout, Margin, Pos2,
    Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, ViewportCommand,
};
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};

use crate::complete;
use crate::config::{Alias, Config, Favorite, ShortcutAction};
use crate::extensions::engine::{self, Effect, RunOutcome};
use crate::extensions::presets;
use crate::extensions::{Extension, ExtensionManager};
use crate::fileindex::{self, FileIndex, IndexConfig};
use crate::i18n::tr;
use crate::ipc::{self, IpcMessage};
use crate::model::{Action, ItemKind, LauncherItem, SettingsTab};
use crate::platform::apps::{self, AppEntry};
use crate::platform::autostart;
use crate::platform::clipboard::{self, ClipEvent, ClipboardHistory};
use crate::platform::hotkey::{self, HotkeyService, HotkeyStatus};
use crate::platform::{open, paths, system};
use crate::preview::{self, PreviewData, PreviewKind};
use crate::search;
use crate::theme::{self, Theme, ACCENTS};
use crate::usage::UsageStore;
use crate::util::{expand_tilde, now_unix, truncate_chars};
use crate::{fonts, icons};
#[cfg(all(unix, not(target_os = "macos")))]
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

pub const COMPACT_WINDOW_SIZE: [f32; 2] = [620.0, 108.0];
pub const LAUNCHER_WINDOW_SIZE: [f32; 2] = [760.0, 580.0];
const COMPACT_SIZE: Vec2 = Vec2::new(620.0, 108.0);
const LAUNCHER_SIZE: Vec2 = Vec2::new(760.0, 580.0);
const PREVIEW_WIDTH: f32 = 280.0;
const SETTINGS_SIZE: Vec2 = Vec2::new(960.0, 740.0);
const MIN_WINDOW_SIZE: Vec2 = Vec2::new(480.0, 84.0);
const ROW_HEIGHT: f32 = 60.0;
const FOOTER_HEIGHT: f32 = 26.0;
const CONTROL_HEIGHT: f32 = 34.0;
const MAX_EXTENSION_LOGS: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastKind {
    fn lifetime(self) -> Duration {
        match self {
            ToastKind::Info => Duration::from_millis(2400),
            ToastKind::Success => Duration::from_millis(2200),
            ToastKind::Warning => Duration::from_millis(4200),
            ToastKind::Error => Duration::from_millis(5200),
        }
    }
}

#[derive(Clone, Debug)]
struct Toast {
    kind: ToastKind,
    text: String,
    created: Instant,
}

#[derive(Clone, Debug)]
struct HotkeyGuard {
    key: egui::Key,
    text: Option<String>,
    until: Instant,
    last_activity: Instant,
    released: bool,
}

fn guard_text_matches(guard_text: Option<&str>, text: &str) -> bool {
    let Some(expected) = guard_text else {
        return false;
    };
    if expected.is_empty() || text.is_empty() {
        return false;
    }
    if expected == " " {
        return text.chars().all(|ch| ch == ' ');
    }
    if expected.chars().count() == 1 {
        let expected = expected.chars().next().unwrap_or('\0');
        return text.chars().all(|ch| ch.eq_ignore_ascii_case(&expected));
    }
    text.eq_ignore_ascii_case(expected)
}

fn ime_event_text(event: &egui::ImeEvent) -> Option<&str> {
    match event {
        egui::ImeEvent::Preedit(text) | egui::ImeEvent::Commit(text) if !text.is_empty() => {
            Some(text)
        }
        _ => None,
    }
}

#[derive(Clone, Debug)]
struct SettingsMessage {
    text: String,
    error: bool,
}

#[derive(Default)]
struct Wake {
    ctx: OnceLock<Context>,
    toggle: AtomicBool,
    tray_toggle: AtomicBool,
    toggle_token: Mutex<Option<String>>,
    settings_token: Mutex<Option<String>>,
    show: AtomicBool,
    settings: AtomicBool,
    quit: AtomicBool,
    reload: AtomicBool,
}

impl Wake {
    fn attach(&self, ctx: &Context) {
        let _ = self.ctx.set(ctx.clone());
    }

    fn repaint(&self) {
        if let Some(ctx) = self.ctx.get() {
            ctx.request_repaint();
        }
    }

    fn trigger_toggle(&self) {
        self.trigger_toggle_with_token(None);
    }

    fn trigger_toggle_with_token(&self, token: Option<String>) {
        if let Some(token) = token {
            if let Ok(mut pending) = self.toggle_token.lock() {
                *pending = Some(token);
            }
        }
        self.toggle.store(true, Ordering::SeqCst);
        self.repaint();
    }

    fn trigger_tray_toggle_with_token(&self, token: Option<String>) {
        if let Some(token) = token {
            if let Ok(mut pending) = self.toggle_token.lock() {
                *pending = Some(token);
            }
        }
        self.tray_toggle.store(true, Ordering::SeqCst);
        self.repaint();
    }

    fn trigger_show(&self) {
        self.show.store(true, Ordering::SeqCst);
        self.repaint();
    }

    fn trigger_settings_with_token(&self, token: Option<String>) {
        if let Some(token) = token {
            if let Ok(mut pending) = self.settings_token.lock() {
                *pending = Some(token);
            }
        }
        self.settings.store(true, Ordering::SeqCst);
        self.repaint();
    }

    fn trigger_quit(&self) {
        self.quit.store(true, Ordering::SeqCst);
        self.repaint();
    }

    fn trigger_reload(&self) {
        self.reload.store(true, Ordering::SeqCst);
        self.repaint();
    }

    fn take_toggle(&self) -> bool {
        self.toggle.swap(false, Ordering::SeqCst)
    }

    fn take_tray_toggle(&self) -> bool {
        self.tray_toggle.swap(false, Ordering::SeqCst)
    }

    fn take_toggle_token(&self) -> Option<String> {
        self.toggle_token
            .lock()
            .ok()
            .and_then(|mut token| token.take())
    }

    fn take_settings_token(&self) -> Option<String> {
        self.settings_token
            .lock()
            .ok()
            .and_then(|mut token| token.take())
    }

    fn take_show(&self) -> bool {
        self.show.swap(false, Ordering::SeqCst)
    }

    fn take_settings(&self) -> bool {
        self.settings.swap(false, Ordering::SeqCst)
    }

    fn take_quit(&self) -> bool {
        self.quit.swap(false, Ordering::SeqCst)
    }

    fn take_reload(&self) -> bool {
        self.reload.swap(false, Ordering::SeqCst)
    }
}

fn toggle_should_hide(hidden: bool, focused: Option<bool>, minimized: Option<bool>) -> bool {
    !hidden && focused == Some(true) && minimized != Some(true)
}

/// Tray clicks activate the taskbar, which blurs the launcher before the tray
/// callback arrives. Toggle based on visibility rather than focus so clicking
/// the icon (or its "Show / Hide" menu item) still hides a visible launcher.
fn tray_toggle_should_hide(hidden: bool, minimized: Option<bool>) -> bool {
    !hidden && minimized != Some(true)
}

fn hotkey_keys_pressed(spec: &str) -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        crate::platform::hotkey::hotkey_keys_pressed(spec).unwrap_or(false)
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = spec;
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppScanNotice {
    Silent,
    SettingsScanned,
    SettingsRefreshed,
}

#[derive(Debug)]
enum AppScanEvent {
    Finished {
        job: u64,
        apps: Vec<AppEntry>,
        notice: AppScanNotice,
    },
}

#[derive(Debug)]
enum FileEvent {
    CacheLoaded {
        job: u64,
        index: FileIndex,
    },
    Progress {
        job: u64,
        count: usize,
    },
    Finished {
        job: u64,
        index: FileIndex,
        error: Option<String>,
    },
    Incremental {
        job: u64,
        update: fileindex::IncrementalUpdate,
    },
}

struct FileSearchJob {
    job: u64,
    generation: u64,
    query: String,
    config: Config,
    files: Arc<FileIndex>,
    usage: UsageStore,
}

struct FileSearchResultMsg {
    job: u64,
    generation: u64,
    query: String,
    outcome: search::FileSearchOutcome,
}

#[derive(Debug)]
enum ExtEvent {
    Action {
        extension_id: String,
        command_id: String,
        outcome: RunOutcome,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaletteCommand {
    Open,
    OpenWith,
    Reveal,
    Copy,
    CopyFileName,
    CopyParentDir,
    ToggleFavorite,
    TogglePreview,
}

impl PaletteCommand {
    fn label(self, pinned: bool) -> &'static str {
        tr(match self {
            PaletteCommand::Open => "Open",
            PaletteCommand::OpenWith => "Open with…",
            PaletteCommand::Reveal => "Reveal in file manager",
            PaletteCommand::Copy => "Copy",
            PaletteCommand::CopyFileName => "Copy file name",
            PaletteCommand::CopyParentDir => "Copy parent folder path",
            PaletteCommand::ToggleFavorite => {
                if pinned {
                    "Remove from favorites"
                } else {
                    "Pin to favorites"
                }
            }
            PaletteCommand::TogglePreview => "Toggle preview",
        })
    }
}

#[derive(Clone, Debug)]
struct PaletteState {
    item: LauncherItem,
    commands: Vec<PaletteCommand>,
    selected: usize,
    pinned: bool,
}

#[derive(Clone, Debug)]
struct CompletionCycle {
    candidates: Vec<String>,
    index: usize,
}

#[derive(Clone, Debug)]
struct CompletionHint {
    suffix: String,
    label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AliasActionKind {
    Path,
    Url,
    App,
    Copy,
    Shell,
    Launch,
    Extension,
}

impl AliasActionKind {
    const ALL: [AliasActionKind; 7] = [
        AliasActionKind::Path,
        AliasActionKind::Url,
        AliasActionKind::App,
        AliasActionKind::Copy,
        AliasActionKind::Shell,
        AliasActionKind::Launch,
        AliasActionKind::Extension,
    ];

    fn label(self) -> &'static str {
        tr(match self {
            AliasActionKind::Path => "Path",
            AliasActionKind::Url => "URL",
            AliasActionKind::App => "Application",
            AliasActionKind::Copy => "Copy text",
            AliasActionKind::Shell => "Shell",
            AliasActionKind::Launch => "Launch",
            AliasActionKind::Extension => "Extension",
        })
    }

    fn of(action: &ShortcutAction) -> Self {
        match action {
            ShortcutAction::Path { .. } => AliasActionKind::Path,
            ShortcutAction::Url { .. } => AliasActionKind::Url,
            ShortcutAction::App { .. } => AliasActionKind::App,
            ShortcutAction::Copy { .. } => AliasActionKind::Copy,
            ShortcutAction::Shell { .. } => AliasActionKind::Shell,
            ShortcutAction::Launch { .. } => AliasActionKind::Launch,
            ShortcutAction::Extension { .. } => AliasActionKind::Extension,
        }
    }

    fn target_text(action: &ShortcutAction) -> String {
        match action {
            ShortcutAction::Path { path } => path.clone(),
            ShortcutAction::Url { url } => url.clone(),
            ShortcutAction::App { name } => name.clone(),
            ShortcutAction::Copy { text } => text.clone(),
            ShortcutAction::Shell { command } => command.clone(),
            ShortcutAction::Launch { program, args, .. } => {
                if args.is_empty() {
                    program.clone()
                } else {
                    format!("{program} {}", args.join(" "))
                }
            }
            ShortcutAction::Extension {
                extension_id,
                command_id,
                ..
            } => format!("{extension_id}:{command_id}"),
        }
    }

    fn build(self, target: &str) -> ShortcutAction {
        let target = target.trim();
        match self {
            AliasActionKind::Path => ShortcutAction::Path {
                path: target.to_string(),
            },
            AliasActionKind::Url => ShortcutAction::Url {
                url: target.to_string(),
            },
            AliasActionKind::App => ShortcutAction::App {
                name: target.to_string(),
            },
            AliasActionKind::Copy => ShortcutAction::Copy {
                text: target.to_string(),
            },
            AliasActionKind::Shell => ShortcutAction::Shell {
                command: target.to_string(),
            },
            AliasActionKind::Launch => {
                let mut parts = target.split_whitespace();
                let program = parts.next().unwrap_or("").to_string();
                let args = parts.map(str::to_string).collect();
                ShortcutAction::Launch {
                    program,
                    args,
                    cwd: None,
                }
            }
            AliasActionKind::Extension => {
                let (extension_id, command_id) = target
                    .split_once(':')
                    .map(|(left, right)| (left.to_string(), right.to_string()))
                    .unwrap_or_else(|| (target.to_string(), String::new()));
                ShortcutAction::Extension {
                    extension_id,
                    command_id,
                    args: String::new(),
                    keyword: String::new(),
                }
            }
        }
    }

    fn target_hint(self) -> &'static str {
        tr(match self {
            AliasActionKind::Path => "Folder or file path (~/Documents)",
            AliasActionKind::Url => "https://example.com/search?q={query}",
            AliasActionKind::App => "Application name",
            AliasActionKind::Copy => "Text to copy (supports {query})",
            AliasActionKind::Shell => "Shell command (supports {query})",
            AliasActionKind::Launch => "Program and arguments (supports {query})",
            AliasActionKind::Extension => "extension-id:command-id",
        })
    }
}

#[derive(Default)]
struct KeyActions {
    quit: bool,
    settings: bool,
    escape: bool,
    copy: bool,
    reveal: bool,
    enter: bool,
    tab: bool,
    down: bool,
    up: bool,
    page_down: bool,
    page_up: bool,
    palette: bool,
    preview: bool,
}

pub struct KestrelApp {
    config: Config,
    apps: Vec<AppEntry>,
    app_scan_tx: Sender<AppScanEvent>,
    app_scan_rx: Receiver<AppScanEvent>,
    app_scan_job: u64,
    apps_scanning: bool,
    apps_scan_pending: Option<AppScanNotice>,
    files: Arc<FileIndex>,
    extensions: ExtensionManager,
    usage: UsageStore,
    clipboard: ClipboardHistory,
    clipboard_enabled: Arc<AtomicBool>,
    clipboard_handle: Option<arboard::Clipboard>,

    query: String,
    results: Vec<LauncherItem>,
    selected: usize,
    section: String,
    last_search_ms: f32,
    scroll_to_selected: bool,
    results_scroll_generation: u64,
    /// Snapshot of `config.disable_search_ime` taken at startup. Changing the
    /// option requires a restart because recreating the winit IME context on
    /// X11 while the window is already focused can leave XIM without focus.
    search_ime_disabled: bool,
    input_focus_pending: bool,
    preview_open: bool,
    preview_cache: Option<PreviewData>,
    preview_texture: Option<(PathBuf, egui::TextureHandle)>,
    action_palette: Option<PaletteState>,
    completion_cycle: Option<CompletionCycle>,

    in_settings: bool,
    settings_tab: SettingsTab,
    settings_hotkey: String,
    settings_roots: String,
    settings_app_dirs: String,
    settings_message: Option<SettingsMessage>,
    extension_json_input: String,
    confirm_remove: Option<String>,
    hotkey_recording: bool,
    autostart_enabled: bool,

    wake: Arc<Wake>,
    hotkey: HotkeyService,
    pending_portal_hotkey: Option<String>,
    _ipc_listener: Option<ipc::Listener>,
    _clipboard_thread: Option<JoinHandle<()>>,
    clipboard_rx: Receiver<ClipEvent>,

    file_rx: Receiver<FileEvent>,
    file_tx: Sender<FileEvent>,
    file_job_id: u64,
    file_indexing: bool,
    file_progress: usize,
    file_error: Option<String>,
    file_watch_stop: Option<Sender<()>>,
    file_cache_dirty: bool,
    file_cache_save_at: Option<Instant>,
    pending_file_updates: Vec<fileindex::IncrementalUpdate>,

    file_search_tx: Sender<FileSearchJob>,
    file_search_rx: Receiver<FileSearchResultMsg>,
    _file_search_thread: Option<JoinHandle<()>>,
    file_search_job: u64,
    file_search_generation: u64,
    file_search_cache: HashMap<(u64, String), search::FileSearchOutcome>,

    ext_tx: Sender<ExtEvent>,
    ext_rx: Receiver<ExtEvent>,
    pending_action: Option<String>,
    extension_logs: Vec<String>,

    hidden: bool,
    hidden_focus_lost: bool,
    tray_available: bool,
    hide_taskbar: bool,
    taskbar_style_applied: bool,
    taskbar_refresh_frames: u8,
    compact_window: bool,
    positioned: bool,
    last_requested_size: Option<Vec2>,
    pending_placement: Option<(Pos2, u8)>,
    monitor_origin: Pos2,
    launcher_center: Option<Pos2>,
    settings_center: Option<Pos2>,
    window_dragging: bool,
    startup_focus_requests: u8,
    hidden_at: Instant,
    wayland: bool,
    // Retained for Wayland activation/troubleshooting even when unread on
    // platforms that never populate them.
    #[allow(dead_code)]
    wayland_display_ptr: Option<usize>,
    #[allow(dead_code)]
    wayland_surface_ptr: Option<usize>,
    wayland_fallback_token: Option<String>,
    pending_activation: Option<(String, Instant)>,
    hotkey_guard: Option<HotkeyGuard>,
    pending_hotkey_show: Option<Instant>,
    last_show_at: Instant,
    auto_hide_at: Option<Instant>,
    config_dirty: bool,
    config_dirty_since: Instant,

    toast: Option<Toast>,
    global_notice: Option<String>,
    window_icon_applied: bool,
    icon_cache: HashMap<PathBuf, egui::TextureHandle>,
    icon_failed: HashSet<PathBuf>,
}

impl KestrelApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = cc.egui_ctx.clone();
        fonts::install(&ctx);
        let _ = paths::ensure_app_dirs();
        let mut config = Config::load();
        config.sanitize();
        crate::i18n::set_language(crate::i18n::Language::from_config(&config.language));
        let apps = Vec::new();
        let mut usage = UsageStore::load();
        usage.prune(5_000);
        let mut clipboard = ClipboardHistory::load();
        clipboard.enforce(
            now_unix(),
            config.clipboard_limit,
            config.clipboard_retention_days,
        );
        let extensions = ExtensionManager::load();

        let wake = Arc::new(Wake::default());
        wake.attach(&ctx);
        let toggle_waker: Arc<dyn Fn(Option<String>) + Send + Sync> = {
            let wake = wake.clone();
            Arc::new(move |token| wake.trigger_toggle_with_token(token))
        };
        #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
        let tray_toggle: Arc<dyn Fn(Option<String>) + Send + Sync> = {
            let wake = wake.clone();
            Arc::new(move |token| wake.trigger_tray_toggle_with_token(token))
        };
        let repaint_waker: Arc<dyn Fn() + Send + Sync> = {
            let wake = wake.clone();
            Arc::new(move || wake.repaint())
        };
        let mut hotkey = HotkeyService::with_wakers(toggle_waker, repaint_waker);
        if !hotkey.is_portal() {
            let wake_hotkey = wake.clone();
            GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
                if event.state() == HotKeyState::Pressed {
                    wake_hotkey.trigger_toggle();
                }
            }));
        }
        let mut global_notice = None;
        let mut startup_toast = None;
        if let Err(error) = hotkey.register(&config.hotkey) {
            eprintln!("kestrel: {error}");
            global_notice = Some(error.clone());
            startup_toast = Some(Toast {
                kind: ToastKind::Warning,
                text: error,
                created: Instant::now(),
            });
        }

        let clipboard_enabled = Arc::new(AtomicBool::new(config.clipboard_enabled));
        let wake_clipboard = wake.clone();
        let (clipboard_thread, clipboard_rx) = clipboard::spawn_monitor(
            clipboard_enabled.clone(),
            Arc::new(move || wake_clipboard.repaint()),
        );

        let (app_scan_tx, app_scan_rx) = unbounded::<AppScanEvent>();
        let (ext_tx, ext_rx) = unbounded();
        let (file_tx, file_rx) = unbounded();
        let (file_search_tx, file_search_job_rx) = unbounded::<FileSearchJob>();
        let (file_search_res_tx, file_search_rx) = unbounded::<FileSearchResultMsg>();
        let search_ctx = ctx.clone();
        let file_search_thread = std::thread::Builder::new()
            .name("kestrel-file-search".into())
            .spawn(move || {
                let mut cache: HashMap<(u64, String), search::FileSearchOutcome> = HashMap::new();
                let mut cache_generation = 0u64;
                while let Ok(mut job) = file_search_job_rx.recv() {
                    // Coalesce queued keystrokes: only the newest query matters.
                    while let Ok(newer) = file_search_job_rx.try_recv() {
                        job = newer;
                    }
                    if job.generation != cache_generation {
                        cache.clear();
                        cache_generation = job.generation;
                    }
                    let key = (job.generation, job.query.clone());
                    let outcome = if let Some(cached) = cache.get(&key).cloned() {
                        cached
                    } else {
                        let outcome = search::search_files_for_query(
                            &job.query,
                            &job.config,
                            &job.files,
                            &job.usage,
                        );
                        if cache.len() >= 64 {
                            cache.clear();
                        }
                        cache.insert(key, outcome.clone());
                        outcome
                    };
                    let _ = file_search_res_tx.send(FileSearchResultMsg {
                        job: job.job,
                        generation: job.generation,
                        query: job.query,
                        outcome,
                    });
                    search_ctx.request_repaint();
                }
            })
            .ok();

        let wake_ipc = wake.clone();
        let ipc_listener = match ipc::start(move |message| match message {
            IpcMessage::Show => wake_ipc.trigger_show(),
            IpcMessage::Quit => wake_ipc.trigger_quit(),
            IpcMessage::Reload => wake_ipc.trigger_reload(),
        }) {
            Ok(listener) => Some(listener),
            Err(error) => {
                let message = format!(
                    "Single-instance control is unavailable on port {} ({error})",
                    ipc::port()
                );
                eprintln!("kestrel: {message}");
                global_notice = Some(match global_notice {
                    Some(existing) => format!("{existing}\n{message}"),
                    None => message,
                });
                None
            }
        };

        #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
        let tray_error = {
            let wake_settings = wake.clone();
            let tray_settings: Arc<dyn Fn(Option<String>) + Send + Sync> =
                Arc::new(move |token| wake_settings.trigger_settings_with_token(token));
            let wake_quit = wake.clone();
            let tray_quit: Arc<dyn Fn() + Send + Sync> = Arc::new(move || wake_quit.trigger_quit());
            match crate::platform::tray::spawn(tray_toggle, tray_settings, tray_quit) {
                Ok(()) => None,
                Err(error) => {
                    eprintln!("kestrel: {error}");
                    Some(error)
                }
            }
        };
        #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
        let tray_error: Option<String> = None;
        #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
        let tray_available = tray_error.is_none();
        #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
        let tray_available = false;
        #[cfg(all(unix, not(target_os = "macos")))]
        let wayland_session = hotkey::wayland_session_active();
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let wayland_session = false;
        let native_wayland_window =
            wayland_session && std::env::var_os("KESTREL_XWAYLAND_WINDOW").is_none();
        let hide_taskbar =
            hide_to_tray_enabled(config.hide_to_tray, tray_available, native_wayland_window);
        if let Some(message) = tray_error {
            global_notice = Some(match global_notice {
                Some(existing) => format!("{existing}\n{message}"),
                None => message,
            });
        }

        let now = Instant::now();
        let search_ime_disabled = config.disable_search_ime;
        let settings_hotkey = config.hotkey.clone();
        let settings_roots = config.file_roots.join("\n");
        let settings_app_dirs = config.app_dirs.join("\n");
        let launcher_center = config
            .launcher_center
            .map(|point| Pos2::new(point[0], point[1]));
        let settings_center = config
            .settings_center
            .map(|point| Pos2::new(point[0], point[1]));
        let mut app = Self {
            config,
            apps,
            app_scan_tx,
            app_scan_rx,
            app_scan_job: 0,
            apps_scanning: false,
            apps_scan_pending: None,
            files: Arc::new(FileIndex::default()),
            extensions,
            usage,
            clipboard,
            clipboard_enabled,
            clipboard_handle: None,
            query: String::new(),
            results: Vec::new(),
            selected: 0,
            section: String::new(),
            last_search_ms: 0.0,
            scroll_to_selected: false,
            search_ime_disabled,
            results_scroll_generation: 0,
            input_focus_pending: true,
            preview_open: false,
            preview_cache: None,
            preview_texture: None,
            action_palette: None,
            completion_cycle: None,
            in_settings: false,
            settings_tab: SettingsTab::General,
            settings_hotkey,
            settings_roots,
            settings_app_dirs,
            settings_message: None,
            extension_json_input: String::new(),
            confirm_remove: None,
            hotkey_recording: false,
            autostart_enabled: autostart::enabled(),
            wake,
            hotkey,
            pending_portal_hotkey: None,
            _ipc_listener: ipc_listener,
            _clipboard_thread: Some(clipboard_thread),
            clipboard_rx,
            file_rx,
            file_tx,
            file_job_id: 0,
            file_indexing: false,
            file_progress: 0,
            file_error: None,
            file_watch_stop: None,
            file_cache_dirty: false,
            file_cache_save_at: None,
            pending_file_updates: Vec::new(),
            file_search_tx,
            file_search_rx,
            _file_search_thread: file_search_thread,
            file_search_job: 0,
            file_search_generation: 0,
            file_search_cache: HashMap::new(),
            ext_tx,
            ext_rx,
            pending_action: None,
            extension_logs: Vec::new(),
            hidden: false,
            hidden_focus_lost: false,
            tray_available,
            hide_taskbar,
            taskbar_style_applied: false,
            taskbar_refresh_frames: if hide_taskbar { 2 } else { 0 },
            compact_window: true,
            positioned: false,
            last_requested_size: None,
            pending_placement: None,
            monitor_origin: Pos2::ZERO,
            launcher_center,
            settings_center,
            window_dragging: false,
            startup_focus_requests: 4,
            hidden_at: now,
            wayland: native_wayland_window,
            wayland_display_ptr: None,
            wayland_surface_ptr: None,
            wayland_fallback_token: None,
            pending_activation: None,
            pending_hotkey_show: None,
            hotkey_guard: None,
            last_show_at: now,
            auto_hide_at: None,
            config_dirty: false,
            config_dirty_since: now,
            toast: startup_toast,
            global_notice,
            window_icon_applied: false,
            icon_cache: HashMap::new(),
            icon_failed: HashSet::new(),
        };
        app.start_app_scan(&ctx, AppScanNotice::Silent);
        app.start_file_index(&ctx, true);
        app.update_results(&ctx);
        app
    }

    fn start_app_scan(&mut self, ctx: &Context, notice: AppScanNotice) {
        if self.apps_scanning {
            if notice != AppScanNotice::Silent || self.apps_scan_pending.is_none() {
                self.apps_scan_pending = Some(notice);
            }
            return;
        }
        self.apps_scanning = true;
        self.app_scan_job = self.app_scan_job.wrapping_add(1);
        let job = self.app_scan_job;
        let dirs = self.config.app_dirs.clone();
        let tx = self.app_scan_tx.clone();
        let worker_ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("kestrel-app-scan".into())
            .spawn(move || {
                let scanned = apps::scan_applications(&dirs);
                let _ = tx.send(AppScanEvent::Finished {
                    job,
                    apps: scanned,
                    notice,
                });
                worker_ctx.request_repaint();
            });
        if let Err(error) = spawned {
            self.apps_scanning = false;
            let message = tr("Could not start the application scan: {error}")
                .replace("{error}", &error.to_string());
            eprintln!("kestrel: {message}");
            if self.in_settings {
                self.settings_message = Some(SettingsMessage {
                    text: message,
                    error: true,
                });
            } else {
                self.show_toast(ToastKind::Error, message);
            }
        }
    }

    fn poll_app_scan_events(&mut self, ctx: &Context) {
        while let Ok(event) = self.app_scan_rx.try_recv() {
            match event {
                AppScanEvent::Finished { job, apps, notice } => {
                    if job != self.app_scan_job {
                        continue;
                    }
                    self.apps_scanning = false;
                    self.apps = apps;
                    self.icon_cache.clear();
                    self.icon_failed.clear();
                    if self.apps_scan_pending.is_none() {
                        if self.in_settings {
                            match notice {
                                AppScanNotice::Silent => {}
                                AppScanNotice::SettingsScanned => {
                                    self.settings_message = Some(SettingsMessage {
                                        text: tr("Scanned {} applications").replacen(
                                            "{}",
                                            &self.apps.len().to_string(),
                                            1,
                                        ),
                                        error: false,
                                    });
                                }
                                AppScanNotice::SettingsRefreshed => {
                                    self.settings_message =
                                        Some(SettingsMessage {
                                            text: tr("Refreshed applications · {} installed")
                                                .replacen("{}", &self.apps.len().to_string(), 1),
                                            error: false,
                                        });
                                }
                            }
                        } else {
                            self.update_results(ctx);
                        }
                    }
                    if let Some(pending) = self.apps_scan_pending.take() {
                        self.start_app_scan(ctx, pending);
                    }
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Background services
    // -----------------------------------------------------------------------

    fn start_file_index(&mut self, ctx: &Context, use_cache: bool) {
        if let Some(stop) = self.file_watch_stop.take() {
            let _ = stop.send(());
        }
        self.pending_file_updates.clear();
        self.file_cache_dirty = false;
        self.file_cache_save_at = None;
        self.file_job_id = self.file_job_id.wrapping_add(1);
        let job = self.file_job_id;
        self.file_indexing = true;
        self.file_progress = 0;
        self.file_error = None;
        let config = self.config.clone();
        let tx = self.file_tx.clone();
        let ctx = ctx.clone();
        let (watch_stop_tx, watch_stop_rx) = unbounded::<()>();
        let spawned = std::thread::Builder::new()
            .name("kestrel-file-index".into())
            .spawn(move || {
                if use_cache {
                    if let Some(index) = FileIndex::load_cache() {
                        let _ = tx.send(FileEvent::CacheLoaded { job, index });
                        ctx.request_repaint();
                    }
                }
                if !config.file_index_enabled {
                    let _ = tx.send(FileEvent::Finished {
                        job,
                        index: FileIndex {
                            ready: false,
                            ..Default::default()
                        },
                        error: None,
                    });
                    ctx.request_repaint();
                    return;
                }
                let index_config = IndexConfig::from_config(&config);
                let index = fileindex::build_index(&index_config, |count| {
                    if count % 1024 == 0 {
                        let _ = tx.send(FileEvent::Progress { job, count });
                        ctx.request_repaint();
                    }
                });
                if !index.entries.is_empty() {
                    let _ = index.save_cache();
                }
                let _ = tx.send(FileEvent::Finished {
                    job,
                    index,
                    error: None,
                });
                ctx.request_repaint();
                let watch_tx = tx.clone();
                let watch_ctx = ctx.clone();
                if let Err(error) =
                    fileindex::run_watcher_blocking(index_config, watch_stop_rx, move |update| {
                        let _ = watch_tx.send(FileEvent::Incremental { job, update });
                        watch_ctx.request_repaint();
                    })
                {
                    eprintln!("kestrel: {error}");
                }
            });
        if let Err(error) = spawned {
            self.file_indexing = false;
            self.file_error = Some(format!("Could not start the file indexer: {error}"));
        } else {
            self.file_watch_stop = Some(watch_stop_tx);
        }
    }

    fn poll_file_events(&mut self, ctx: &Context) {
        let mut refresh = false;
        while let Ok(event) = self.file_rx.try_recv() {
            match event {
                FileEvent::CacheLoaded { job, index } => {
                    if job == self.file_job_id {
                        self.files = Arc::new(index);
                        self.bump_file_search_generation();
                        self.file_progress = self.files.entries.len();
                        refresh = true;
                    }
                }
                FileEvent::Progress { job, count } => {
                    if job == self.file_job_id {
                        self.file_progress = count;
                    }
                }
                FileEvent::Finished { job, index, error } => {
                    if job == self.file_job_id {
                        self.file_indexing = false;
                        self.file_error = error;
                        self.file_progress = index.entries.len();
                        self.files = Arc::new(index);
                        self.bump_file_search_generation();
                        refresh = true;
                    }
                }
                FileEvent::Incremental { job, update } => {
                    if job == self.file_job_id {
                        self.pending_file_updates.push(update);
                    }
                }
            }
        }
        if !self.pending_file_updates.is_empty() {
            let unique = Arc::get_mut(&mut self.files).is_some();
            // A background search or cache save may briefly hold a snapshot.
            // Wait for it to finish instead of cloning a large index on the
            // UI thread, unless updates pile up.
            if unique || self.pending_file_updates.len() >= 64 {
                let pending = std::mem::take(&mut self.pending_file_updates);
                let index = Arc::make_mut(&mut self.files);
                let mut changed = false;
                for update in pending {
                    changed |= index.apply_update(&update);
                }
                let count = index.entries.len();
                if changed {
                    self.bump_file_search_generation();
                    self.file_progress = count;
                    self.file_cache_dirty = true;
                    self.file_cache_save_at = Some(Instant::now() + Duration::from_millis(1500));
                    refresh = true;
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        if refresh && !self.in_settings && !self.hidden {
            self.update_results(ctx);
        }
    }

    fn poll_clipboard_events(&mut self, ctx: &Context) {
        let mut changed = false;
        while let Ok(event) = self.clipboard_rx.try_recv() {
            if !self.config.clipboard_enabled {
                continue;
            }
            let now = now_unix();
            let limit = self.config.clipboard_limit;
            let retention = self.config.clipboard_retention_days;
            match event {
                ClipEvent::Text(text) => {
                    if let Some(files) = clipboard::parse_file_list(&text) {
                        if self.clipboard.add_files(files, now, limit, retention) {
                            changed = true;
                        }
                    } else if self.clipboard.add(text, now, limit, retention) {
                        changed = true;
                    }
                }
                ClipEvent::Image { file_name, png } => {
                    if clipboard::store_image(&file_name, &png).is_ok()
                        && self.clipboard.add_image(file_name, now, limit, retention)
                    {
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.clipboard.cleanup_images();
            let _ = self.clipboard.save();
            if !self.in_settings && !self.hidden {
                self.update_results(ctx);
            }
        }
    }

    fn poll_hotkey_status(&mut self, ctx: &Context) {
        while let Some(status) = self.hotkey.take_status() {
            let expected = self
                .pending_portal_hotkey
                .clone()
                .unwrap_or_else(|| self.config.hotkey.clone());
            match status {
                HotkeyStatus::Bound { requested, trigger } => {
                    if !requested.is_empty() && requested != expected {
                        ctx.request_repaint();
                        continue;
                    }
                    if self.pending_portal_hotkey.as_deref() == Some(requested.as_str()) {
                        self.pending_portal_hotkey = None;
                        self.config.hotkey = requested.clone();
                        self.settings_hotkey = requested;
                        self.save_config_now();
                    }
                    self.global_notice = None;
                    self.hotkey.error = None;
                    eprintln!("kestrel: Wayland shortcut active: {trigger}");
                    let message =
                        tr("Wayland shortcut active: {trigger}").replace("{trigger}", &trigger);
                    if self.in_settings {
                        self.settings_message = Some(SettingsMessage {
                            text: message,
                            error: false,
                        });
                    } else {
                        self.show_toast(ToastKind::Success, message);
                    }
                }
                HotkeyStatus::Failed { requested, message } => {
                    if !requested.is_empty() && requested != expected {
                        ctx.request_repaint();
                        continue;
                    }
                    eprintln!("kestrel: Wayland shortcut request `{requested}` failed: {message}");
                    if self.pending_portal_hotkey.as_deref() == Some(requested.as_str()) {
                        self.pending_portal_hotkey = None;
                        self.settings_hotkey = self.config.hotkey.clone();
                    }
                    self.hotkey.error = Some(message.clone());
                    self.global_notice = Some(message.clone());
                    if self.in_settings {
                        self.settings_message = Some(SettingsMessage {
                            text: message,
                            error: true,
                        });
                    } else {
                        self.show_toast(ToastKind::Error, message);
                    }
                }
            }
            ctx.request_repaint();
        }
    }

    fn poll_extension_events(&mut self, ctx: &Context) {
        while let Ok(event) = self.ext_rx.try_recv() {
            match event {
                ExtEvent::Action {
                    extension_id,
                    command_id,
                    outcome,
                } => {
                    self.apply_extension_outcome(ctx, &extension_id, &command_id, outcome);
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Search orchestration
    // -----------------------------------------------------------------------

    fn update_results(&mut self, _ctx: &Context) {
        let started = Instant::now();
        let query = self.query.clone();
        self.file_search_job = self.file_search_job.wrapping_add(1);
        let job = self.file_search_job;
        let trimmed = query.trim().to_string();
        if let Some(outcome) = self
            .file_search_cache
            .get(&(self.file_search_generation, query.clone()))
            .cloned()
        {
            self.apply_file_search_outcome(&query, outcome);
            self.last_search_ms = started.elapsed().as_secs_f32() * 1000.0;
            return;
        }
        if let Some(placeholder) = search::pending_file_search(&query) {
            self.section = placeholder.section;
            self.set_results(placeholder.items);
        } else {
            let ready = self.files.ready;
            let extension =
                search::extension_search(&query, &self.extensions, self.config.max_results);
            let result = search::core_search_with_files_and_extension(
                &query,
                &self.config,
                &self.apps,
                &[],
                ready,
                extension,
                &self.usage,
                &self.clipboard,
                &self.config.snippets,
            );
            self.section = result.section;
            self.set_results(result.items);
        }
        if !trimmed.is_empty() && !trimmed.starts_with('>') {
            let _ = self.file_search_tx.send(FileSearchJob {
                job,
                generation: self.file_search_generation,
                query,
                config: self.config.clone(),
                files: self.files.clone(),
                usage: self.usage.clone(),
            });
        }
        self.last_search_ms = started.elapsed().as_secs_f32() * 1000.0;
    }

    fn apply_file_search_outcome(&mut self, query: &str, outcome: search::FileSearchOutcome) {
        match outcome {
            search::FileSearchOutcome::Exclusive(result) => {
                self.section = result.section;
                self.set_results(result.items);
            }
            search::FileSearchOutcome::Append(items) => {
                let ready = self.files.ready;
                let extension =
                    search::extension_search(query, &self.extensions, self.config.max_results);
                let result = search::core_search_with_files_and_extension(
                    query,
                    &self.config,
                    &self.apps,
                    &items,
                    ready,
                    extension,
                    &self.usage,
                    &self.clipboard,
                    &self.config.snippets,
                );
                self.section = result.section;
                self.set_results(result.items);
            }
        }
    }

    fn poll_file_search_results(&mut self, ctx: &Context) {
        while let Ok(message) = self.file_search_rx.try_recv() {
            if message.job != self.file_search_job
                || message.generation != self.file_search_generation
                || message.query != self.query
            {
                continue;
            }
            let key = (message.generation, message.query.clone());
            if self.file_search_cache.len() >= 64 {
                self.file_search_cache.clear();
            }
            self.file_search_cache.insert(key, message.outcome.clone());
            let query = message.query;
            self.apply_file_search_outcome(&query, message.outcome);
            ctx.request_repaint();
        }
    }

    fn set_results(&mut self, items: Vec<LauncherItem>) {
        self.results = items;
        if self.selected >= self.results.len() {
            self.selected = 0;
        }
    }

    fn append_extension_log(&mut self, line: String) {
        self.extension_logs.push(line);
        if self.extension_logs.len() > MAX_EXTENSION_LOGS {
            let excess = self.extension_logs.len() - MAX_EXTENSION_LOGS;
            self.extension_logs.drain(0..excess);
        }
    }

    fn append_extension_logs(&mut self, label: &str, logs: &[String]) {
        for line in logs {
            self.append_extension_log(format!("[{label}] {line}"));
        }
    }

    // -----------------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------------

    fn apply_extension_outcome(
        &mut self,
        ctx: &Context,
        extension_id: &str,
        command_id: &str,
        outcome: RunOutcome,
    ) {
        self.pending_action = None;
        let label = self
            .extensions
            .by_id(extension_id)
            .map(|extension| format!("{}:{command_id}", extension.name))
            .unwrap_or_else(|| format!("{extension_id}:{command_id}"));
        self.append_extension_logs(&label, &outcome.logs);
        let mut errors = outcome.errors.clone();
        for error in &errors {
            self.append_extension_log(format!("[{label}] error: {error}"));
        }
        let mut did_terminal = false;
        let mut did_notify = false;
        for effect in outcome.effects {
            match effect {
                Effect::OpenUrl(url) => match open::open_url(&url) {
                    Ok(()) => did_terminal = true,
                    Err(error) => errors.push(error),
                },
                Effect::OpenPath(path) => {
                    match open::open_path(&expand_tilde(&path.to_string_lossy())) {
                        Ok(()) => did_terminal = true,
                        Err(error) => errors.push(error),
                    }
                }
                Effect::Copy(text) => match self.copy_to_clipboard(&text) {
                    Ok(()) => did_terminal = true,
                    Err(error) => errors.push(error),
                },
                Effect::LaunchApp {
                    app,
                    program,
                    args,
                    cwd,
                } => match engine::resolve_launch(
                    app.as_deref(),
                    program.as_deref(),
                    &args,
                    cwd.as_deref(),
                    &self.apps,
                ) {
                    Ok(engine::LaunchTarget::Launch { program, args, cwd }) => {
                        match open::launch(&program, &args, cwd.as_deref()) {
                            Ok(()) => did_terminal = true,
                            Err(error) => errors.push(error),
                        }
                    }
                    Ok(engine::LaunchTarget::OpenPath(path)) => match open::open_path(&path) {
                        Ok(()) => did_terminal = true,
                        Err(error) => errors.push(error),
                    },
                    Err(error) => errors.push(error),
                },
                Effect::Notify { title, text } => {
                    did_notify = true;
                    let message = if title.trim().is_empty() {
                        text
                    } else if text.trim().is_empty() {
                        title
                    } else {
                        format!("{title} — {text}")
                    };
                    self.show_toast(ToastKind::Info, message);
                }
            }
        }
        if !errors.is_empty() {
            let message = errors.join(" · ");
            self.append_extension_log(format!("[{label}] failed: {message}"));
            self.show_toast(ToastKind::Error, message);
            return;
        }
        if let Some(message) = outcome.message.filter(|message| !message.trim().is_empty()) {
            self.append_extension_log(format!("[{label}] {message}"));
            if !did_terminal && !did_notify {
                self.show_toast(ToastKind::Info, message);
                did_notify = true;
            }
        }
        if did_terminal {
            self.hide_window(ctx);
        } else if did_notify {
            self.auto_hide_at = Some(Instant::now() + Duration::from_millis(1_900));
            ctx.request_repaint_after(Duration::from_millis(1_900));
        } else {
            self.show_toast(
                ToastKind::Warning,
                "The extension finished without producing an action",
            );
        }
    }

    fn start_extension_command(
        &mut self,
        ctx: &Context,
        extension_id: &str,
        command_id: &str,
        args: String,
        keyword: String,
    ) {
        if self.pending_action.is_some() {
            self.show_toast(ToastKind::Warning, "An extension action is already running");
            return;
        }
        let Some(extension) = self.extensions.by_id(extension_id).cloned() else {
            self.show_toast(ToastKind::Error, "The extension is no longer installed");
            return;
        };
        if !self.extensions.is_enabled(&extension.id) {
            self.show_toast(ToastKind::Warning, "The extension is disabled");
            return;
        }
        let Some(command) = extension.command(command_id).cloned() else {
            self.show_toast(ToastKind::Error, "The extension command no longer exists");
            return;
        };
        if command.handler.is_some() {
            let ext_id = extension.id.clone();
            let cmd_id = command.id.clone();
            self.pending_action = Some(tr("Running {}…").replacen("{}", &command.name, 1));
            let tx = self.ext_tx.clone();
            let worker_ctx = ctx.clone();
            let spawn_result = std::thread::Builder::new()
                .name("kestrel-extension".into())
                .spawn(move || {
                    let outcome = engine::run_command(&extension, &command, &args, &keyword);
                    let _ = tx.send(ExtEvent::Action {
                        extension_id: ext_id,
                        command_id: cmd_id,
                        outcome,
                    });
                    worker_ctx.request_repaint();
                });
            if let Err(error) = spawn_result {
                self.pending_action = None;
                self.show_toast(
                    ToastKind::Error,
                    tr("Could not start the extension worker: {error}")
                        .replace("{error}", &error.to_string()),
                );
            }
            ctx.request_repaint();
        } else {
            let outcome = engine::run_command(&extension, &command, &args, &keyword);
            self.apply_extension_outcome(ctx, &extension.id, &command.id, outcome);
        }
    }

    fn copy_to_clipboard(&mut self, text: &str) -> Result<(), String> {
        clipboard::set_text(&mut self.clipboard_handle, text)
    }

    fn schedule_auto_paste(&self) {
        if !self.config.auto_paste || !clipboard::auto_paste_supported() {
            return;
        }
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(240));
            if let Err(error) = clipboard::simulate_paste() {
                eprintln!("kestrel: auto-paste failed: {error}");
            }
        });
    }

    fn finish_copy_action(&mut self, ctx: &Context, id: &str) {
        self.record_usage(id);
        self.hide_window(ctx);
        self.schedule_auto_paste();
    }

    fn activate_index(&mut self, ctx: &Context, index: usize) {
        let Some(item) = self.results.get(index).cloned() else {
            return;
        };
        self.selected = index;
        self.activate(ctx, item);
    }

    fn activate(&mut self, ctx: &Context, item: LauncherItem) {
        match item.action.clone() {
            Action::Autocomplete(text) => {
                self.set_query(ctx, &text);
            }
            Action::ExtensionCommand {
                extension_id,
                command_id,
                args,
                keyword,
            } => {
                if !item.valid {
                    return;
                }
                self.record_usage(&item.id);
                self.start_extension_command(ctx, &extension_id, &command_id, args, keyword);
            }
            Action::Settings(tab) => {
                self.open_settings(ctx, tab.unwrap_or(SettingsTab::General));
            }
            Action::CopyText(text) => match self.copy_to_clipboard(&text) {
                Ok(()) => self.finish_copy_action(ctx, &item.id),
                Err(error) => self.show_toast(ToastKind::Error, error),
            },
            Action::CopyImage(path) => {
                if self.clipboard_handle.is_none() {
                    self.clipboard_handle = arboard::Clipboard::new().ok();
                }
                let Some(handle) = self.clipboard_handle.as_mut() else {
                    self.show_toast(
                        ToastKind::Error,
                        "Clipboard is unavailable on this desktop session",
                    );
                    return;
                };
                match clipboard::set_image_from_file(handle, &path) {
                    Ok(()) => self.finish_copy_action(ctx, &item.id),
                    Err(error) => self.show_toast(ToastKind::Error, error),
                }
            }
            Action::CopyFiles(files) => {
                match clipboard::copy_files(&mut self.clipboard_handle, &files) {
                    Ok(()) => self.finish_copy_action(ctx, &item.id),
                    Err(error) => self.show_toast(ToastKind::Error, error),
                }
            }
            Action::OpenUrl(url) => {
                if let Err(error) = open::open_url(&url) {
                    self.show_toast(ToastKind::Error, error);
                    return;
                }
                self.record_usage(&item.id);
                self.hide_window(ctx);
            }
            Action::OpenPath(path) => {
                if let Err(error) = open::open_path(&path) {
                    self.show_toast(ToastKind::Error, error);
                    return;
                }
                self.record_usage(&item.id);
                self.hide_window(ctx);
            }
            Action::Reveal(path) => {
                if let Err(error) = open::reveal_path(&path) {
                    self.show_toast(ToastKind::Error, error);
                    return;
                }
                self.record_usage(&item.id);
                self.hide_window(ctx);
            }
            Action::Launch(spec) => {
                if let Err(error) = open::launch(&spec.program, &spec.args, spec.cwd.as_deref()) {
                    self.show_toast(ToastKind::Error, error);
                    return;
                }
                self.record_usage(&item.id);
                self.hide_window(ctx);
            }
            Action::System(command) => {
                if let Err(error) = system::execute(command) {
                    self.show_toast(ToastKind::Error, error);
                    return;
                }
                self.record_usage(&item.id);
                self.hide_window(ctx);
            }
            Action::RunShell(command) => {
                let command = command.trim();
                let request = if command.is_empty() {
                    None
                } else {
                    Some(command)
                };
                if let Err(error) =
                    open::launch_in_terminal(request, &self.config.terminal, &self.config.shell)
                {
                    self.show_toast(ToastKind::Error, error);
                    return;
                }
                self.record_usage(&item.id);
                self.hide_window(ctx);
            }
            Action::ClearClipboard => {
                self.clipboard.clear();
                self.clipboard.cleanup_images();
                let _ = self.clipboard.save();
                self.show_toast(ToastKind::Success, "Clipboard history cleared");
                self.update_results(ctx);
            }
            Action::ReindexFiles => {
                self.files = Arc::new(FileIndex::default());
                self.bump_file_search_generation();
                self.start_file_index(ctx, false);
                self.show_toast(ToastKind::Info, "Rebuilding the file index…");
                self.update_results(ctx);
            }
            Action::ReloadExtensions => {
                self.reload_all(ctx);
                self.show_toast(
                    ToastKind::Success,
                    "Reloaded configuration and extensions; refreshing apps…",
                );
            }
            Action::Hide => {
                self.hide_window(ctx);
            }
            Action::Quit => {
                self.save_all();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Action::None => {}
        }
    }

    fn record_usage(&mut self, id: &str) {
        self.usage.record(id);
        let _ = self.usage.save();
        self.bump_file_search_generation();
    }

    fn bump_file_search_generation(&mut self) {
        self.file_search_generation = self.file_search_generation.wrapping_add(1);
        self.file_search_cache.clear();
    }

    fn secondary_copy(&mut self) {
        let Some(item) = self.results.get(self.selected).cloned() else {
            return;
        };
        let Some(text) = item.copy_payload() else {
            self.show_toast(ToastKind::Warning, "This result has nothing to copy");
            return;
        };
        match self.copy_to_clipboard(&text) {
            Ok(()) => self.show_toast(ToastKind::Success, "Copied to clipboard"),
            Err(error) => self.show_toast(ToastKind::Error, error),
        }
    }

    fn secondary_reveal(&mut self, ctx: &Context) {
        let Some(item) = self.results.get(self.selected).cloned() else {
            return;
        };
        let Some(path) = item.reveal_target() else {
            self.show_toast(ToastKind::Warning, "This result has no file location");
            return;
        };
        match open::reveal_path(&path) {
            Ok(()) => {
                self.record_usage(&item.id);
                self.hide_window(ctx);
            }
            Err(error) => self.show_toast(ToastKind::Error, error),
        }
    }

    fn tab_complete(&mut self, ctx: &Context) {
        let Some(item) = self.results.get(self.selected).cloned() else {
            return;
        };
        match item.action {
            Action::Autocomplete(text) => self.set_query(ctx, &text),
            Action::ExtensionCommand {
                extension_id,
                command_id,
                args,
                keyword,
            } => {
                let completion = self.extensions.by_id(&extension_id).and_then(|extension| {
                    let command = extension.command(&command_id)?;
                    extension.first_completion(command, &args)
                });
                if let Some(completion) = completion {
                    if !completion.eq_ignore_ascii_case(args.trim()) {
                        let query = if keyword.trim().is_empty() {
                            completion
                        } else {
                            format!("{} {}", keyword.trim(), completion)
                        };
                        self.set_query(ctx, &query);
                    }
                }
            }
            _ => {}
        }
    }

    fn complete_inline(&mut self, ctx: &Context) {
        if let Some(cycle) = self.completion_cycle.clone() {
            if cycle.candidates.len() > 1
                && cycle
                    .candidates
                    .get(cycle.index)
                    .is_some_and(|candidate| candidate == &self.query)
            {
                let next = (cycle.index + 1) % cycle.candidates.len();
                let text = cycle.candidates[next].clone();
                if let Some(state) = self.completion_cycle.as_mut() {
                    state.index = next;
                }
                self.apply_query_text(ctx, &text);
                return;
            }
            self.completion_cycle = None;
        }
        let matches = complete::matches(&self.query, &self.config, &self.extensions);
        let Some(first) = matches.first() else {
            self.tab_complete(ctx);
            return;
        };
        if matches.len() > 1 {
            self.completion_cycle = Some(CompletionCycle {
                candidates: matches.iter().map(|item| item.full.clone()).collect(),
                index: 0,
            });
        } else {
            self.completion_cycle = None;
        }
        let text = first.full.clone();
        if text != self.query {
            self.apply_query_text(ctx, &text);
        }
    }

    fn completion_hint(&self) -> Option<CompletionHint> {
        if let Some(cycle) = &self.completion_cycle {
            if cycle.candidates.len() > 1
                && cycle
                    .candidates
                    .get(cycle.index)
                    .is_some_and(|candidate| candidate == &self.query)
            {
                return Some(CompletionHint {
                    suffix: String::new(),
                    label: tr("Tab {}/{}")
                        .replacen("{}", &(cycle.index + 1).to_string(), 1)
                        .replacen("{}", &cycle.candidates.len().to_string(), 1),
                });
            }
        }
        let matches = complete::matches(&self.query, &self.config, &self.extensions);
        let first = matches.first()?;
        let label = if matches.len() > 1 {
            tr("Tab 1/{}").replacen("{}", &matches.len().to_string(), 1)
        } else {
            tr("Tab").to_string()
        };
        Some(CompletionHint {
            suffix: first.suffix.clone(),
            label,
        })
    }

    fn open_action_palette(&mut self) {
        let Some(item) = self.results.get(self.selected).cloned() else {
            return;
        };
        if !item.valid {
            return;
        }
        let pinned = self
            .config
            .favorites
            .iter()
            .any(|favorite| favorite.id == item.id);
        let mut commands = vec![PaletteCommand::Open];
        let reveal_target = item.reveal_target();
        if let Some(path) = &reveal_target {
            if path.exists() {
                commands.push(PaletteCommand::OpenWith);
            }
            commands.push(PaletteCommand::Reveal);
        }
        if item.copy_payload().is_some() {
            commands.push(PaletteCommand::Copy);
        }
        if let Some(path) = &reveal_target {
            if path.file_name().is_some() {
                commands.push(PaletteCommand::CopyFileName);
            }
            if path.parent().is_some() {
                commands.push(PaletteCommand::CopyParentDir);
            }
        }
        if shortcut_from_item(&item).is_some() {
            commands.push(PaletteCommand::ToggleFavorite);
        }
        if can_preview_item(&item) {
            commands.push(PaletteCommand::TogglePreview);
        }
        self.action_palette = Some(PaletteState {
            item,
            commands,
            selected: 0,
            pinned,
        });
    }

    fn execute_palette_command(&mut self, ctx: &Context, command: PaletteCommand) {
        let Some(state) = self.action_palette.take() else {
            return;
        };
        let item = state.item;
        match command {
            PaletteCommand::Open => self.activate(ctx, item),
            PaletteCommand::OpenWith => {
                let Some(path) = item.reveal_target() else {
                    return;
                };
                match open::open_with(&path) {
                    Ok(()) => {
                        self.record_usage(&item.id);
                        self.hide_window(ctx);
                    }
                    Err(error) => self.show_toast(ToastKind::Error, error),
                }
            }
            PaletteCommand::Reveal => {
                let Some(path) = item.reveal_target() else {
                    return;
                };
                match open::reveal_path(&path) {
                    Ok(()) => {
                        self.record_usage(&item.id);
                        self.hide_window(ctx);
                    }
                    Err(error) => self.show_toast(ToastKind::Error, error),
                }
            }
            PaletteCommand::Copy => {
                let Some(text) = item.copy_payload() else {
                    return;
                };
                match self.copy_to_clipboard(&text) {
                    Ok(()) => self.show_toast(ToastKind::Success, "Copied to clipboard"),
                    Err(error) => self.show_toast(ToastKind::Error, error),
                }
            }
            PaletteCommand::CopyFileName => {
                let Some(path) = item.reveal_target() else {
                    return;
                };
                let Some(name) = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                else {
                    return;
                };
                match self.copy_to_clipboard(&name) {
                    Ok(()) => self.show_toast(ToastKind::Success, "Copied file name"),
                    Err(error) => self.show_toast(ToastKind::Error, error),
                }
            }
            PaletteCommand::CopyParentDir => {
                let Some(path) = item.reveal_target() else {
                    return;
                };
                let Some(parent) = path.parent().map(|parent| parent.display().to_string()) else {
                    return;
                };
                match self.copy_to_clipboard(&parent) {
                    Ok(()) => self.show_toast(ToastKind::Success, "Copied folder path"),
                    Err(error) => self.show_toast(ToastKind::Error, error),
                }
            }
            PaletteCommand::ToggleFavorite => self.toggle_favorite(ctx, &item),
            PaletteCommand::TogglePreview => self.toggle_preview(ctx),
        }
    }

    fn toggle_favorite(&mut self, ctx: &Context, item: &LauncherItem) {
        if let Some(index) = self
            .config
            .favorites
            .iter()
            .position(|favorite| favorite.id == item.id)
        {
            self.config.favorites.remove(index);
            self.show_toast(ToastKind::Success, "Removed from favorites");
        } else {
            let Some(action) = shortcut_from_item(item) else {
                self.show_toast(ToastKind::Warning, "This result cannot be pinned");
                return;
            };
            self.config.favorites.push(Favorite {
                id: item.id.clone(),
                title: item.title.clone(),
                subtitle: item.subtitle.clone(),
                action,
            });
            self.show_toast(ToastKind::Success, "Pinned to favorites");
        }
        self.mark_config_dirty();
        self.update_results(ctx);
        self.preview_cache = None;
    }

    fn toggle_preview(&mut self, ctx: &Context) {
        if self.preview_open {
            self.preview_open = false;
            self.preview_cache = None;
            self.preview_texture = None;
        } else {
            if self.selected_preview_path().is_none() {
                self.show_toast(ToastKind::Warning, "This result has no preview");
                return;
            }
            self.preview_open = true;
            self.preview_cache = None;
            self.preview_texture = None;
        }
        self.apply_launcher_size(ctx);
    }

    fn selected_preview_path(&self) -> Option<PathBuf> {
        let item = self.results.get(self.selected)?;
        if !can_preview_item(item) {
            return None;
        }
        item.path.clone()
    }

    fn launcher_size(&self) -> Vec2 {
        if self.preview_open {
            // Keep the result list at its normal width: add the preview's
            // content width, its frame margins and the column gap.
            Vec2::new(LAUNCHER_SIZE.x + PREVIEW_WIDTH + 36.0, LAUNCHER_SIZE.y)
        } else {
            LAUNCHER_SIZE
        }
    }

    fn apply_launcher_size(&mut self, ctx: &Context) {
        if self.in_settings || self.should_use_compact() {
            return;
        }
        self.position_window(ctx, false);
        ctx.request_repaint();
    }

    fn prepare_preview(&mut self, ctx: &Context) {
        if !self.preview_open {
            return;
        }
        let Some(path) = self.selected_preview_path() else {
            self.preview_cache = None;
            self.preview_texture = None;
            return;
        };
        if self
            .preview_cache
            .as_ref()
            .map(|data| data.path != path)
            .unwrap_or(true)
        {
            self.preview_cache = Some(preview::load(&path));
            self.preview_texture = None;
        }
        if let Some(PreviewData {
            kind: PreviewKind::Image { .. },
            ..
        }) = &self.preview_cache
        {
            let needs_texture = self
                .preview_texture
                .as_ref()
                .map(|(cached, _)| cached != &path)
                .unwrap_or(true);
            if needs_texture {
                if let Ok(image) = image::open(&path) {
                    let rgba = image.to_rgba8();
                    let (width, height) = rgba.dimensions();
                    let max_width = PREVIEW_WIDTH - 24.0;
                    let scale = (max_width / width as f32)
                        .min(400.0 / height as f32)
                        .min(1.0);
                    let new_width = ((width as f32 * scale).round() as u32).max(1);
                    let new_height = ((height as f32 * scale).round() as u32).max(1);
                    let resized = image::imageops::resize(
                        &rgba,
                        new_width,
                        new_height,
                        image::imageops::FilterType::Triangle,
                    );
                    let color = egui::ColorImage::from_rgba_unmultiplied(
                        [new_width as usize, new_height as usize],
                        resized.as_raw(),
                    );
                    let texture = ctx.load_texture(
                        format!("kestrel-preview:{}", path.display()),
                        color,
                        egui::TextureOptions::LINEAR,
                    );
                    self.preview_texture = Some((path, texture));
                }
            }
        }
    }

    fn set_query(&mut self, ctx: &Context, query: &str) {
        self.completion_cycle = None;
        self.apply_query_text(ctx, query);
    }

    fn apply_query_text(&mut self, ctx: &Context, query: &str) {
        self.query = query.to_string();
        self.selected = 0;
        self.scroll_to_selected = false;
        self.results_scroll_generation = self.results_scroll_generation.wrapping_add(1);
        self.input_focus_pending = true;
        self.action_palette = None;
        self.update_results(ctx);
        self.sync_launcher_size(ctx);
        if self.preview_open && self.selected_preview_path().is_none() {
            self.preview_open = false;
            self.preview_cache = None;
            self.preview_texture = None;
            self.apply_launcher_size(ctx);
        }
    }

    fn reload_all(&mut self, ctx: &Context) {
        let old_hotkey = self.config.hotkey.clone();
        let mut config = Config::load();
        config.sanitize();
        self.config = config;
        self.clipboard_enabled
            .store(self.config.clipboard_enabled, Ordering::Relaxed);
        self.settings_hotkey = self.config.hotkey.clone();
        self.settings_roots = self.config.file_roots.join("\n");
        self.settings_app_dirs = self.config.app_dirs.join("\n");
        self.autostart_enabled = autostart::enabled();
        if self.config.hotkey != old_hotkey {
            if let Err(error) = self.hotkey.register(&self.config.hotkey) {
                self.global_notice = Some(error.clone());
                self.show_toast(ToastKind::Warning, error);
            }
        }
        self.start_app_scan(ctx, AppScanNotice::Silent);
        self.extensions.reload();
        self.bump_file_search_generation();
        self.icon_cache.clear();
        self.icon_failed.clear();
        self.confirm_remove = None;
        if !self.in_settings {
            self.update_results(ctx);
        }
    }

    fn install_preset_extension(&mut self, preset_id: &str) {
        let Some(preset) = presets::builtin_presets()
            .iter()
            .find(|preset| preset.id == preset_id)
        else {
            self.settings_message = Some(SettingsMessage {
                text: tr("Unknown preset `{}`").replacen("{}", preset_id, 1),
                error: true,
            });
            return;
        };
        match self.extensions.install_manifest(preset.manifest(), true) {
            Ok(_) => {
                self.icon_cache.clear();
                self.icon_failed.clear();
                self.settings_message = Some(SettingsMessage {
                    text: tr("Installed preset “{}”").replacen("{}", preset.name, 1),
                    error: false,
                });
            }
            Err(error) => {
                self.settings_message = Some(SettingsMessage {
                    text: error,
                    error: true,
                });
            }
        }
    }

    fn install_extension_from_json(&mut self) {
        let input = self.extension_json_input.trim();
        if input.is_empty() {
            self.settings_message = Some(SettingsMessage {
                text: "Paste an extension.json document first".into(),
                error: true,
            });
            return;
        }
        let extension: Extension = match serde_json::from_str(input) {
            Ok(extension) => extension,
            Err(error) => {
                self.settings_message = Some(SettingsMessage {
                    text: format!("Invalid extension.json: {error}"),
                    error: true,
                });
                return;
            }
        };
        let name = extension.name.clone();
        match self.extensions.install_manifest(extension, false) {
            Ok(_) => {
                self.extension_json_input.clear();
                self.icon_cache.clear();
                self.icon_failed.clear();
                self.settings_message = Some(SettingsMessage {
                    text: tr(
                        "Installed “{name}” (disabled). Review the permissions and enable it when ready.",
                    )
                    .replace("{name}", &name),
                    error: false,
                });
            }
            Err(error) => {
                self.settings_message = Some(SettingsMessage {
                    text: error,
                    error: true,
                });
            }
        }
    }

    fn copy_extension_ai_prompt(&mut self) {
        let prompt = extension_ai_prompt();
        match self.copy_to_clipboard(&prompt) {
            Ok(()) => {
                self.settings_message = Some(SettingsMessage {
                    text: "Copied the extension format prompt. Paste it into any AI chat, then paste the returned extension.json below.".into(),
                    error: false,
                });
            }
            Err(error) => {
                self.settings_message = Some(SettingsMessage {
                    text: error,
                    error: true,
                });
            }
        }
    }

    fn show_toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        let text: String = text.into();
        let text = crate::i18n::tr(&text).to_string();
        self.toast = Some(Toast {
            kind,
            text,
            created: Instant::now(),
        });
    }

    fn mark_config_dirty(&mut self) {
        self.config_dirty = true;
        self.config_dirty_since = Instant::now();
    }

    fn save_config_now(&mut self) -> bool {
        match self.config.save() {
            Ok(()) => {
                self.config_dirty = false;
                self.bump_file_search_generation();
                true
            }
            Err(error) => {
                let message = format!("Could not save configuration: {error}");
                eprintln!("kestrel: {message}");
                self.settings_message = Some(SettingsMessage {
                    text: message.clone(),
                    error: true,
                });
                self.toast = Some(Toast {
                    kind: ToastKind::Error,
                    text: message,
                    created: Instant::now(),
                });
                false
            }
        }
    }

    fn save_all(&mut self) {
        if self.config_dirty {
            let _ = self.save_config_now();
        }
        let _ = self.usage.save();
        let _ = self.clipboard.save();
        if self.file_cache_dirty {
            self.file_cache_dirty = false;
            let _ = self.files.save_cache();
        }
    }

    // -----------------------------------------------------------------------
    // Window and keyboard handling
    // -----------------------------------------------------------------------

    fn hide_window(&mut self, ctx: &Context) {
        if self.pending_action.is_some() {
            return;
        }
        let was_settings = self.in_settings;
        self.capture_current_center(ctx, was_settings, true);
        self.window_dragging = false;
        if self.config_dirty {
            let _ = self.save_config_now();
        }
        self.pending_placement = None;
        self.pending_activation = None;
        self.hotkey_guard = None;
        self.pending_hotkey_show = None;
        // X11/Windows minimize the window so the native event loop keeps
        // delivering wake events. On Wayland winit has no unmap operation and
        // ignores Visible/Minimized(false), so do NOT minimize: once minimized
        // a winit Wayland window can only be restored by a compositor-accepted
        // activation token, and if the compositor rejects the token the
        // launcher becomes unreachable. Keep the surface mapped as a 1x1
        // transparent click-through window instead; it can always be restored
        // by resizing, independent of activation token policy.
        if self.wayland {
            ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(true));
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
                egui::viewport::WindowLevel::Normal,
            ));
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(Vec2::new(1.0, 1.0)));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(1.0, 1.0)));
            self.last_requested_size = Some(Vec2::new(1.0, 1.0));
        } else {
            if self.hide_taskbar {
                crate::platform::tray::minimize_to_tray();
                self.taskbar_style_applied = true;
                self.taskbar_refresh_frames = 0;
            }
            // X11 iconify hints can be ignored by some window managers for
            // undecorated skip-taskbar windows. Unmapping the window is
            // reliable there; the winit proxy still delivers wake events.
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            }
            #[cfg(not(all(unix, not(target_os = "macos"))))]
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        self.hidden = true;
        self.hidden_at = Instant::now();
        self.hidden_focus_lost = ctx.input(|input| input.viewport().focused) != Some(true);
        self.query.clear();
        self.results.clear();
        self.selected = 0;
        self.results_scroll_generation = self.results_scroll_generation.wrapping_add(1);
        self.section.clear();
        self.auto_hide_at = None;
        self.input_focus_pending = false;
        self.preview_open = false;
        self.preview_cache = None;
        self.preview_texture = None;
        self.action_palette = None;
        if self.wayland {
            ctx.request_repaint();
        }
    }

    fn show_window(&mut self, ctx: &Context) {
        self.pending_hotkey_show = None;
        self.hidden = false;
        self.hidden_focus_lost = false;
        self.in_settings = false;
        self.window_dragging = false;
        self.startup_focus_requests = self.startup_focus_requests.max(4);
        self.query.clear();
        self.selected = 0;
        self.results_scroll_generation = self.results_scroll_generation.wrapping_add(1);
        self.auto_hide_at = None;
        self.preview_open = false;
        self.preview_cache = None;
        self.preview_texture = None;
        self.action_palette = None;
        self.last_show_at = Instant::now();
        self.compact_window = self.should_use_compact();
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        if self.wayland {
            ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(false));
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(MIN_WINDOW_SIZE));
            // winit ignores this on Wayland, but send it anyway so an older
            // minimized surface gets a chance to recover if we were started
            // by a build that minimized before this fix.
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        } else {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        }
        if self.hide_taskbar {
            self.taskbar_style_applied = false;
            self.taskbar_refresh_frames = 2;
        }
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
            egui::viewport::WindowLevel::AlwaysOnTop,
        ));
        self.position_window(ctx, false);
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        self.input_focus_pending = true;
        self.update_results(ctx);
        ctx.request_repaint();
    }

    /// With no query, the launcher stays compact unless there are favorites to
    /// show below the search field.
    fn should_use_compact(&self) -> bool {
        use_compact_window(&self.query, !self.config.favorites.is_empty())
    }

    fn sync_launcher_size(&mut self, ctx: &Context) {
        if self.in_settings {
            return;
        }
        let compact = self.should_use_compact();
        let base = if compact {
            COMPACT_SIZE
        } else {
            self.launcher_size()
        };
        let size = self.fit_window_size(ctx, base);
        if compact == self.compact_window && self.last_requested_size == Some(size) {
            return;
        }
        self.compact_window = compact;
        self.position_window(ctx, false);
        ctx.request_repaint();
    }

    /// Bring an already-visible launcher to the front without resetting the
    /// current query, section or settings page.
    fn raise_window(&mut self, ctx: &Context) {
        self.hidden = false;
        self.window_dragging = false;
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        if self.wayland {
            ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(false));
        } else {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        }
        if self.hide_taskbar {
            self.taskbar_style_applied = false;
            self.taskbar_refresh_frames = 2;
        }
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
            egui::viewport::WindowLevel::AlwaysOnTop,
        ));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        self.startup_focus_requests = self.startup_focus_requests.max(4);
        ctx.request_repaint_after(Duration::from_millis(40));
        self.input_focus_pending = true;
        self.last_show_at = Instant::now();
        self.auto_hide_at = None;
        ctx.request_repaint();
    }

    fn schedule_activation(&mut self, ctx: &Context, token: Option<String>) {
        if self.wayland {
            if let Some(token) = token {
                // Let egui/winit process the resize/resize/map commands from
                // this frame before asking the compositor to activate the
                // surface; applying the token in the same frame is racy.
                self.pending_activation = Some((token, Instant::now() + Duration::from_millis(35)));
                ctx.request_repaint_after(Duration::from_millis(35));
            } else {
                // No host token was provided (for example an IPC show). The
                // compositor still shows the window; ask for attention as a
                // best-effort focus fallback.
                ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Critical,
                ));
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
        } else if token.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    fn apply_activation_token(&mut self, ctx: &Context, frame: &eframe::Frame, token: &str) {
        match crate::platform::wayland_activation::activate_existing_window(frame, token) {
            Ok(()) => {}
            Err(error) => {
                eprintln!("kestrel: could not activate the Wayland window: {error}");
            }
        }
        ctx.request_repaint();
    }

    #[cfg(not(all(unix, not(target_os = "macos"))))]
    fn apply_activation_token(&mut self, _ctx: &Context, _frame: &eframe::Frame, _token: &str) {}

    fn monitor_size(ctx: &Context) -> Option<Vec2> {
        ctx.input(|input| input.viewport().monitor_size)
            .filter(|size| size.x > 1.0 && size.y > 1.0)
    }

    fn fit_window_size(&self, ctx: &Context, size: Vec2) -> Vec2 {
        match Self::monitor_size(ctx) {
            Some(monitor) => Self::fit_size_to_monitor(size, monitor),
            None => size,
        }
    }

    fn fit_size_to_monitor(size: Vec2, monitor: Vec2) -> Vec2 {
        Vec2::new(
            size.x.min((monitor.x - 24.0).max(320.0)),
            size.y.min((monitor.y - 24.0).max(84.0)),
        )
    }

    fn request_window_size(&mut self, ctx: &Context, size: Vec2) {
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        self.last_requested_size = Some(size);
    }

    fn monitor_bounds_for_mode(&mut self, ctx: &Context, settings: bool) -> Option<(Pos2, Vec2)> {
        let monitor_size = Self::monitor_size(ctx)?;
        let saved = if settings {
            self.settings_center
        } else {
            self.launcher_center
        };
        let window_center = ctx
            .input(|input| input.viewport().outer_rect)
            .map(|rect| rect.center());
        let reference = saved.or(window_center).unwrap_or(Pos2::new(
            self.monitor_origin.x + 1.0,
            self.monitor_origin.y + 1.0,
        ));
        #[cfg(all(unix, not(target_os = "macos")))]
        if !self.wayland {
            let ppp = ctx.pixels_per_point();
            if let Some((origin, size)) = x11_monitor_bounds_at(
                reference.x as f64 * ppp as f64,
                reference.y as f64 * ppp as f64,
                ppp,
            ) {
                self.monitor_origin = origin;
                return Some((origin, size));
            }
        }
        let _ = reference;
        Some((self.monitor_origin, monitor_size))
    }

    fn position_window(&mut self, ctx: &Context, settings: bool) {
        let Some((origin, monitor)) = self.monitor_bounds_for_mode(ctx, settings) else {
            return;
        };
        let base = if settings {
            SETTINGS_SIZE
        } else if self.compact_window {
            COMPACT_SIZE
        } else {
            self.launcher_size()
        };
        let size = Self::fit_size_to_monitor(base, monitor);
        self.request_window_size(ctx, size);
        let saved = if settings {
            self.settings_center
        } else {
            self.launcher_center
        };
        // Both windows default to the exact center of the current monitor.
        let desired = saved.unwrap_or(Pos2::new(
            origin.x + monitor.x * 0.5,
            origin.y + monitor.y * 0.5,
        ));
        let half = Vec2::new(size.x * 0.5, size.y * 0.5);
        let min_center = Pos2::new(origin.x + half.x, origin.y + half.y);
        let max_center = Pos2::new(
            (origin.x + monitor.x - half.x).max(min_center.x),
            (origin.y + monitor.y - half.y).max(min_center.y),
        );
        let center = Pos2::new(
            desired.x.clamp(min_center.x, max_center.x),
            desired.y.clamp(min_center.y, max_center.y),
        );
        let top_left = Pos2::new(center.x - half.x, center.y - half.y);
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(top_left));
        self.positioned = true;
        self.pending_placement = Some((top_left, 2));
    }

    fn store_window_center(&mut self, settings: bool, center: Pos2, persist: bool) {
        let slot = if settings {
            &mut self.settings_center
        } else {
            &mut self.launcher_center
        };
        let changed = slot.is_none_or(|old| (old - center).length() > 0.5);
        if changed {
            *slot = Some(center);
            if persist {
                let config_slot = if settings {
                    &mut self.config.settings_center
                } else {
                    &mut self.config.launcher_center
                };
                *config_slot = Some([center.x, center.y]);
                self.mark_config_dirty();
            }
        }
    }

    fn capture_current_center(&mut self, ctx: &Context, settings: bool, persist: bool) {
        if self.hidden || self.pending_placement.is_some() {
            return;
        }
        let Some(rect) = ctx.input(|input| input.viewport().outer_rect) else {
            return;
        };
        let center = rect.center();
        self.store_window_center(settings, center, persist);
    }

    fn update_window_drag(&mut self, ctx: &Context) {
        if !self.window_dragging {
            return;
        }
        self.capture_current_center(ctx, self.in_settings, true);
        if !ctx.input(|input| input.pointer.primary_down()) {
            self.window_dragging = false;
        } else {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }

    fn open_settings(&mut self, ctx: &Context, tab: SettingsTab) {
        self.capture_current_center(ctx, false, true);
        self.window_dragging = false;
        self.in_settings = true;
        self.compact_window = false;
        self.settings_tab = tab;
        self.settings_message = None;
        self.confirm_remove = None;
        self.hotkey_recording = false;
        self.autostart_enabled = autostart::enabled();
        self.settings_hotkey = self.config.hotkey.clone();
        self.settings_roots = self.config.file_roots.join("\n");
        self.settings_app_dirs = self.config.app_dirs.join("\n");
        self.extension_json_input.clear();
        self.results_scroll_generation = self.results_scroll_generation.wrapping_add(1);
        self.query.clear();
        self.input_focus_pending = false;
        self.auto_hide_at = None;
        self.position_window(ctx, true);
        self.startup_focus_requests = self.startup_focus_requests.max(4);
        ctx.request_repaint_after(Duration::from_millis(40));
        ctx.request_repaint();
    }

    fn close_settings(&mut self, ctx: &Context) {
        let pending_hotkey = self.settings_hotkey.trim().to_string();
        if !pending_hotkey.is_empty()
            && pending_hotkey != self.config.hotkey
            && self.pending_portal_hotkey.as_deref() != Some(pending_hotkey.as_str())
            && !self.save_and_apply_hotkey(ctx)
        {
            return;
        }
        self.capture_current_center(ctx, true, true);
        self.window_dragging = false;
        if self.config_dirty && !self.save_config_now() {
            return;
        }
        self.in_settings = false;
        self.query.clear();
        self.compact_window = self.should_use_compact();
        self.results_scroll_generation = self.results_scroll_generation.wrapping_add(1);
        self.selected = 0;
        self.settings_message = None;
        self.confirm_remove = None;
        self.hotkey_recording = false;
        self.position_window(ctx, false);
        self.last_show_at = Instant::now();
        self.input_focus_pending = true;
        self.update_results(ctx);
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn save_and_apply_hotkey(&mut self, ctx: &Context) -> bool {
        let spec = self.settings_hotkey.trim().to_string();
        let portal = self.hotkey.is_portal();
        match self.hotkey.register(&spec) {
            Ok(()) => {
                self.global_notice = None;
                let text = if portal {
                    self.pending_portal_hotkey = Some(spec.clone());
                    self.settings_hotkey = spec.clone();
                    tr(
                        "Requesting {} from the desktop's GlobalShortcuts portal — confirm it in the system dialog",
                    )
                    .replacen("{}", &hotkey::display_hotkey(&spec), 1)
                } else {
                    self.config.hotkey = spec.clone();
                    self.settings_hotkey = spec.clone();
                    tr("Global hotkey set to {}").replacen("{}", &hotkey::display_hotkey(&spec), 1)
                };
                self.settings_message = Some(SettingsMessage { text, error: false });
                if !portal {
                    self.save_config_now();
                }
                ctx.request_repaint();
                true
            }
            Err(error) => {
                self.settings_message = Some(SettingsMessage {
                    text: error,
                    error: true,
                });
                false
            }
        }
    }

    fn begin_hotkey_guard(&mut self) {
        self.hotkey_guard = hotkey_guard_from_spec(&self.config.hotkey);
    }

    fn suppress_hotkey_key(&mut self, ctx: &Context) {
        const QUIET_AFTER_ACTIVITY: Duration = Duration::from_millis(140);
        let now = Instant::now();
        let Some(guard) = self.hotkey_guard.take() else {
            return;
        };
        if now >= guard.until {
            return;
        }
        if now >= guard.last_activity + QUIET_AFTER_ACTIVITY {
            return;
        }
        let mut finished = false;
        let mut activity = false;
        let mut released = false;
        let guard_text = guard.text.as_deref();
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                if finished {
                    return true;
                }
                match event {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        repeat,
                        ..
                    } if *key == guard.key => {
                        if guard.released && !*repeat {
                            // The hotkey key was released and pressed again:
                            // this is a real query keystroke.
                            finished = true;
                            true
                        } else {
                            activity = true;
                            false
                        }
                    }
                    egui::Event::Key {
                        key,
                        pressed: false,
                        ..
                    } if *key == guard.key => {
                        activity = true;
                        released = true;
                        true
                    }
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if *key != guard.key
                        && !modifiers.command
                        && !modifiers.ctrl
                        && !modifiers.alt =>
                    {
                        // The user started a new key press; stop guarding.
                        finished = true;
                        true
                    }
                    egui::Event::Ime(ime) => {
                        if let Some(text) = ime_event_text(ime) {
                            if guard_text_matches(guard_text, text) {
                                activity = true;
                                false
                            } else if !text.trim().is_empty() {
                                finished = true;
                                true
                            } else {
                                true
                            }
                        } else {
                            true
                        }
                    }
                    egui::Event::Text(text) => {
                        if guard_text_matches(guard_text, text) {
                            activity = true;
                            false
                        } else if !text.is_empty() && text.chars().any(|ch| ch != ' ') {
                            // The user started typing a real query; stop suppressing.
                            finished = true;
                            true
                        } else {
                            true
                        }
                    }
                    _ => true,
                }
            });
        });
        if finished {
            return;
        }
        let mut guard = guard;
        if activity {
            guard.last_activity = now;
        }
        if released {
            guard.released = true;
        }
        // Keep suppressing repeated hotkey text for as long as repeats keep
        // arriving, but end the guard quickly once they stop so normal typing
        // is never blocked for seconds.
        let deadline = (guard.last_activity + QUIET_AFTER_ACTIVITY).min(guard.until);
        if now >= deadline {
            return;
        }
        self.hotkey_guard = Some(guard);
        ctx.request_repaint_after(deadline.saturating_duration_since(now));
    }

    fn handle_launcher_keys(&mut self, ctx: &Context) {
        self.suppress_hotkey_key(ctx);
        if self.pending_action.is_some() {
            let quit =
                ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Q));
            if quit {
                self.save_all();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        if self.action_palette.is_some() {
            let (close, enter, down, up, toggle) = ctx.input_mut(|input| {
                let close = input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                let enter = input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                let down = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
                let up = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
                let toggle = input.consume_key(egui::Modifiers::COMMAND, egui::Key::K);
                (close, enter, down, up, toggle)
            });
            if close || toggle {
                self.action_palette = None;
                return;
            }
            let mut chosen = None;
            if let Some(palette) = self.action_palette.as_mut() {
                let count = palette.commands.len();
                if count > 0 {
                    if down {
                        palette.selected = (palette.selected + 1) % count;
                    } else if up {
                        palette.selected = (palette.selected + count - 1) % count;
                    } else if enter {
                        chosen = palette.commands.get(palette.selected).copied();
                    }
                }
            }
            if let Some(command) = chosen {
                self.execute_palette_command(ctx, command);
            }
            return;
        }
        let actions = ctx.input_mut(|input| {
            // Evaluate in this exact order: more specific shortcuts must consume
            // their key event before the plain-key checks.
            let quit = input.consume_key(egui::Modifiers::COMMAND, egui::Key::Q);
            let settings = input.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma);
            let palette = input.consume_key(egui::Modifiers::COMMAND, egui::Key::K);
            let preview = input.consume_key(egui::Modifiers::COMMAND, egui::Key::P);
            let escape = input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            let copy = input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)
                || input.consume_key(egui::Modifiers::COMMAND, egui::Key::C);
            let reveal = input.consume_key(egui::Modifiers::ALT, egui::Key::Enter);
            let enter = input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            let tab = input.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
            let down = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
            let up = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
            let page_down = input.consume_key(egui::Modifiers::NONE, egui::Key::PageDown);
            let page_up = input.consume_key(egui::Modifiers::NONE, egui::Key::PageUp);
            KeyActions {
                quit,
                settings,
                escape,
                copy,
                reveal,
                enter,
                tab,
                down,
                up,
                page_down,
                page_up,
                palette,
                preview,
            }
        });
        if actions.quit
            || actions.settings
            || actions.escape
            || actions.copy
            || actions.reveal
            || actions.enter
            || actions.tab
            || actions.down
            || actions.up
            || actions.page_down
            || actions.page_up
            || actions.palette
            || actions.preview
        {
            self.auto_hide_at = None;
        }
        if actions.quit {
            self.save_all();
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if actions.settings {
            self.open_settings(ctx, SettingsTab::General);
            return;
        }
        if actions.escape {
            self.hide_window(ctx);
            return;
        }
        if self.compact_window {
            return;
        }
        if actions.palette {
            self.open_action_palette();
            return;
        }
        if actions.preview {
            self.toggle_preview(ctx);
            return;
        }
        if actions.copy {
            self.secondary_copy();
            return;
        }
        if actions.reveal {
            self.secondary_reveal(ctx);
            return;
        }
        if actions.enter {
            self.activate_index(ctx, self.selected);
            return;
        }
        if actions.tab {
            self.complete_inline(ctx);
            return;
        }
        let count = self.results.len();
        if count == 0 {
            return;
        }
        let page = 6usize;
        if actions.down {
            self.selected = (self.selected + 1) % count;
            self.scroll_to_selected = true;
        } else if actions.up {
            self.selected = (self.selected + count - 1) % count;
            self.scroll_to_selected = true;
        } else if actions.page_down {
            self.selected = (self.selected + page).min(count - 1);
            self.scroll_to_selected = true;
        } else if actions.page_up {
            self.selected = self.selected.saturating_sub(page);
            self.scroll_to_selected = true;
        }
    }

    fn handle_settings_keys(&mut self, ctx: &Context) {
        self.suppress_hotkey_key(ctx);
        if self.hotkey_recording {
            let pressed = ctx.input(|input| {
                for event in &input.events {
                    if let egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = event
                    {
                        return Some((*key, *modifiers));
                    }
                }
                None
            });
            if let Some((key, modifiers)) = pressed {
                if key == egui::Key::Escape {
                    self.hotkey_recording = false;
                    self.settings_message = Some(SettingsMessage {
                        text: "Hotkey recording cancelled".into(),
                        error: false,
                    });
                    return;
                }
                let super_pressed = crate::platform::hotkey::super_key_pressed();
                if let Some(spec) =
                    format_recorded_hotkey_with_super(key, &modifiers, super_pressed)
                {
                    self.hotkey_recording = false;
                    self.settings_hotkey = spec;
                    let _ = self.save_and_apply_hotkey(ctx);
                    return;
                }
            }
            return;
        }
        let (quit, escape) = ctx.input_mut(|input| {
            let quit = input.consume_key(egui::Modifiers::COMMAND, egui::Key::Q);
            let escape = input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            (quit, escape)
        });
        if quit {
            self.save_all();
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if escape {
            self.close_settings(ctx);
        }
    }

    // -----------------------------------------------------------------------
    // Rendering: launcher
    // -----------------------------------------------------------------------

    fn ui_launcher(&mut self, ctx: &Context, theme: &Theme) {
        // The search box is the only text input in the launcher. If a click,
        // window focus change, or IME transition leaves egui without focus on
        // it, restore focus before widgets process this frame's key events so
        // the main window never appears to ignore typing.
        let search_id = Id::new("kestrel_search");
        if self.action_palette.is_none()
            && ctx.input(|input| input.viewport().focused == Some(true))
            && !ctx.memory(|memory| memory.has_focus(search_id))
        {
            ctx.memory_mut(|memory| memory.request_focus(search_id));
            self.input_focus_pending = true;
        }
        let mut panel_rect = Rect::NOTHING;
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                let frame = Frame::NONE
                    .outer_margin(Margin::same(10))
                    .inner_margin(Margin::symmetric(22, 18))
                    .fill(theme.panel)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .corner_radius(CornerRadius::same(22))
                    .shadow(theme.shadow);
                let response = frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if install_drag_region(ctx, ui, "kestrel_launcher_drag") {
                        self.window_dragging = true;
                    }
                    let width = ui.available_width();
                    let mut clicked_index: Option<usize> = None;

                    // Search field row.
                    let (search_rect, _) = ui.allocate_exact_size(Vec2::new(width, 52.0), Sense::hover());
                    {
                        let painter = ui.painter().clone();
                        icons::paint_search(
                            &painter,
                            Pos2::new(search_rect.left() + 16.0, search_rect.center().y),
                            9.5,
                            if self.query.is_empty() { theme.muted } else { theme.accent_bright },
                        );
                    }
                    let pill_reserved = 116.0;
                    let text_rect = Rect::from_min_max(
                        Pos2::new(search_rect.left() + 38.0, search_rect.top() + 2.0),
                        Pos2::new(search_rect.right() - pill_reserved, search_rect.bottom() - 2.0),
                    );
                    let before = self.query.clone();
                    let response = ui.put(
                        text_rect,
                        TextEdit::singleline(&mut self.query)
                            .id(Id::new("kestrel_search"))
                            .frame(false)
                            .margin(Margin::symmetric(0, 0))
                            .font(egui::FontId::proportional(25.0))
                            .text_color(theme.text)
                            .hint_text(
                                RichText::new(tr("Search apps, files and extensions…"))
                                    .color(theme.faint),
                            )
                            .desired_width(f32::INFINITY)
                            .vertical_align(Align::Center),
                    );
                    let query_changed = self.query != before;
                    let search_id = Id::new("kestrel_search");
                    let search_has_focus = ctx.memory(|memory| memory.has_focus(search_id));
                    let window_focused =
                        ctx.input(|input| input.viewport().focused == Some(true));
                    let should_refocus = self.input_focus_pending
                        || (window_focused && !search_has_focus && self.action_palette.is_none());
                    if should_refocus {
                        response.request_focus();
                        if self.input_focus_pending {
                            if let Some(mut state) =
                                egui::widgets::text_edit::TextEditState::load(ctx, search_id)
                            {
                                let end = egui::text::CCursor::new(self.query.chars().count());
                                state
                                    .cursor
                                    .set_char_range(Some(egui::text::CCursorRange::one(end)));
                                state.store(ctx, search_id);
                            }
                            self.input_focus_pending = false;
                        }
                    }
                    if query_changed {
                        self.selected = 0;
                        self.scroll_to_selected = false;
                        self.results_scroll_generation = self.results_scroll_generation.wrapping_add(1);
                        self.auto_hide_at = None;
                        self.action_palette = None;
                        self.completion_cycle = None;
                        if self.query.trim().is_empty() {
                            self.preview_open = false;
                            self.preview_cache = None;
                            self.preview_texture = None;
                        }
                        self.update_results(ctx);
                        self.sync_launcher_size(ctx);
                    }
                    if let Some(hint) = self.completion_hint() {
                        let painter = ui.painter().clone();
                        let query_font = egui::FontId::proportional(25.0);
                        let query_galley = painter.layout_no_wrap(
                            self.query.clone(),
                            query_font.clone(),
                            theme.text,
                        );
                        let text_right = text_rect.right() - 6.0;
                        let mut x = text_rect.left() + query_galley.size().x + 3.0;
                        if x < text_right {
                            let clip = Rect::from_min_max(
                                text_rect.min,
                                Pos2::new(text_rect.right(), text_rect.bottom()),
                            );
                            let ghost_color = theme::mix(theme.faint, theme.accent_bright, 0.16);
                            let painter = painter.with_clip_rect(clip);
                            let y = text_rect.center().y - query_galley.size().y * 0.5;
                            if !hint.suffix.is_empty() {
                                let suffix_galley = painter.layout_no_wrap(
                                    hint.suffix.clone(),
                                    query_font,
                                    ghost_color,
                                );
                                painter.galley(
                                    Pos2::new(x, y),
                                    suffix_galley.clone(),
                                    ghost_color,
                                );
                                x += suffix_galley.size().x + 10.0;
                            }
                            let label_font = egui::FontId::proportional(9.5);
                            let label_galley =
                                painter.layout_no_wrap(hint.label.clone(), label_font, theme.muted);
                            let chip_width = label_galley.size().x + 12.0;
                            if x + chip_width <= text_right {
                                let chip = Rect::from_min_size(
                                    Pos2::new(x, text_rect.center().y - 8.5),
                                    Vec2::new(chip_width, 17.0),
                                );
                                painter.rect_filled(chip, CornerRadius::same(5), theme.surface_alt);
                                painter.rect_stroke(
                                    chip,
                                    CornerRadius::same(5),
                                    Stroke::new(1.0_f32, theme.border),
                                    StrokeKind::Inside,
                                );
                                painter.galley(
                                    Pos2::new(
                                        chip.left() + 6.0,
                                        chip.center().y - label_galley.size().y * 0.5,
                                    ),
                                    label_galley,
                                    theme.muted,
                                );
                            }
                        }
                    }
                    let settings_clicked = {
                        let painter = ui.painter().clone();
                        let label = "SETTINGS";
                        let galley = painter.layout_no_wrap(
                            label.to_string(),
                            theme::bold(10.0),
                            theme.accent_bright,
                        );
                        let icon_width = 14.0;
                        let pill_size = Vec2::new(galley.size().x + icon_width + 28.0, 26.0);
                        let pill = Rect::from_center_size(
                            Pos2::new(
                                search_rect.right() - pill_size.x * 0.5 - 2.0,
                                search_rect.center().y,
                            ),
                            pill_size,
                        );
                        let response = ui.interact(
                            pill,
                            Id::new("kestrel_open_settings"),
                            Sense::click(),
                        );
                        let response = response.on_hover_text(tr("Open settings (Ctrl+,)"));
                        let fill = if response.hovered() {
                            theme.hover
                        } else {
                            theme.accent_soft
                        };
                        painter.rect_filled(pill, CornerRadius::same(13), fill);
                        painter.rect_stroke(
                            pill,
                            CornerRadius::same(13),
                            Stroke::new(1.0_f32, theme.accent_border),
                            StrokeKind::Inside,
                        );
                        let icon_center = Pos2::new(
                            pill.left() + 18.0,
                            pill.center().y,
                        );
                        icons::paint_settings(
                            &painter,
                            icon_center,
                            7.0,
                            theme.accent_bright,
                        );
                        painter.galley(
                            Pos2::new(
                                icon_center.x + 12.0,
                                pill.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            theme.accent_bright,
                        );
                        response.clicked()
                    };
                    if settings_clicked {
                        self.open_settings(ctx, SettingsTab::General);
                        return;
                    }
                    if self.compact_window {
                        return;
                    }
                    // Hairline under the search bar.
                    {
                        let painter = ui.painter().clone();
                        let line = Rect::from_min_max(
                            Pos2::new(search_rect.left(), search_rect.bottom() + 1.0),
                            Pos2::new(search_rect.right(), search_rect.bottom() + 2.0),
                        );
                        icons::paint_hairline(&painter, line, theme.border);
                    }

                    // Section header row.
                    let (header_rect, _) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::hover());
                    {
                        let painter = ui.painter().clone();
                        let section = if self.section.is_empty() {
                            tr("Search")
                        } else {
                            self.section.as_str()
                        };
                        painter.text(
                            Pos2::new(header_rect.left() + 2.0, header_rect.center().y),
                            Align2::LEFT_CENTER,
                            section.to_uppercase(),
                            theme::bold(10.5),
                            theme.faint,
                        );
                        let count_label = match self.results.len() {
                            0 => tr("No results").to_string(),
                            1 => tr("1 result").to_string(),
                            count => tr("{} results").replacen("{}", &count.to_string(), 1),
                        };
                        let right = format!("{count_label}  ·  {:.1} ms", self.last_search_ms);
                        painter.text(
                            Pos2::new(header_rect.right() - 2.0, header_rect.center().y),
                            Align2::RIGHT_CENTER,
                            right,
                            egui::FontId::proportional(11.0),
                            theme.faint,
                        );
                    }

                    let footer_h = FOOTER_HEIGHT;
                    let scroll_h = (ui.available_height() - footer_h - 4.0).max(96.0);
                    let icon_textures = self.prepare_icon_textures(ctx);
                    let preview_snapshot = if self.preview_open {
                        self.preview_cache.clone().map(|data| {
                            let texture = self
                                .preview_texture
                                .as_ref()
                                .map(|(_, texture)| texture.id());
                            (data, texture)
                        })
                    } else {
                        None
                    };
                    let preview_width = if self.preview_open {
                        PREVIEW_WIDTH + 24.0 + 12.0
                    } else {
                        0.0
                    };
                    let list_width = (width - preview_width).max(320.0);
                    let mouse_active = ctx.input(|input| input.pointer.delta() != Vec2::ZERO);
                    let mut hovered_index: Option<usize> = None;
                    let selected_index = self.selected;
                    let scroll_to_selected = self.scroll_to_selected;
                    let results_scroll_salt = self.results_scroll_generation;
                    let results_snapshot: Vec<LauncherItem> = self.results.clone();
                    ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    ui.allocate_ui_with_layout(
                        Vec2::new(list_width, scroll_h),
                        Layout::top_down(Align::Min),
                        |ui| {
                    ScrollArea::vertical()
                        .id_salt(("kestrel_results", results_scroll_salt))
                        .auto_shrink([false, false])
                        .max_height(scroll_h)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            if results_snapshot.is_empty() {
                                let (empty_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), scroll_h.min(240.0)),
                                    Sense::hover(),
                                );
                                let painter = ui.painter().clone();
                                let center = empty_rect.center() + Vec2::new(0.0, -10.0);
                                icons::paint_search(
                                    &painter,
                                    center + Vec2::new(0.0, -24.0),
                                    20.0,
                                    theme.faint,
                                );
                                painter.text(
                                    center + Vec2::new(0.0, 12.0),
                                    Align2::CENTER_CENTER,
                                    tr("No matches"),
                                    theme::bold(17.0),
                                    theme.text,
                                );
                                painter.text(
                                    center + Vec2::new(0.0, 36.0),
                                    Align2::CENTER_CENTER,
                                    tr("Try another spelling, or enable web fallbacks in Settings"),
                                    egui::FontId::proportional(12.0),
                                    theme.muted,
                                );
                            } else {
                                for (idx, item) in results_snapshot.iter().enumerate() {
                                    let (rect, response) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), ROW_HEIGHT),
                                        Sense::click(),
                                    );
                                    let row_rect = rect.shrink2(Vec2::new(0.0, 2.0));
                                    let selected = idx == selected_index;
                                    let hovered = response.hovered();
                                    let painter = ui.painter().clone();
                                    if selected {
                                        painter.rect_filled(row_rect, CornerRadius::same(12), theme.selection);
                                        painter.rect_stroke(
                                            row_rect,
                                            CornerRadius::same(12),
                                            Stroke::new(1.0_f32, theme.selection_border),
                                            StrokeKind::Inside,
                                        );
                                        let bar = Rect::from_min_size(
                                            Pos2::new(row_rect.left() + 1.0, row_rect.center().y - 12.0),
                                            Vec2::new(3.0, 24.0),
                                        );
                                        painter.rect_filled(bar, CornerRadius::same(2), theme.accent);
                                    } else if hovered {
                                        painter.rect_filled(row_rect, CornerRadius::same(12), theme.hover);
                                    }
                                    let icon_rect = Rect::from_center_size(
                                        Pos2::new(row_rect.left() + 34.0, row_rect.center().y),
                                        Vec2::splat(38.0),
                                    );
                                    icons::paint_kind_tile(&painter, icon_rect, item.kind, theme, selected);
                                    if let Some(Some(texture)) = icon_textures.get(idx) {
                                        painter.image(
                                            *texture,
                                            icon_rect.shrink(2.0),
                                            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                            Color32::WHITE,
                                        );
                                    }
                                    let badge_bundle = item.badge.as_ref().map(|badge| {
                                        let text = truncate_chars(badge, 18);
                                        let galley = painter.layout_no_wrap(text, theme::bold(10.0), theme.muted);
                                        let width = galley.size().x + 16.0;
                                        let pill_rect = Rect::from_center_size(
                                            Pos2::new(row_rect.right() - 14.0 - width * 0.5, row_rect.center().y),
                                            Vec2::new(width, 20.0),
                                        );
                                        (galley, pill_rect)
                                    });
                                    if let Some((galley, pill_rect)) = &badge_bundle {
                                        painter.rect_filled(*pill_rect, CornerRadius::same(10), theme.raised);
                                        painter.rect_stroke(
                                            *pill_rect,
                                            CornerRadius::same(10),
                                            Stroke::new(1.0_f32, theme.border),
                                            StrokeKind::Inside,
                                        );
                                        painter.galley(
                                            Pos2::new(
                                                pill_rect.center().x - galley.size().x * 0.5,
                                                pill_rect.center().y - galley.size().y * 0.5,
                                            ),
                                            galley.clone(),
                                            theme.muted,
                                        );
                                    }
                                    let text_left = icon_rect.right() + 14.0;
                                    let text_right = badge_bundle
                                        .as_ref()
                                        .map(|(_, pill_rect)| pill_rect.left() - 12.0)
                                        .unwrap_or(row_rect.right() - 16.0);
                                    let title_y = row_rect.center().y - 10.0;
                                    let subtitle_y = row_rect.center().y + 12.0;
                                    let title_clip = Rect::from_min_max(
                                        Pos2::new(text_left, title_y - 13.0),
                                        Pos2::new(text_right, title_y + 15.0),
                                    );
                                    let subtitle_clip = Rect::from_min_max(
                                        Pos2::new(text_left, subtitle_y - 10.0),
                                        Pos2::new(text_right, subtitle_y + 12.0),
                                    );
                                    let title_color = if item.valid { theme.text } else { theme.faint };
                                    painter
                                        .with_clip_rect(title_clip)
                                        .text(
                                            Pos2::new(text_left, title_y),
                                            Align2::LEFT_CENTER,
                                            truncate_chars(&item.title, 64),
                                            theme::bold(15.5),
                                            title_color,
                                        );
                                    painter
                                        .with_clip_rect(subtitle_clip)
                                        .text(
                                            Pos2::new(text_left, subtitle_y),
                                            Align2::LEFT_CENTER,
                                            truncate_chars(&item.subtitle, 96),
                                            egui::FontId::proportional(12.0),
                                            theme.muted,
                                        );
                                    if hovered && mouse_active {
                                        hovered_index = Some(idx);
                                    }
                                    if selected && scroll_to_selected {
                                        ui.scroll_to_rect(rect, Some(Align::Center));
                                    }
                                    if response.clicked() {
                                        clicked_index = Some(idx);
                                    }
                                }
                            }
                        });
                        },
                    );
                    if self.preview_open {
                        if let Some((data, texture)) = &preview_snapshot {
                            ui_preview_panel(ui, theme, scroll_h, data, *texture);
                        } else {
                            ui_preview_placeholder(ui, theme, scroll_h);
                        }
                    }
                    });
                    if let Some(index) = hovered_index {
                        self.selected = index;
                    }
                    self.scroll_to_selected = false;

                    // Footer row.
                    let (footer_rect, _) = ui.allocate_exact_size(Vec2::new(width, footer_h), Sense::hover());
                    {
                        let painter = ui.painter().clone();
                        let (status, spinning) = self.footer_status();
                        let status_font = egui::FontId::proportional(11.0);
                        let status_galley = painter.layout_no_wrap(
                            status.clone(),
                            status_font.clone(),
                            theme.faint,
                        );
                        let status_reserved = status_galley.size().x
                            + if spinning { 24.0 } else { 10.0 };
                        let hints_right =
                            (footer_rect.right() - status_reserved).max(footer_rect.left() + 2.0);
                        let hints_clip = Rect::from_min_max(
                            Pos2::new(footer_rect.left(), footer_rect.top()),
                            Pos2::new(hints_right, footer_rect.bottom()),
                        );
                        let hints_font = egui::FontId::proportional(11.0);
                        let (full_hints, compact_hints) = if cfg!(target_os = "macos") {
                            (
                                tr("↑↓  ·  Enter Open  ·  Option+Enter Reveal  ·  Cmd+Enter Copy  ·  Cmd+K Actions  ·  Cmd+P Preview  ·  Esc Hide"),
                                tr("↑↓  ·  Enter Open  ·  Cmd+K Actions  ·  Esc Hide"),
                            )
                        } else {
                            (
                                tr("↑↓  ·  Enter Open  ·  Alt+Enter Reveal  ·  Ctrl+Enter Copy  ·  Ctrl+K Actions  ·  Ctrl+P Preview  ·  Esc Hide"),
                                tr("↑↓  ·  Enter Open  ·  Ctrl+K Actions  ·  Esc Hide"),
                            )
                        };
                        let available_hints_width =
                            (hints_right - footer_rect.left() - 4.0).max(0.0);
                        let hints = if painter
                            .layout_no_wrap(
                                full_hints.to_string(),
                                hints_font.clone(),
                                theme.faint,
                            )
                            .size()
                            .x
                            <= available_hints_width
                        {
                            full_hints
                        } else {
                            compact_hints
                        };
                        painter.with_clip_rect(hints_clip).text(
                            Pos2::new(footer_rect.left() + 2.0, footer_rect.center().y),
                            Align2::LEFT_CENTER,
                            hints,
                            hints_font,
                            theme.faint,
                        );
                        if spinning {
                            let phase = ctx.input(|input| input.time) as f32;
                            icons::paint_spinner(
                                &painter,
                                Pos2::new(footer_rect.right() - 10.0, footer_rect.center().y),
                                6.0,
                                phase,
                                theme.accent_bright,
                            );
                            painter.text(
                                Pos2::new(footer_rect.right() - 22.0, footer_rect.center().y),
                                Align2::RIGHT_CENTER,
                                status,
                                status_font,
                                theme.faint,
                            );
                        } else {
                            painter.galley(
                                Pos2::new(
                                    footer_rect.right() - 2.0 - status_galley.size().x,
                                    footer_rect.center().y - status_galley.size().y * 0.5,
                                ),
                                status_galley,
                                theme.faint,
                            );
                        }
                    }

                    if let Some(index) = clicked_index {
                        self.activate_index(ctx, index);
                    }
                });
                panel_rect = response.response.rect;
            });
        if panel_rect.is_positive() {
            self.paint_overlays(ctx, theme, panel_rect);
        }
    }

    fn ui_action_palette(&mut self, ctx: &Context, theme: &Theme) {
        if self.action_palette.is_none() {
            return;
        }
        let mut chosen: Option<PaletteCommand> = None;
        egui::Area::new(Id::new("kestrel_action_palette"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(theme.surface)
                    .stroke(Stroke::new(1.0_f32, theme.accent_border))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::same(14))
                    .shadow(theme.shadow)
                    .show(ui, |ui| {
                        ui.set_width(290.0);
                        let Some(palette) = self.action_palette.as_ref() else {
                            return;
                        };
                        ui.label(
                            RichText::new(truncate_chars(&palette.item.title, 40))
                                .font(theme::bold(13.5))
                                .color(theme.text),
                        );
                        ui.label(
                            RichText::new(tr("Actions · ↑↓ select · Enter run · Esc close"))
                                .font(egui::FontId::proportional(10.5))
                                .color(theme.muted),
                        );
                        ui.add_space(8.0);
                        for (index, command) in palette.commands.iter().enumerate() {
                            let selected = index == palette.selected;
                            let text_color = if selected {
                                theme.on_accent
                            } else {
                                theme.text
                            };
                            let button = Button::new(
                                RichText::new(command.label(palette.pinned))
                                    .font(if selected {
                                        theme::bold(12.5)
                                    } else {
                                        egui::FontId::proportional(12.5)
                                    })
                                    .color(text_color),
                            )
                            .fill(if selected {
                                theme.accent
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(if selected {
                                Stroke::new(1.0_f32, theme.accent_border)
                            } else {
                                Stroke::NONE
                            })
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(290.0, 32.0));
                            if ui.add(button).clicked() {
                                chosen = Some(*command);
                            }
                        }
                    });
            });
        if let Some(command) = chosen {
            self.execute_palette_command(ctx, command);
        }
    }

    fn prepare_icon_textures(&mut self, ctx: &Context) -> Vec<Option<egui::TextureId>> {
        let paths: Vec<Option<PathBuf>> = self
            .results
            .iter()
            .map(|item| item.icon_path.clone())
            .collect();
        paths
            .into_iter()
            .map(|path| self.ensure_icon(ctx, path))
            .collect()
    }

    fn ensure_icon(&mut self, ctx: &Context, path: Option<PathBuf>) -> Option<egui::TextureId> {
        let path = path?;
        if let Some(texture) = self.icon_cache.get(&path) {
            return Some(texture.id());
        }
        if self.icon_failed.contains(&path) {
            return None;
        }
        match image::open(&path) {
            Ok(image) => {
                let rgba = image.to_rgba8();
                let mut resized =
                    image::imageops::resize(&rgba, 64, 64, image::imageops::FilterType::Triangle);
                round_icon_corners(&mut resized, 13.0);
                let color = egui::ColorImage::from_rgba_unmultiplied([64, 64], resized.as_raw());
                let texture = ctx.load_texture(
                    format!("kestrel-wf-icon:{}", path.display()),
                    color,
                    egui::TextureOptions::LINEAR,
                );
                let id = texture.id();
                self.icon_cache.insert(path, texture);
                Some(id)
            }
            Err(_) => {
                self.icon_failed.insert(path);
                None
            }
        }
    }

    fn footer_status(&self) -> (String, bool) {
        if self.pending_action.is_some() {
            return (tr("Extension running").into(), true);
        }
        if !self.config.file_index_enabled {
            return (tr("File index off").into(), false);
        }
        if self.file_indexing {
            let count = self.file_progress.max(self.files.entries.len());
            return (
                tr("Indexing files · {}").replacen("{}", &format_count(count), 1),
                true,
            );
        }
        if self.files.ready {
            let count = self.files.entries.len();
            let suffix = if self.files.truncated {
                tr(" · limit reached")
            } else {
                ""
            };
            return (
                tr("{} files indexed{}")
                    .replacen("{}", &format_count(count), 1)
                    .replacen("{}", suffix, 1),
                false,
            );
        }
        (tr("File index not built").into(), false)
    }

    fn paint_overlays(&self, ctx: &Context, theme: &Theme, panel_rect: Rect) {
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            Id::new("kestrel_overlays"),
        ));
        let mut y = panel_rect.bottom() - 60.0;
        if let Some(label) = &self.pending_action {
            let galley = painter.layout_no_wrap(label.clone(), theme::bold(12.0), theme.text);
            let width = galley.size().x + 52.0;
            let pill =
                Rect::from_center_size(Pos2::new(panel_rect.center().x, y), Vec2::new(width, 34.0));
            painter.rect_filled(pill, CornerRadius::same(17), theme.surface_alt);
            painter.rect_stroke(
                pill,
                CornerRadius::same(17),
                Stroke::new(1.0_f32, theme.accent_border),
                StrokeKind::Inside,
            );
            let phase = ctx.input(|input| input.time) as f32;
            icons::paint_spinner(
                &painter,
                Pos2::new(pill.left() + 18.0, pill.center().y),
                6.5,
                phase,
                theme.accent_bright,
            );
            painter.galley(
                Pos2::new(pill.left() + 34.0, pill.center().y - galley.size().y * 0.5),
                galley,
                theme.text,
            );
            y -= 42.0;
        }
        if let Some(toast) = &self.toast {
            if toast.created.elapsed() >= toast.kind.lifetime() {
                return;
            }
            let message = truncate_chars(&toast.text, 110);
            let color = match toast.kind {
                ToastKind::Info => theme.accent_bright,
                ToastKind::Success => theme.success,
                ToastKind::Warning => theme.warning,
                ToastKind::Error => theme.danger,
            };
            let galley =
                painter.layout_no_wrap(message, egui::FontId::proportional(12.5), theme.text);
            let width = (galley.size().x + 42.0).min(panel_rect.width() - 80.0);
            let pill =
                Rect::from_center_size(Pos2::new(panel_rect.center().x, y), Vec2::new(width, 34.0));
            painter.rect_filled(pill, CornerRadius::same(17), theme.surface_alt);
            painter.rect_stroke(
                pill,
                CornerRadius::same(17),
                Stroke::new(1.0_f32, color),
                StrokeKind::Inside,
            );
            painter.circle_filled(Pos2::new(pill.left() + 16.0, pill.center().y), 3.2, color);
            painter
                .with_clip_rect(pill.shrink2(Vec2::new(26.0, 4.0)))
                .galley(
                    Pos2::new(pill.left() + 28.0, pill.center().y - galley.size().y * 0.5),
                    galley,
                    theme.text,
                );
        }
    }

    // -----------------------------------------------------------------------
    // Rendering: settings
    // -----------------------------------------------------------------------

    fn ui_settings(&mut self, ctx: &Context, theme: &Theme) {
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                let frame = Frame::NONE
                    .outer_margin(Margin::same(10))
                    .inner_margin(Margin::same(0))
                    .fill(theme.panel)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .corner_radius(CornerRadius::same(22))
                    .shadow(theme.shadow);
                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if install_drag_region(ctx, ui, "kestrel_settings_drag") {
                        self.window_dragging = true;
                    }
                    let width = ui.available_width();
                    let (header_rect, _) =
                        ui.allocate_exact_size(Vec2::new(width, 64.0), Sense::hover());
                    {
                        let painter = ui.painter().clone();
                        let brand = Rect::from_min_size(
                            Pos2::new(header_rect.left() + 22.0, header_rect.top() + 15.0),
                            Vec2::splat(34.0),
                        );
                        icons::paint_brand_mark(&painter, brand, theme);
                        painter.text(
                            Pos2::new(brand.right() + 12.0, header_rect.top() + 23.0),
                            Align2::LEFT_CENTER,
                            "Kestrel",
                            theme::bold(18.0),
                            theme.text,
                        );
                        painter.text(
                            Pos2::new(brand.right() + 13.0, header_rect.top() + 43.0),
                            Align2::LEFT_CENTER,
                            tr("Settings"),
                            egui::FontId::proportional(11.5),
                            theme.muted,
                        );
                        icons::paint_hairline(
                            &painter,
                            Rect::from_min_max(
                                Pos2::new(header_rect.left() + 18.0, header_rect.bottom() - 1.0),
                                Pos2::new(header_rect.right() - 18.0, header_rect.bottom()),
                            ),
                            theme.border,
                        );
                    }
                    let done_rect = Rect::from_min_size(
                        Pos2::new(header_rect.right() - 114.0, header_rect.center().y - 17.0),
                        Vec2::new(92.0, 34.0),
                    );
                    let done = ui.put(
                        done_rect,
                        Button::new(
                            RichText::new(tr("Done"))
                                .font(theme::bold(13.0))
                                .color(theme.on_accent),
                        )
                        .fill(theme.accent)
                        .stroke(Stroke::new(1.0_f32, theme.accent_border))
                        .corner_radius(CornerRadius::same(10)),
                    );
                    let done_clicked = done.clicked();

                    let body_height = ui.available_height();
                    let mut next_tab: Option<SettingsTab> = None;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        ui.allocate_ui_with_layout(
                            Vec2::new(214.0, body_height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                Frame::NONE.inner_margin(Margin::symmetric(16, 20)).show(
                                    ui,
                                    |ui| {
                                        ui.set_width(182.0);
                                        ui.spacing_mut().item_spacing.y = 7.0;
                                        let current = self.settings_tab;
                                        for tab in SettingsTab::ALL {
                                            let (rect, response) = ui.allocate_exact_size(
                                                Vec2::new(182.0, 40.0),
                                                Sense::click(),
                                            );
                                            let selected = tab == current;
                                            let painter = ui.painter().clone();
                                            if selected {
                                                painter.rect_filled(
                                                    rect,
                                                    CornerRadius::same(11),
                                                    theme.accent_soft,
                                                );
                                                painter.rect_stroke(
                                                    rect,
                                                    CornerRadius::same(11),
                                                    Stroke::new(1.0_f32, theme.accent_border),
                                                    StrokeKind::Inside,
                                                );
                                            } else if response.hovered() {
                                                painter.rect_filled(
                                                    rect,
                                                    CornerRadius::same(11),
                                                    theme.hover,
                                                );
                                            }
                                            let tile = Rect::from_min_size(
                                                Pos2::new(
                                                    rect.left() + 12.0,
                                                    rect.center().y - 11.0,
                                                ),
                                                Vec2::splat(22.0),
                                            );
                                            painter.rect_filled(
                                                tile,
                                                CornerRadius::same(7),
                                                if selected {
                                                    theme.accent_soft
                                                } else {
                                                    theme.raised
                                                },
                                            );
                                            painter.text(
                                                tile.center(),
                                                Align2::CENTER_CENTER,
                                                tab.glyph(),
                                                theme::bold(11.5),
                                                if selected {
                                                    theme.accent_bright
                                                } else {
                                                    theme.muted
                                                },
                                            );
                                            painter.text(
                                                Pos2::new(tile.right() + 11.0, rect.center().y),
                                                Align2::LEFT_CENTER,
                                                tab.label(),
                                                if selected {
                                                    theme::bold(13.0)
                                                } else {
                                                    egui::FontId::proportional(13.0)
                                                },
                                                if selected { theme.text } else { theme.muted },
                                            );
                                            if response.clicked() {
                                                next_tab = Some(tab);
                                            }
                                        }
                                        ui.add_space(12.0);
                                        ui.separator();
                                        ui.add_space(10.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "Kestrel {}",
                                                env!("CARGO_PKG_VERSION")
                                            ))
                                            .font(egui::FontId::proportional(11.0))
                                            .color(theme.faint),
                                        );
                                        ui.label(
                                            RichText::new(tr("Local-first · no telemetry"))
                                                .font(egui::FontId::proportional(10.5))
                                                .color(theme.faint),
                                        );
                                    },
                                );
                            },
                        );
                        let (divider_rect, _) =
                            ui.allocate_exact_size(Vec2::new(1.0, body_height), Sense::hover());
                        ui.painter().line_segment(
                            [divider_rect.left_center(), divider_rect.right_center()],
                            Stroke::new(1.0_f32, theme.border),
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), body_height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                Frame::NONE.inner_margin(Margin::symmetric(30, 22)).show(
                                    ui,
                                    |ui| {
                                        let content_width = ui.available_width().min(660.0);
                                        let content_height = ui.available_height();
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(content_width, content_height),
                                            Layout::top_down(Align::Min),
                                            |ui| {
                                                ui.set_width(content_width);
                                                ScrollArea::vertical()
                                                    .id_salt("kestrel_settings_scroll")
                                                    .auto_shrink([false, false])
                                                    .show(ui, |ui| {
                                                        let tab = self.settings_tab;
                                                        let (title, description) =
                                                            settings_tab_info(tab);
                                                        ui.label(
                                                            RichText::new(title)
                                                                .font(theme::bold(22.0))
                                                                .color(theme.text),
                                                        );
                                                        ui.add_space(4.0);
                                                        ui.label(
                                                            RichText::new(description)
                                                                .font(egui::FontId::proportional(
                                                                    12.5,
                                                                ))
                                                                .color(theme.muted),
                                                        );
                                                        ui.add_space(14.0);
                                                        if let Some(message) =
                                                            self.settings_message.clone()
                                                        {
                                                            settings_banner(
                                                                ui,
                                                                theme,
                                                                &message.text,
                                                                message.error,
                                                            );
                                                            ui.add_space(6.0);
                                                        }
                                                        match tab {
                                                            SettingsTab::General => self
                                                                .settings_general(ui, ctx, theme),
                                                            SettingsTab::Aliases => self
                                                                .settings_aliases(ui, ctx, theme),
                                                            SettingsTab::Appearance => self
                                                                .settings_appearance(
                                                                    ui, ctx, theme,
                                                                ),
                                                            SettingsTab::Files => {
                                                                self.settings_files(ui, ctx, theme)
                                                            }
                                                            SettingsTab::Clipboard => self
                                                                .settings_clipboard(ui, ctx, theme),
                                                            SettingsTab::Extensions => self
                                                                .settings_extensions(
                                                                    ui, ctx, theme,
                                                                ),
                                                            SettingsTab::About => {
                                                                self.settings_about(ui, ctx, theme)
                                                            }
                                                        }
                                                        ui.add_space(14.0);
                                                        ui.label(
                                                            RichText::new(tr(
                                                                "Changes are saved automatically.",
                                                            ))
                                                            .font(egui::FontId::proportional(10.5))
                                                            .color(theme.faint),
                                                        );
                                                    });
                                            },
                                        );
                                    },
                                );
                            },
                        );
                    });
                    if let Some(tab) = next_tab {
                        self.settings_tab = tab;
                        self.settings_message = None;
                        self.confirm_remove = None;
                    }
                    if done_clicked {
                        self.close_settings(ctx);
                    }
                });
            });
    }

    fn settings_general(&mut self, ui: &mut Ui, ctx: &Context, theme: &Theme) {
        if let Some(notice) = self.global_notice.clone() {
            settings_banner(ui, theme, &notice, true);
            ui.add_space(6.0);
        }
        let mut apply_hotkey = false;
        let portal_backend = self.hotkey.is_portal();
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Global hotkey");
            settings_hint(
                ui,
                theme,
                tr(if portal_backend {
                    "Wayland: the shortcut is registered through the desktop's GlobalShortcuts portal. \
                     The desktop may show a confirmation dialog and can let you choose the final \
                     key combination; a desktop-provided activation token restores the minimized \
                     window. Without the portal, bind a system shortcut to `kestrel --show` \
                     (restoring a minimized window then depends on the compositor)."
                } else {
                    "Summon Kestrel from any application. Works on Windows, macOS and X11 desktops."
                }),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let hotkey_edit = ui.add_sized(
                    [240.0, CONTROL_HEIGHT],
                    TextEdit::singleline(&mut self.settings_hotkey)
                        .id(Id::new("settings_hotkey"))
                        .font(egui::FontId::monospace(13.0))
                        .margin(Margin::symmetric(10, 4))
                        .vertical_align(Align::Center)
                        .hint_text(if cfg!(target_os = "macos") {
                            "Option+Space"
                        } else {
                            "Ctrl+Space"
                        }),
                );
                let submitted = ui.input(|input| input.key_pressed(egui::Key::Enter));
                if hotkey_edit.lost_focus()
                    && (submitted || self.settings_hotkey.trim() != self.config.hotkey)
                {
                    apply_hotkey = true;
                }
                if ui
                    .add(
                        Button::new(RichText::new(tr("Apply")).color(theme.on_accent))
                            .fill(theme.accent)
                            .stroke(Stroke::new(1.0_f32, theme.accent_border))
                            .min_size(Vec2::new(84.0, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    apply_hotkey = true;
                }
                if ui
                    .add(
                        Button::new(tr("Reset to default"))
                            .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    self.settings_hotkey = Config::default().hotkey;
                }
                let record_label = if self.hotkey_recording {
                    tr("Recording…")
                } else {
                    tr("Record shortcut")
                };
                if ui
                    .add(Button::new(record_label).min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
                    .clicked()
                {
                    self.hotkey_recording = !self.hotkey_recording;
                }
            });
            ui.add_space(6.0);
            if self.hotkey_recording {
                settings_hint(
                    ui,
                    theme,
                    if cfg!(target_os = "macos") {
                        "Press the new key combination now (for example Cmd+Shift+K). Press Esc to cancel."
                    } else {
                        "Press the new key combination now (for example Ctrl+Shift+K). Press Esc to cancel."
                    },
                );
            }
            settings_hint(
                ui,
                theme,
                &if cfg!(target_os = "macos") {
                    tr("Example syntax: Cmd+Space · Option+Space · Cmd+Shift+P (currently {})")
                } else {
                    tr("Example syntax: Ctrl+Space · Alt+Space · Super+K · Ctrl+Shift+P (currently {})")
                }
                .replacen("{}", &hotkey::display_hotkey(&self.config.hotkey), 1),
            );
        });
        if apply_hotkey {
            let _ = self.save_and_apply_hotkey(ctx);
        }

        let mut startup_value = self.autostart_enabled;
        let mut startup_changed = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Startup");
            startup_changed = settings_toggle_row(
                ui,
                theme,
                "Launch at login",
                "Start Kestrel automatically when you sign in. Uses the Windows Run key, a freedesktop autostart entry or a macOS LaunchAgent.",
                &mut startup_value,
            );
        });
        if startup_changed {
            match autostart::set_enabled(startup_value) {
                Ok(()) => {
                    self.autostart_enabled = autostart::enabled();
                    self.settings_message = Some(SettingsMessage {
                        text: if self.autostart_enabled {
                            "Kestrel will start when you sign in".into()
                        } else {
                            "Kestrel will no longer start automatically".into()
                        },
                        error: false,
                    });
                }
                Err(error) => {
                    self.autostart_enabled = autostart::enabled();
                    self.settings_message = Some(SettingsMessage {
                        text: error,
                        error: true,
                    });
                }
            }
        }

        let mut terminal_changed = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Command line");
            settings_hint(
                ui,
                theme,
                "Type `>` in the launcher to open a terminal, or `> command` to run a command there. Terminal and shell can be left empty to auto-detect.",
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(tr("Terminal"))
                    .font(theme::bold(11.0))
                    .color(theme.muted),
            );
            let response = ui.add_sized(
                [ui.available_width().min(440.0), CONTROL_HEIGHT],
                TextEdit::singleline(&mut self.config.terminal)
                    .id(Id::new("settings_terminal"))
                    .font(egui::FontId::monospace(13.0))
                    .margin(Margin::symmetric(10, 4))
                    .vertical_align(Align::Center)
                    .hint_text(tr("Auto-detect ($TERMINAL, gnome-terminal…)")),
            );
            terminal_changed |= response.changed();
            ui.add_space(6.0);
            ui.label(
                RichText::new(tr("Shell"))
                    .font(theme::bold(11.0))
                    .color(theme.muted),
            );
            let response = ui.add_sized(
                [ui.available_width().min(440.0), CONTROL_HEIGHT],
                TextEdit::singleline(&mut self.config.shell)
                    .id(Id::new("settings_shell"))
                    .font(egui::FontId::monospace(13.0))
                    .margin(Margin::symmetric(10, 4))
                    .vertical_align(Align::Center)
                    .hint_text(tr("Auto-detect ($SHELL, fallback sh)")),
            );
            terminal_changed |= response.changed();
            settings_hint(
                ui,
                theme,
                "Shell priority: this setting → $SHELL → /bin/sh (Unix); configured shell → COMSPEC/cmd.exe (Windows).",
            );
        });
        if terminal_changed {
            self.mark_config_dirty();
        }

        let mut changed = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Language");
            settings_row_frame(ui, theme, |ui| {
                ui.horizontal(|ui| {
                    let text_width = (ui.available_width() - 150.0).max(120.0);
                    ui.vertical(|ui| {
                        ui.set_width(text_width);
                        ui.label(
                            RichText::new(crate::i18n::tr("Language"))
                                .font(theme::bold(13.0))
                                .color(theme.text),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(crate::i18n::tr(
                                "Interface language. Most UI text updates immediately in Settings.",
                            ))
                            .font(egui::FontId::proportional(11.5))
                            .color(theme.muted),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let current = crate::i18n::Language::from_config(&self.config.language);
                        egui::ComboBox::from_id_salt("kestrel_language")
                            .selected_text(current.display_name())
                            .show_ui(ui, |ui| {
                                for language in crate::i18n::Language::all() {
                                    let response = ui.selectable_label(
                                        current == language,
                                        language.display_name(),
                                    );
                                    if response.clicked() && current != language {
                                        self.config.language = language.code().to_string();
                                        crate::i18n::set_language(language);
                                        changed = true;
                                    }
                                }
                            });
                    });
                });
            });
        });
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Window");
            changed |= settings_toggle_row(
                ui,
                theme,
                "Hide when switching apps",
                "Automatically hide the launcher when another application gets focus.",
                &mut self.config.hide_on_blur,
            );
            changed |= settings_toggle_row(
                ui,
                theme,
                "Hide window to tray",
                if self.tray_available {
                    "Give Kestrel no taskbar button; when idle only the tray icon remains, and the tray icon, global hotkey or `kestrel --show` brings the window back. Restart Kestrel to apply."
                } else {
                    "The system tray icon is unavailable in this session, so the window stays in the taskbar instead."
                },
                &mut self.config.hide_to_tray,
            );
        });
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Search results");
            changed |= settings_toggle_row(
                ui,
                theme,
                "Usage ranking",
                "Learn from usage and rank frequently used results higher.",
                &mut self.config.usage_ranking,
            );
            settings_hint(
                ui,
                theme,
                "Web searches such as Google are ordinary URL aliases. Edit or add them on the Aliases page.",
            );
            let ime_before = self.config.disable_search_ime;
            let ime_changed = settings_toggle_row(
                ui,
                theme,
                "Disable input method in search",
                "Send keystrokes directly to the search box without activating the system IME; pinyin matching still finds Chinese apps and files. Restart Kestrel to apply.",
                &mut self.config.disable_search_ime,
            );
            if ime_changed && self.config.disable_search_ime != ime_before {
                self.settings_message = Some(SettingsMessage {
                    text: tr("Restart Kestrel to apply the input method setting").into(),
                    error: false,
                });
            }
            changed |= ime_changed;
            changed |= settings_slider_row(ui, theme, "Maximum results", None, |ui| {
                styled_slider(
                    ui,
                    theme,
                    &mut self.config.max_results,
                    20..=120,
                    "max_results",
                )
            });
        });
        if changed {
            self.mark_config_dirty();
        }

        let apps_count = self.apps.len();
        let apps_stat = if self.apps_scanning {
            tr("Scanning…").to_string()
        } else {
            format_count(apps_count)
        };
        let extension_count = self.extensions.extensions.len();
        let command_count = self.extensions.command_count();
        let files_ready = self.files.ready;
        let files_count = self.files.entries.len();
        let files_indexing = self.file_indexing;
        let config_path = paths::config_file().display().to_string();
        let data_path = paths::data_dir().display().to_string();
        let mut refresh_apps = false;
        let mut reload_extensions = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Status");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                settings_stat(ui, theme, "Applications", &apps_stat);
                settings_stat(ui, theme, "Extensions", &format_count(extension_count));
                settings_stat(ui, theme, "Commands", &format_count(command_count));
                settings_stat(ui, theme, "Files indexed", &format_count(files_count));
            });
            ui.add_space(8.0);
            let file_status = if !self.config.file_index_enabled {
                tr("File index disabled").to_string()
            } else if files_indexing {
                tr("File index is rebuilding in the background").to_string()
            } else if files_ready {
                tr("File index ready · {} entries").replacen("{}", &format_count(files_count), 1)
            } else {
                tr("File index has not been built yet").to_string()
            };
            ui.label(
                RichText::new(file_status)
                    .font(egui::FontId::proportional(12.0))
                    .color(theme.muted),
            );
            ui.add_space(4.0);
            settings_hint(ui, theme, &format!("Config: {config_path}"));
            settings_hint(ui, theme, &format!("Data: {data_path}"));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if ui
                    .add(
                        Button::new(tr("Refresh applications"))
                            .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    refresh_apps = true;
                }
                if ui
                    .add(
                        Button::new(tr("Reload extensions"))
                            .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    reload_extensions = true;
                }
            });
        });
        if refresh_apps {
            self.settings_message = Some(SettingsMessage {
                text: "Scanning applications…".into(),
                error: false,
            });
            self.start_app_scan(ctx, AppScanNotice::SettingsRefreshed);
        }
        if reload_extensions {
            self.extensions.reload();
            self.icon_cache.clear();
            self.icon_failed.clear();
            self.settings_message = Some(SettingsMessage {
                text: tr("Reloaded {} extensions").replacen(
                    "{}",
                    &self.extensions.extensions.len().to_string(),
                    1,
                ),
                error: false,
            });
        }
    }

    fn settings_aliases(&mut self, ui: &mut Ui, ctx: &Context, theme: &Theme) {
        let mut changed = false;
        let mut remove_alias: Option<usize> = None;
        let mut add_alias = false;
        let mut add_example: Option<Alias> = None;
        let examples = crate::config::default_aliases();
        let reserved = alias_reserved_keywords(&self.config);
        let keyword_counts = alias_keyword_counts(&self.config.aliases);
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Keyword aliases");
            settings_hint(
                ui,
                theme,
                "Type a keyword and optional arguments in the launcher (for example `g rust`, `docs` or `gh repo {query}`). Aliases can open URLs (with `{query}` percent-encoded), open paths or apps, copy text, run a shell command or launcher, or invoke an extension command.",
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(tr("Examples"))
                    .font(theme::bold(11.0))
                    .color(theme.faint),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                for example in &examples {
                    let exists = self
                        .config
                        .aliases
                        .iter()
                        .any(|alias| alias.keyword.eq_ignore_ascii_case(&example.keyword));
                    let label = if exists {
                        format!("{} ✓", example.name)
                    } else {
                        tr("Add {}").replacen("{}", &example.name, 1)
                    };
                    let response =
                        ui.add_enabled(!exists, Button::new(label).min_size(Vec2::new(0.0, 28.0)));
                    if response.clicked() {
                        add_example = Some(example.clone());
                    }
                }
            });
            ui.add_space(12.0);
            for (index, alias) in self.config.aliases.iter_mut().enumerate() {
                let name_before = alias.name.clone();
                let keyword_before = alias.keyword.clone();
                let kind = AliasActionKind::of(&alias.action);
                let target = AliasActionKind::target_text(&alias.action);
                let mut new_kind = kind;
                let mut new_target = target.clone();
                let issue = alias_issue(alias, &keyword_counts, &reserved);
                Frame::NONE
                    .fill(theme.surface_alt)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(10))
                    .outer_margin(Margin::symmetric(0, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add_sized(
                                [150.0, CONTROL_HEIGHT],
                                TextEdit::singleline(&mut alias.name)
                                    .id(Id::new(("alias_name", index)))
                                    .margin(Margin::symmetric(10, 4))
                                    .vertical_align(Align::Center)
                                    .hint_text(tr("Name")),
                            );
                            ui.add_sized(
                                [100.0, CONTROL_HEIGHT],
                                TextEdit::singleline(&mut alias.keyword)
                                    .id(Id::new(("alias_keyword", index)))
                                    .margin(Margin::symmetric(10, 4))
                                    .vertical_align(Align::Center)
                                    .hint_text(tr("keyword")),
                            );
                            egui::ComboBox::from_id_salt(("alias_kind", index))
                                .selected_text(kind.label())
                                .width(110.0)
                                .show_ui(ui, |ui| {
                                    for option in AliasActionKind::ALL {
                                        ui.selectable_value(&mut new_kind, option, option.label());
                                    }
                                });
                            if ui
                                .add(
                                    Button::new(tr("Remove"))
                                        .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                                )
                                .clicked()
                            {
                                remove_alias = Some(index);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let target_width = ui.available_width();
                            ui.add_sized(
                                [target_width, CONTROL_HEIGHT],
                                TextEdit::singleline(&mut new_target)
                                    .id(Id::new(("alias_target", index)))
                                    .margin(Margin::symmetric(10, 4))
                                    .vertical_align(Align::Center)
                                    .hint_text(kind.target_hint()),
                            );
                        });
                        ui.add_space(3.0);
                        if let Some(issue) = issue {
                            ui.label(
                                RichText::new(issue)
                                    .font(egui::FontId::proportional(11.0))
                                    .color(theme.warning),
                            );
                        } else if !alias.keyword.trim().is_empty() && !alias.action.is_blank() {
                            ui.label(
                                RichText::new(alias_preview(alias))
                                    .font(egui::FontId::proportional(11.0))
                                    .color(theme.muted),
                            );
                        }
                        if new_kind != kind || new_target != target {
                            alias.action = new_kind.build(&new_target);
                            changed = true;
                        }
                    });
                if alias.name != name_before || alias.keyword != keyword_before {
                    changed = true;
                }
            }
            if ui
                .add(Button::new(tr("Add alias")).min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
                .clicked()
            {
                add_alias = true;
            }
        });
        if let Some(index) = remove_alias {
            if index < self.config.aliases.len() {
                self.config.aliases.remove(index);
                changed = true;
            }
        }
        if let Some(example) = add_example {
            if !self
                .config
                .aliases
                .iter()
                .any(|alias| alias.keyword.eq_ignore_ascii_case(&example.keyword))
            {
                self.config.aliases.push(example);
                changed = true;
            }
        }
        if add_alias {
            let keyword = next_alias_keyword(&self.config.aliases);
            self.config.aliases.push(Alias {
                name: tr("New alias").into(),
                keyword,
                action: ShortcutAction::Path { path: "~/".into() },
            });
            changed = true;
        }
        if changed {
            self.mark_config_dirty();
            self.update_results(ctx);
        }

        let mut favorites_changed = false;
        let mut remove_favorite: Option<usize> = None;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Favorites");
            settings_hint(
                ui,
                theme,
                "Pin any result from the launcher's action menu. Favorites appear first when the query is empty.",
            );
            ui.add_space(4.0);
            if self.config.favorites.is_empty() {
                settings_hint(ui, theme, "No favorites yet");
            } else {
                for (index, favorite) in self.config.favorites.iter().enumerate() {
                    Frame::NONE
                        .fill(theme.surface_alt)
                        .stroke(Stroke::new(1.0_f32, theme.border))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(12, 8))
                        .outer_margin(Margin::symmetric(0, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(truncate_chars(&favorite.title, 40))
                                            .font(theme::bold(12.5))
                                            .color(theme.text),
                                    );
                                    ui.label(
                                        RichText::new(truncate_chars(
                                            &AliasActionKind::target_text(&favorite.action),
                                            64,
                                        ))
                                        .font(egui::FontId::proportional(11.0))
                                        .color(theme.muted),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            Button::new(tr("Remove"))
                                                .min_size(Vec2::new(0.0, 28.0)),
                                        )
                                        .clicked()
                                    {
                                        remove_favorite = Some(index);
                                    }
                                });
                            });
                        });
                }
            }
        });
        if let Some(index) = remove_favorite {
            if index < self.config.favorites.len() {
                self.config.favorites.remove(index);
                favorites_changed = true;
            }
        }
        if favorites_changed {
            self.mark_config_dirty();
            self.update_results(ctx);
        }
    }

    fn settings_appearance(&mut self, ui: &mut Ui, _ctx: &Context, theme: &Theme) {
        let mut changed = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Theme");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if choice_chip(ui, theme, "Dark", self.config.dark_mode).clicked() {
                    self.config.dark_mode = true;
                    changed = true;
                }
                if choice_chip(ui, theme, "Light", !self.config.dark_mode).clicked() {
                    self.config.dark_mode = false;
                    changed = true;
                }
            });
            ui.add_space(14.0);
            settings_heading(ui, theme, "Accent colour");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (id, name, hex) in ACCENTS {
                    let selected = self.config.accent == id;
                    let color = Color32::from_rgb(
                        ((hex >> 16) & 0xFF) as u8,
                        ((hex >> 8) & 0xFF) as u8,
                        (hex & 0xFF) as u8,
                    );
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                    let center = rect.center();
                    let painter = ui.painter().clone();
                    if selected {
                        painter.circle_filled(center, 16.0, theme.surface);
                        painter.circle_stroke(center, 17.5, Stroke::new(2.0_f32, color));
                        painter.circle_filled(center, 12.5, color);
                    } else {
                        painter.circle_filled(center, 13.0, color);
                        if response.hovered() {
                            painter.circle_stroke(
                                center,
                                16.5,
                                Stroke::new(1.0_f32, theme.border_strong),
                            );
                        }
                    }
                    let response = response.on_hover_text(name);
                    if response.clicked() && !selected {
                        self.config.accent = id.to_string();
                        changed = true;
                    }
                }
            });
            ui.add_space(14.0);
            changed |= settings_slider_row(
                ui,
                theme,
                "Panel opacity",
                Some(
                    "Transparency requires a compositing window manager. The launcher stays readable at every setting.",
                ),
                |ui| {
                    styled_slider(
                        ui,
                        theme,
                        &mut self.config.opacity,
                        0.65..=1.0,
                        "opacity",
                    )
                },
            );
        });
        if changed {
            self.mark_config_dirty();
        }

        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Preview");
            ui.add_space(4.0);
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 68.0), Sense::hover());
            let painter = ui.painter().clone();
            painter.rect_filled(rect, CornerRadius::same(14), theme.selection);
            painter.rect_stroke(
                rect,
                CornerRadius::same(14),
                Stroke::new(1.0_f32, theme.selection_border),
                StrokeKind::Inside,
            );
            let icon_rect = Rect::from_center_size(
                Pos2::new(rect.left() + 38.0, rect.center().y),
                Vec2::splat(40.0),
            );
            icons::paint_kind_tile(&painter, icon_rect, ItemKind::Application, theme, true);
            painter.text(
                Pos2::new(icon_rect.right() + 16.0, rect.center().y - 10.0),
                Align2::LEFT_CENTER,
                "Kestrel",
                theme::bold(15.5),
                theme.text,
            );
            painter.text(
                Pos2::new(icon_rect.right() + 16.0, rect.center().y + 12.0),
                Align2::LEFT_CENTER,
                tr("Fast, local and keyboard-first"),
                egui::FontId::proportional(12.0),
                theme.muted,
            );
            ui.add_space(8.0);
            settings_hint(
                ui,
                theme,
                "Typography uses your system UI font with a CJK fallback for Chinese, Japanese and Korean names.",
            );
        });
    }

    fn settings_files(&mut self, ui: &mut Ui, ctx: &Context, theme: &Theme) {
        let mut changed = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "File search");
            changed |= settings_toggle_row(
                ui,
                theme,
                "Background file index",
                "Search files and folders by name from the launcher.",
                &mut self.config.file_index_enabled,
            );
            changed |= settings_toggle_row(
                ui,
                theme,
                "Include hidden files",
                "Also index dotfiles and hidden folders.",
                &mut self.config.include_hidden_files,
            );
            changed |= settings_slider_row(ui, theme, "Maximum indexed entries", None, |ui| {
                styled_slider(
                    ui,
                    theme,
                    &mut self.config.file_index_max,
                    10_000..=500_000,
                    "file_index_max",
                )
            });
            changed |= settings_slider_row(ui, theme, "Maximum folder depth", None, |ui| {
                styled_slider(
                    ui,
                    theme,
                    &mut self.config.file_index_depth,
                    2..=16,
                    "file_index_depth",
                )
            });
            settings_hint(
                ui,
                theme,
                "Symbolic links and common build/vendor folders (node_modules, target, .git, Library, AppData) are skipped to keep indexing fast.",
            );
        });

        let mut apply_apps = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Portable apps & AppImage");
            settings_hint(
                ui,
                theme,
                "Extra folders scanned for `.AppImage` files, executable programs, `.desktop` entries (Linux), `.app` bundles (macOS) or `.exe`/`.lnk`/`.url` (Windows). Defaults such as ~/Applications and ~/Apps are also scanned. One folder per line; ~ is expanded automatically.",
            );
            ui.add_space(6.0);
            ui.add(
                TextEdit::multiline(&mut self.settings_app_dirs)
                    .id(Id::new("settings_app_dirs"))
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .font(egui::FontId::monospace(12.0))
                    .hint_text("~/Applications\n~/Apps\n/opt/portable"),
            );
            ui.add_space(6.0);
            if ui
                .add(
                    Button::new(RichText::new(tr("Apply & refresh apps")).color(theme.on_accent))
                        .fill(theme.accent)
                        .stroke(Stroke::new(1.0_f32, theme.accent_border))
                        .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                )
                .clicked()
            {
                apply_apps = true;
            }
        });

        let mut apply = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Search roots");
            settings_hint(
                ui,
                theme,
                "One folder per line. Leave empty to use your home folder. ~ is expanded automatically.",
            );
            ui.add_space(6.0);
            ui.add(
                TextEdit::multiline(&mut self.settings_roots)
                    .id(Id::new("settings_roots"))
                    .desired_rows(4)
                    .desired_width(f32::INFINITY)
                    .font(egui::FontId::monospace(12.0))
                    .hint_text("~/Documents\n~/Projects"),
            );
            ui.add_space(6.0);
            if ui
                .add(
                    Button::new(RichText::new(tr("Apply & reindex")).color(theme.on_accent))
                        .fill(theme.accent)
                        .stroke(Stroke::new(1.0_f32, theme.accent_border))
                        .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                )
                .clicked()
            {
                apply = true;
            }
        });

        if changed {
            self.mark_config_dirty();
        }
        if apply {
            let roots: Vec<String> = self
                .settings_roots
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(ToString::to_string)
                .collect();
            self.config.file_roots = roots;
            self.save_config_now();
            self.files = Arc::new(FileIndex::default());
            self.bump_file_search_generation();
            self.start_file_index(ctx, false);
            self.settings_message = Some(SettingsMessage {
                text: "File index rebuild started in the background".into(),
                error: false,
            });
        }
        if apply_apps {
            let dirs: Vec<String> = self
                .settings_app_dirs
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(ToString::to_string)
                .collect();
            self.config.app_dirs = dirs;
            self.save_config_now();
            self.icon_cache.clear();
            self.icon_failed.clear();
            self.settings_message = Some(SettingsMessage {
                text: "Scanning applications…".into(),
                error: false,
            });
            self.start_app_scan(ctx, AppScanNotice::SettingsScanned);
        }

        let status = if !self.config.file_index_enabled {
            tr("The file index is disabled. Enable it and apply to rebuild.").to_string()
        } else if self.file_indexing {
            tr("Indexing… {} entries discovered so far").replacen(
                "{}",
                &format_count(self.file_progress.max(self.files.entries.len())),
                1,
            )
        } else if let Some(error) = &self.file_error {
            tr("Indexer error: {error}").replacen("{error}", error, 1)
        } else if self.files.ready {
            tr("{} entries indexed{}")
                .replacen("{}", &format_count(self.files.entries.len()), 1)
                .replacen(
                    "{}",
                    if self.files.truncated {
                        tr(" (entry limit reached)")
                    } else {
                        ""
                    },
                    1,
                )
        } else {
            tr("No index yet").to_string()
        };
        let mut reindex = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Index status");
            ui.label(
                RichText::new(status)
                    .font(egui::FontId::proportional(12.5))
                    .color(theme.text),
            );
            ui.add_space(6.0);
            if ui
                .add_enabled(
                    !self.file_indexing,
                    Button::new(tr("Rebuild now")).min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                )
                .clicked()
            {
                reindex = true;
            }
        });
        if reindex {
            self.save_config_now();
            self.files = Arc::new(FileIndex::default());
            self.bump_file_search_generation();
            self.start_file_index(ctx, false);
            self.settings_message = Some(SettingsMessage {
                text: "File index rebuild started".into(),
                error: false,
            });
        }
    }

    fn settings_clipboard(&mut self, ui: &mut Ui, _ctx: &Context, theme: &Theme) {
        let mut enabled_changed = false;
        let mut changed = false;
        let mut clear_history = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Clipboard history");
            enabled_changed |= settings_toggle_row(
                ui,
                theme,
                "Record copied text",
                "Save text copies while Kestrel is running for quick recall.",
                &mut self.config.clipboard_enabled,
            );
            changed |= settings_slider_row(ui, theme, "Maximum clips", None, |ui| {
                styled_slider(
                    ui,
                    theme,
                    &mut self.config.clipboard_limit,
                    20..=1_000,
                    "clipboard_limit",
                )
            });
            changed |= settings_slider_row(
                ui,
                theme,
                "Keep clips for days",
                Some("0 keeps clips forever."),
                |ui| {
                    styled_slider(
                        ui,
                        theme,
                        &mut self.config.clipboard_retention_days,
                        0..=90,
                        "clipboard_retention_days",
                    )
                },
            );
            if clipboard::auto_paste_supported() {
                changed |= settings_toggle_row(
                    ui,
                    theme,
                    "Auto-paste after copy",
                    "After Enter copies a result or clipboard item, send the platform paste shortcut to the previously focused app. macOS may request Accessibility permission; on Linux this uses X11 XTest in X11 sessions and never opens a desktop remote-control session.",
                    &mut self.config.auto_paste,
                );
            } else {
                settings_hint(
                    ui,
                    theme,
                    "Auto-paste is unavailable on Wayland and Kestrel does not open a desktop remote-control session. Copying puts the item on the clipboard; press Ctrl+V in the target app.",
                );
            }
            settings_hint(
                ui,
                theme,
                "Clipboard recording is opt-in and off by default. Data stays on this device in clipboard.json; images are cached as PNG in clip-images/ and file lists are stored as paths.",
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(
                        tr("{} clips stored · enter `{}` in the launcher")
                            .replacen("{}", &self.clipboard.items.len().to_string(), 1)
                            .replacen("{}", &self.config.clipboard_keyword, 1),
                    )
                    .font(egui::FontId::proportional(12.0))
                    .color(theme.muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            Button::new(tr("Clear clipboard history"))
                                .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                        )
                        .clicked()
                    {
                        clear_history = true;
                    }
                });
            });
        });
        if enabled_changed {
            self.clipboard_enabled
                .store(self.config.clipboard_enabled, Ordering::Relaxed);
            changed = true;
        }
        if clear_history {
            self.clipboard.clear();
            self.clipboard.cleanup_images();
            let _ = self.clipboard.save();
            self.settings_message = Some(SettingsMessage {
                text: "Clipboard history cleared".into(),
                error: false,
            });
        }
        if changed {
            self.mark_config_dirty();
        }

        let mut add_snippet = false;
        let mut remove_snippet: Option<usize> = None;
        let mut snippets_changed = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Snippets");
            settings_hint(
                ui,
                theme,
                "Search snippets with your snippet keyword and press Enter to copy. Global auto-expansion is not implemented yet.",
            );
            ui.add_space(6.0);
            for (index, snippet) in self.config.snippets.iter_mut().enumerate() {
                Frame::NONE
                    .fill(theme.surface_alt)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(10))
                    .outer_margin(Margin::symmetric(0, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            ui.add_sized(
                                [180.0, CONTROL_HEIGHT],
                                TextEdit::singleline(&mut snippet.name)
                                    .id(Id::new(("snippet_name", index)))
                                    .margin(Margin::symmetric(10, 4))
                                    .vertical_align(Align::Center)
                                    .hint_text(tr("Name")),
                            );
                            ui.add_sized(
                                [130.0, CONTROL_HEIGHT],
                                TextEdit::singleline(&mut snippet.keyword)
                                    .id(Id::new(("snippet_keyword", index)))
                                    .margin(Margin::symmetric(10, 4))
                                    .vertical_align(Align::Center)
                                    .hint_text(tr("Keyword")),
                            );
                            if ui
                                .add(
                                    Button::new(tr("Remove"))
                                        .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                                )
                                .clicked()
                            {
                                remove_snippet = Some(index);
                            }
                        });
                        snippets_changed |= ui
                            .add(
                                TextEdit::multiline(&mut snippet.content)
                                    .id(Id::new(("snippet_content", index)))
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY)
                                    .hint_text(tr("Content to copy")),
                            )
                            .changed();
                    });
            }
            if ui
                .add(Button::new(tr("Add snippet")).min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
                .clicked()
            {
                add_snippet = true;
            }
        });
        if let Some(index) = remove_snippet {
            if index < self.config.snippets.len() {
                self.config.snippets.remove(index);
                snippets_changed = true;
            }
        }
        if add_snippet {
            self.config.snippets.push(crate::config::Snippet {
                name: tr("New snippet").into(),
                keyword: String::new(),
                content: String::new(),
            });
            snippets_changed = true;
        }
        if snippets_changed {
            self.mark_config_dirty();
        }
    }

    fn settings_extensions(&mut self, ui: &mut Ui, _ctx: &Context, theme: &Theme) {
        let presets_snapshot = presets::builtin_presets();
        let installed_ids: Vec<String> = self
            .extensions
            .extensions
            .iter()
            .map(|extension| extension.id.clone())
            .collect();
        let app_names: Vec<String> = self.apps.iter().map(|app| app.name_lower.clone()).collect();
        let mut install_preset: Option<String> = None;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Presets");
            settings_hint(
                ui,
                theme,
                "One-click AI website shortcuts and local agent launchers. Installed presets become regular extensions that can be removed or edited.",
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                for preset in presets_snapshot {
                    let installed = installed_ids
                        .iter()
                        .any(|id| id.eq_ignore_ascii_case(preset.id));
                    let app_missing = preset.app_name().is_some_and(|name| {
                        !app_names
                            .iter()
                            .any(|app| app.eq_ignore_ascii_case(&name.to_lowercase()))
                    });
                    let label = if installed {
                        format!("{} ✓", preset.name)
                    } else {
                        tr("Add {}").replacen("{}", preset.name, 1)
                    };
                    let response = ui
                        .add_enabled(
                            !installed && !app_missing,
                            Button::new(label).min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                        )
                        .on_hover_text(if app_missing {
                            tr("{} was not detected among installed applications").replacen(
                                "{}",
                                preset.name,
                                1,
                            )
                        } else if installed {
                            tr("{} is already installed").replacen("{}", preset.name, 1)
                        } else {
                            preset.description.to_string()
                        });
                    if response.clicked() {
                        install_preset = Some(preset.id.to_string());
                    }
                }
            });
        });
        if let Some(preset_id) = install_preset {
            self.install_preset_extension(&preset_id);
        }

        let mut copy_prompt = false;
        let mut install_json = false;
        let mut clear_json = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Create with AI");
            settings_hint(
                ui,
                theme,
                "Copy the format prompt into any AI chat, then paste the returned extension.json here. Kestrel validates the manifest locally and installs it disabled so you can review permissions before enabling it.",
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if ui
                    .add(Button::new(tr("Copy AI prompt")).min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
                    .clicked()
                {
                    copy_prompt = true;
                }
                if ui
                    .add(Button::new(tr("Clear")).min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
                    .clicked()
                {
                    clear_json = true;
                }
            });
            ui.add_space(6.0);
            ScrollArea::vertical()
                .id_salt("extension_json_input")
                .max_height(180.0)
                .show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(&mut self.extension_json_input)
                            .id(Id::new("extension_json_input"))
                            .font(egui::FontId::monospace(12.0))
                            .desired_rows(8)
                            .desired_width(f32::INFINITY)
                            .margin(Margin::symmetric(10, 8))
                            .hint_text(tr("Paste extension.json here")),
                    );
                });
            ui.add_space(8.0);
            if ui
                .add(
                    Button::new(RichText::new(tr("Validate & install")).color(theme.on_accent))
                        .fill(theme.accent)
                        .stroke(Stroke::new(1.0_f32, theme.accent_border))
                        .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                )
                .clicked()
            {
                install_json = true;
            }
        });
        if copy_prompt {
            self.copy_extension_ai_prompt();
        }
        if clear_json {
            self.extension_json_input.clear();
        }
        if install_json {
            self.install_extension_from_json();
        }

        if !self.extensions.errors.is_empty() {
            let errors = self.extensions.errors.clone();
            settings_card(ui, theme, |ui| {
                settings_heading(ui, theme, "Loader messages");
                for error in errors.iter().take(6) {
                    ui.label(
                        RichText::new(error)
                            .font(egui::FontId::proportional(12.0))
                            .color(theme.danger),
                    );
                }
                if errors.len() > 6 {
                    settings_hint(
                        ui,
                        theme,
                        &tr("…and {} more").replacen("{}", &(errors.len() - 6).to_string(), 1),
                    );
                }
            });
        }

        let snapshot = self.extensions.extensions.clone();
        let confirm_id = self.confirm_remove.clone();
        let mut toggle: Option<(String, bool)> = None;
        let mut reveal: Option<PathBuf> = None;
        let mut remove: Option<String> = None;
        let mut next_confirm: Option<String> = confirm_id.clone();
        if snapshot.is_empty() {
            settings_card(ui, theme, |ui| {
                settings_heading(ui, theme, "No extensions installed yet");
                settings_hint(
                    ui,
                    theme,
                    &tr("Add a preset above, or paste an extension.json generated by AI. Extensions live in {}")
                        .replacen("{}", &paths::extensions_dir().display().to_string(), 1),
                );
            });
        }
        for extension in &snapshot {
            let enabled = self.extensions.is_enabled(&extension.id);
            let mut enabled_local = enabled;
            let confirming = confirm_id.as_deref() == Some(extension.id.as_str());
            let extension_id = extension.id.clone();
            let extension_dir = extension.dir.clone();
            let command_lines: Vec<String> = extension
                .commands
                .iter()
                .map(|command| {
                    let keywords = extension.command_keywords(command);
                    let keyword_text = if keywords.is_empty() {
                        tr("no keyword").to_string()
                    } else {
                        keywords.join(" / ")
                    };
                    let kind = if let Some(handler) = &command.handler {
                        tr("JavaScript: {}").replacen("{}", handler, 1)
                    } else {
                        let labels: Vec<&str> = command
                            .actions
                            .iter()
                            .map(|action| action.kind_label())
                            .collect();
                        if labels.is_empty() {
                            tr("no actions").to_string()
                        } else {
                            labels.join(" → ")
                        }
                    };
                    format!("{}  ·  {}  ·  {}", command.name, keyword_text, kind)
                })
                .collect();
            let permission_text = if extension.permissions.is_empty() {
                tr("none").to_string()
            } else {
                extension.permissions.join(", ")
            };
            let warnings = extension.warnings.clone();
            Frame::NONE
                .fill(theme.surface)
                .stroke(Stroke::new(1.0_f32, theme.border))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(16))
                .outer_margin(Margin::symmetric(0, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&extension.name)
                                .font(theme::bold(15.0))
                                .color(theme.text),
                        );
                        ui.label(
                            RichText::new(format!("v{}", extension.version))
                                .font(egui::FontId::proportional(11.0))
                                .color(theme.faint),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.checkbox(&mut enabled_local, tr("Enabled")).changed() {
                                toggle = Some((extension_id.clone(), enabled_local));
                            }
                        });
                    });
                    settings_hint(
                        ui,
                        theme,
                        &format!("id: {}  ·  {}", extension.id, extension.dir.display()),
                    );
                    if !extension.description.trim().is_empty() {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(&extension.description)
                                .font(egui::FontId::proportional(12.5))
                                .color(theme.muted),
                        );
                    }
                    if !command_lines.is_empty() {
                        ui.add_space(6.0);
                        for line in &command_lines {
                            ui.label(
                                RichText::new(line)
                                    .font(egui::FontId::monospace(11.5))
                                    .color(theme.text),
                            );
                        }
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(tr("Permissions: {}").replacen("{}", &permission_text, 1))
                            .font(egui::FontId::proportional(11.5))
                            .color(theme.muted),
                    );
                    if !warnings.is_empty() {
                        ui.add_space(4.0);
                        for warning in warnings.iter().take(4) {
                            ui.label(
                                RichText::new(tr("note: {}").replacen(
                                    "{}",
                                    &truncate_chars(warning, 160),
                                    1,
                                ))
                                .font(egui::FontId::proportional(11.0))
                                .color(theme.warning),
                            );
                        }
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        if ui.small_button(tr("Open folder")).clicked() {
                            reveal = Some(extension_dir.clone());
                        }
                        if confirming {
                            if ui
                                .add(
                                    Button::new(tr("Confirm removal"))
                                        .fill(Color32::from_rgba_unmultiplied(0xD9, 0x4A, 0x4A, 30))
                                        .stroke(Stroke::new(1.0_f32, theme.danger)),
                                )
                                .clicked()
                            {
                                remove = Some(extension_id.clone());
                                next_confirm = None;
                            }
                            if ui.small_button(tr("Cancel")).clicked() {
                                next_confirm = None;
                            }
                        } else if ui.small_button(tr("Remove")).clicked() {
                            next_confirm = Some(extension_id.clone());
                        }
                    });
                });
        }
        self.confirm_remove = next_confirm;
        if let Some((id, enabled)) = toggle {
            let _ = self.extensions.set_enabled(&id, enabled);
            self.settings_message = Some(SettingsMessage {
                text: tr("Extension {id} {}").replacen("{id}", &id, 1).replacen(
                    "{}",
                    if enabled {
                        tr("enabled")
                    } else {
                        tr("disabled")
                    },
                    1,
                ),
                error: false,
            });
        }
        if let Some(path) = reveal {
            if let Err(error) = open::open_path(&path) {
                self.settings_message = Some(SettingsMessage {
                    text: error,
                    error: true,
                });
            }
        }
        if let Some(id) = remove {
            match self.extensions.remove(&id) {
                Ok(()) => {
                    self.icon_cache.clear();
                    self.icon_failed.clear();
                    self.settings_message = Some(SettingsMessage {
                        text: tr("Removed extension {}").replacen("{}", &id, 1),
                        error: false,
                    });
                }
                Err(error) => {
                    self.settings_message = Some(SettingsMessage {
                        text: error,
                        error: true,
                    });
                }
            }
        }

        let logs = self.extension_logs.clone();
        let mut clear_logs = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Activity log");
            settings_hint(
                ui,
                theme,
                "Recent extension actions, script output and errors. Long lines are truncated.",
            );
            ui.add_space(4.0);
            if logs.is_empty() {
                settings_hint(ui, theme, "No extension activity yet.");
            } else {
                ScrollArea::vertical()
                    .id_salt("extension_logs")
                    .max_height(180.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for line in logs.iter().rev().take(24) {
                            ui.label(
                                RichText::new(truncate_chars(line, 220))
                                    .font(egui::FontId::monospace(11.0))
                                    .color(theme.muted),
                            );
                        }
                    });
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if ui
                    .add(Button::new(tr("Clear log")).min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
                    .clicked()
                {
                    clear_logs = true;
                }
                if ui
                    .add(
                        Button::new(tr("Open extensions folder"))
                            .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    if let Err(error) = open::open_path(&paths::extensions_dir()) {
                        self.settings_message = Some(SettingsMessage {
                            text: error,
                            error: true,
                        });
                    }
                }
            });
        });
        if clear_logs {
            self.extension_logs.clear();
        }
    }

    fn settings_about(&mut self, ui: &mut Ui, _ctx: &Context, theme: &Theme) {
        settings_card(ui, theme, |ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(64.0, 64.0), Sense::hover());
            icons::paint_brand_mark(
                ui.painter(),
                Rect::from_min_size(rect.min, Vec2::splat(54.0)),
                theme,
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Kestrel")
                    .font(theme::bold(24.0))
                    .color(theme.text),
            );
            ui.label(
                RichText::new(format!("{} {}", tr("Version"), env!("CARGO_PKG_VERSION")))
                    .font(egui::FontId::proportional(12.0))
                    .color(theme.muted),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(tr("A fast, local-first launcher for Linux, Windows and macOS. Search applications and files, calculate inline, keep clipboard history, and extend everything with extensions."))
                    .font(egui::FontId::proportional(13.0))
                    .color(theme.text),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(tr("Built with Rust, egui/eframe (OpenGL), global-hotkey, arboard, and an embedded JavaScript extension runtime. No telemetry, no account, no network calls except the web searches you explicitly trigger."))
                    .font(egui::FontId::proportional(12.0))
                    .color(theme.muted),
            );
        });
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Shortcuts");
            let main_hotkey = display_shortcut(&self.config.hotkey);
            let rows: Vec<(String, &'static str)> = if cfg!(target_os = "macos") {
                vec![
                    (
                        main_hotkey,
                        "Toggle the launcher (show, raise, or hide; configurable)",
                    ),
                    ("↵".into(), "Open the selected result"),
                    ("⌥↵".into(), "Reveal the selected file"),
                    ("⌘↵ / ⌘C".into(), "Copy the selected result"),
                    ("⌘K".into(), "Open the actions menu"),
                    ("⌘P".into(), "Toggle the quick preview"),
                    (
                        "Tab".into(),
                        "Accept inline completion (press again to cycle)",
                    ),
                    ("⌘,".into(), "Open settings"),
                    ("Esc".into(), "Minimize the launcher and keep its Dock icon"),
                    ("⌘Q".into(), "Quit Kestrel"),
                ]
            } else {
                vec![
                    (
                        main_hotkey,
                        "Toggle the launcher (show, raise, or hide; configurable)",
                    ),
                    ("Enter".into(), "Open the selected result"),
                    ("Alt+Enter".into(), "Reveal the selected file"),
                    ("Ctrl+Enter / Ctrl+C".into(), "Copy the selected result"),
                    ("Ctrl+K".into(), "Open the actions menu"),
                    ("Ctrl+P".into(), "Toggle the quick preview"),
                    (
                        "Tab".into(),
                        "Accept inline completion (press again to cycle)",
                    ),
                    ("Ctrl+,".into(), "Open settings"),
                    (
                        "Esc".into(),
                        "Minimize the launcher and keep its taskbar icon",
                    ),
                    ("Ctrl+Q".into(), "Quit Kestrel"),
                ]
            };
            for (keys, action) in rows {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(keys)
                            .font(theme::bold(11.5))
                            .color(theme.accent_bright),
                    );
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new(tr(action))
                            .font(egui::FontId::proportional(12.0))
                            .color(theme.muted),
                    );
                });
            }
            ui.add_space(4.0);
            settings_hint(
                ui,
                theme,
                "Type `>` to open a terminal (or `> command` to run a command there), `open`/`find` or `f` for files, `fm` for media files, `a` for applications, `settings`, or any extension command keyword. Default aliases such as `g`, `ds` and `docs` open searches, AI sites or folders; edit them on the Aliases page.",
            );
        });
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Independence and attribution");
            ui.label(
                RichText::new(tr("Kestrel is an independent, clean-room implementation. It is not affiliated with, endorsed by, or derived from the source code or visual assets of other launcher applications. Installed extensions remain the work of their respective authors."))
                    .font(egui::FontId::proportional(12.0))
                    .color(theme.muted),
            );
        });
    }

    // -----------------------------------------------------------------------
    // Frame lifecycle
    // -----------------------------------------------------------------------

    fn post_frame(&mut self, ctx: &Context) {
        let now = Instant::now();
        if self.hide_taskbar && !self.hidden && !self.taskbar_style_applied {
            if self.taskbar_refresh_frames > 0 {
                // Winit applies viewport commands (and may rewrite the window
                // style) after this frame; wait a frame before re-applying.
                self.taskbar_refresh_frames -= 1;
                ctx.request_repaint_after(Duration::from_millis(30));
            } else {
                self.taskbar_style_applied = crate::platform::tray::set_taskbar_tab_visible(false);
                if !self.taskbar_style_applied {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
            }
        }
        if self.config_dirty {
            let age = now.duration_since(self.config_dirty_since);
            if age >= Duration::from_millis(350) {
                let _ = self.save_config_now();
            } else {
                ctx.request_repaint_after(Duration::from_millis(350) - age);
            }
        }
        if let Some(auto_hide_at) = self.auto_hide_at {
            if now >= auto_hide_at {
                self.auto_hide_at = None;
                if !self.in_settings {
                    self.hide_window(ctx);
                    return;
                }
            } else {
                ctx.request_repaint_after(auto_hide_at - now);
            }
        }
        if let Some(toast) = &self.toast {
            let lifetime = toast.kind.lifetime();
            let age = now.duration_since(toast.created);
            if age >= lifetime {
                self.toast = None;
            } else {
                ctx.request_repaint_after(lifetime - age);
            }
        }
        if self.pending_action.is_some() || self.file_indexing {
            ctx.request_repaint_after(Duration::from_millis(70));
        }
        if !self.in_settings
            && self.config.hide_on_blur
            && self.last_show_at.elapsed() > Duration::from_millis(450)
            && ctx.input(|input| input.viewport().focused) == Some(false)
        {
            self.hide_window(ctx);
        }
    }
}

impl eframe::App for KestrelApp {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        crate::i18n::set_language(crate::i18n::Language::from_config(&self.config.language));
        let quit = self.wake.take_quit();
        if quit {
            self.save_all();
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if !self.window_icon_applied {
            // Set it again after window creation. Some eframe/winit combinations
            // do not retain the builder icon on X11; the explicit viewport
            // command guarantees a taskbar icon is present.
            ctx.send_viewport_cmd(ViewportCommand::Icon(Some(Arc::new(icons::app_icon()))));
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
                egui::viewport::WindowLevel::AlwaysOnTop,
            ));
            self.window_icon_applied = true;
        }
        // Detect the actual backend used by winit: an XWayland session can run
        // the X11 backend even though the desktop session is Wayland, in which
        // case X11 positioning/hiding works normally.
        #[cfg(all(unix, not(target_os = "macos")))]
        if let Ok(handle) = frame.window_handle() {
            match handle.as_raw() {
                RawWindowHandle::Wayland(surface) => {
                    self.wayland = true;
                    self.wayland_surface_ptr = Some(surface.surface.as_ptr() as usize);
                    if let Ok(display_handle) = frame.display_handle() {
                        if let RawDisplayHandle::Wayland(display) = display_handle.as_raw() {
                            self.wayland_display_ptr = Some(display.display.as_ptr() as usize);
                        }
                    }
                }
                RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => {
                    self.wayland = false;
                    self.wayland_display_ptr = None;
                    self.wayland_surface_ptr = None;
                }
                _ => {}
            }
        }
        // Apply a queued Wayland activation only after the frame that changed
        // the window size/visibility has been processed by winit.
        if let Some((_, ready_at)) = self.pending_activation.as_ref() {
            let now = Instant::now();
            if now >= *ready_at {
                if let Some((token, _)) = self.pending_activation.take() {
                    self.apply_activation_token(ctx, frame, &token);
                }
            } else if let Some(remaining) = ready_at.checked_duration_since(now) {
                ctx.request_repaint_after(remaining);
            }
        }
        let show_requested = self.wake.take_show();
        let mut toggle_requested = self.wake.take_toggle();
        let tray_toggle_requested = self.wake.take_tray_toggle();
        let settings_requested = self.wake.take_settings();
        let mut pending_show_ready = false;
        if let Some(deadline) = self.pending_hotkey_show.take() {
            let now = Instant::now();
            let still_down = hotkey_keys_pressed(&self.config.hotkey);
            if still_down && now < deadline {
                self.pending_hotkey_show = Some(deadline);
                toggle_requested = false;
                ctx.request_repaint_after(Duration::from_millis(12));
            } else {
                toggle_requested = true;
                pending_show_ready = true;
            }
        }
        if !pending_show_ready
            && toggle_requested
            && self.hidden
            && !self.wayland
            && hotkey_keys_pressed(&self.config.hotkey)
        {
            // The compositor can swallow the shortcut key release while this
            // window gains focus, leaving XWayland with a stuck key that
            // repeats into the search box/IME. Show after the held keys are
            // released (bounded), so the release arrives before focus moves.
            self.pending_hotkey_show = Some(Instant::now() + Duration::from_millis(600));
            toggle_requested = false;
            ctx.request_repaint_after(Duration::from_millis(12));
        }
        let activation_token = if toggle_requested || tray_toggle_requested {
            self.wake.take_toggle_token()
        } else {
            None
        };
        let settings_token = if settings_requested {
            self.wake.take_settings_token()
        } else {
            None
        };
        if show_requested || toggle_requested || tray_toggle_requested {
            let (focused, minimized) = ctx.input(|input| {
                let viewport = input.viewport();
                (viewport.focused, viewport.minimized)
            });
            let hide_for_toggle = if show_requested {
                false
            } else if tray_toggle_requested {
                tray_toggle_should_hide(self.hidden, minimized)
            } else {
                toggle_requested && toggle_should_hide(self.hidden, focused, minimized)
            };
            if hide_for_toggle {
                if self.wayland && activation_token.is_some() {
                    // Reuse the host token for the next show instead of
                    // requesting a new one from the compositor.
                    self.wayland_fallback_token = activation_token.clone();
                }
                self.hide_window(ctx);
            } else if self.hidden {
                self.show_window(ctx);
            } else {
                self.raise_window(ctx);
            }
            if !hide_for_toggle {
                // The global shortcut's own key can still be held/repeating
                // when the launcher receives focus (for example Alt+Space or
                // Ctrl+K), causing that key/text to be inserted into the
                // search box. Suppress just that key until release, the user
                // starts typing another character, or a short timeout.
                if show_requested || toggle_requested {
                    self.begin_hotkey_guard();
                }
                let mut token = activation_token;
                if self.wayland && token.is_none() {
                    token = self.wayland_fallback_token.take();
                }
                self.schedule_activation(ctx, token);
            }
        }
        if settings_requested {
            if self.hidden {
                self.show_window(ctx);
            }
            if self.in_settings {
                self.raise_window(ctx);
            } else {
                self.open_settings(ctx, SettingsTab::General);
            }
            let mut token = settings_token;
            if self.wayland && token.is_none() {
                token = self.wayland_fallback_token.take();
            }
            self.schedule_activation(ctx, token);
        }
        self.poll_hotkey_status(ctx);
        self.poll_app_scan_events(ctx);
        if self.hidden {
            let (focused, minimized) = ctx.input(|input| {
                let viewport = input.viewport();
                (viewport.focused, viewport.minimized)
            });
            if focused == Some(false) || minimized == Some(true) {
                self.hidden_focus_lost = true;
            }
            // The key/pointer release that follows the hide gesture arrives in
            // the next frame; never treat it as a request to show the window.
            // Typing while hidden must not reopen the launcher: only explicit
            // wake requests (tray, hotkey, IPC) or the user refocusing the
            // window from the taskbar bring it back.
            let recently_hidden = self.hidden_at.elapsed() < Duration::from_millis(250);
            if minimized != Some(true)
                && !recently_hidden
                && focused == Some(true)
                && self.hidden_focus_lost
            {
                // The user restored the window via the taskbar/dock or the
                // window manager. Treat it as a fresh launcher invocation.
                self.show_window(ctx);
            } else {
                // Keep draining background events while hidden so their
                // channels cannot accumulate for hours in the background.
                self.poll_file_events(ctx);
                self.poll_clipboard_events(ctx);
                return;
            }
        }
        if self.wake.take_reload() {
            self.reload_all(ctx);
            self.show_toast(
                ToastKind::Success,
                "Reloaded configuration and extensions; refreshing apps…",
            );
        }
        if !self.positioned {
            self.position_window(ctx, self.in_settings);
            if !self.positioned {
                ctx.request_repaint();
            }
        }
        self.sync_launcher_size(ctx);
        self.poll_file_events(ctx);
        if let Some(due) = self.file_cache_save_at {
            let now = Instant::now();
            if now >= due {
                self.file_cache_save_at = None;
                if self.file_cache_dirty {
                    self.file_cache_dirty = false;
                    let index = self.files.clone();
                    std::thread::spawn(move || {
                        let _ = index.save_cache();
                    });
                }
            } else {
                ctx.request_repaint_after(due.saturating_duration_since(now));
            }
        }
        self.poll_file_search_results(ctx);
        self.poll_clipboard_events(ctx);
        self.poll_extension_events(ctx);
        if self.in_settings {
            self.handle_settings_keys(ctx);
        } else {
            self.handle_launcher_keys(ctx);
        }
        if self.hidden {
            self.pending_placement = None;
            return;
        }
        if let Some((position, remaining)) = self.pending_placement {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(position));
            if remaining > 1 {
                self.pending_placement = Some((position, remaining - 1));
                ctx.request_repaint_after(Duration::from_millis(24));
            } else {
                self.pending_placement = None;
            }
        }
        if self.startup_focus_requests > 0 {
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            #[cfg(all(unix, not(target_os = "macos")))]
            if !self.wayland {
                x11_raise_and_focus(frame);
            }
            self.startup_focus_requests -= 1;
            if self.startup_focus_requests > 0 {
                ctx.request_repaint_after(Duration::from_millis(60));
            }
        }
        let theme = Theme::from_config(&self.config);
        theme.apply(ctx);
        if self.in_settings {
            self.ui_settings(ctx, &theme);
        } else {
            self.prepare_preview(ctx);
            self.ui_launcher(ctx, &theme);
            if self.action_palette.is_some() {
                self.ui_action_palette(ctx, &theme);
            }
            if self.search_ime_disabled {
                // eframe/egui-winit enables the system IME whenever a mutable
                // TextEdit reports an IME output. Clear it at the end of the
                // launcher frame so search keystrokes are delivered directly
                // (settings text fields keep their IME).
                ctx.output_mut(|output| output.ime = None);
            }
        }
        self.update_window_drag(ctx);
        self.post_frame(ctx);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_all();
        #[cfg(windows)]
        crate::platform::tray::shutdown();
    }
}

// ---------------------------------------------------------------------------
// Small UI helpers
// ---------------------------------------------------------------------------

/// Turn a non-interactive background area into a window-drag handle. Widgets
/// added afterwards (search field, buttons, tabs, rows) win the hit test, so
/// dragging only starts from empty chrome.
fn install_drag_region(ctx: &Context, ui: &Ui, id: &str) -> bool {
    let response = ui.interact(ui.max_rect(), Id::new(id), Sense::click_and_drag());
    let started = response.drag_started();
    if started {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    started
}

#[cfg(all(unix, not(target_os = "macos")))]
fn x11_raise_and_focus(frame: &eframe::Frame) {
    use raw_window_handle::HasWindowHandle;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        ClientMessageEvent, ConfigureWindowAux, ConnectionExt, EventMask, StackMode,
    };
    let Ok(handle) = frame.window_handle() else {
        return;
    };
    let window = match handle.as_raw() {
        RawWindowHandle::Xlib(window) => window.window as u32,
        RawWindowHandle::Xcb(window) => window.window.get(),
        _ => return,
    };
    let Ok((connection, screen_num)) = x11rb::connect(None) else {
        return;
    };
    let root = connection.setup().roots[screen_num].root;
    let Ok(active_atom) = connection.intern_atom(false, b"_NET_ACTIVE_WINDOW") else {
        return;
    };
    let Ok(active_atom) = active_atom.reply().map(|reply| reply.atom) else {
        return;
    };
    // Source indication 2 means direct user action, so the window manager
    // honors focus instead of applying focus-stealing prevention. This matters
    // when a global shortcut shows the window while another Wayland client is
    // focused.
    let message = ClientMessageEvent::new(32, window, active_atom, [2, 0, 0, 0, 0]);
    let _ = connection.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        message,
    );
    let _ = connection.configure_window(
        window,
        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
    );
    let _ = connection.set_input_focus(
        x11rb::protocol::xproto::InputFocus::POINTER_ROOT,
        window,
        x11rb::CURRENT_TIME,
    );
    let _ = connection.flush();
}

/// Return the logical origin and size of the X11 RandR monitor containing the
/// given physical point, falling back to the primary monitor. Wayland does not
/// expose global window coordinates.
#[cfg(all(unix, not(target_os = "macos")))]
fn x11_monitor_bounds_at(x: f64, y: f64, ppp: f32) -> Option<(Pos2, Vec2)> {
    use x11rb::connection::Connection;
    use x11rb::protocol::randr::ConnectionExt as _;
    let (connection, screen_num) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen_num)?.root;
    let reply = connection
        .randr_get_monitors(root, true)
        .ok()?
        .reply()
        .ok()?;
    let ppp = ppp.max(0.1) as f64;
    let logical = |monitor: &x11rb::protocol::randr::MonitorInfo| {
        (
            Pos2::new(
                (monitor.x as f64 / ppp) as f32,
                (monitor.y as f64 / ppp) as f32,
            ),
            Vec2::new(
                (monitor.width as f64 / ppp) as f32,
                (monitor.height as f64 / ppp) as f32,
            ),
        )
    };
    let mut primary = None;
    let mut first = None;
    for monitor in &reply.monitors {
        let left = monitor.x as f64;
        let top = monitor.y as f64;
        let right = left + monitor.width as f64;
        let bottom = top + monitor.height as f64;
        if x >= left && x < right && y >= top && y < bottom {
            return Some(logical(monitor));
        }
        if monitor.primary {
            primary.get_or_insert_with(|| logical(monitor));
        }
        first.get_or_insert_with(|| logical(monitor));
    }
    primary.or(first)
}

fn ui_preview_placeholder(ui: &mut Ui, theme: &Theme, height: f32) {
    Frame::NONE
        .fill(theme.surface_alt)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(PREVIEW_WIDTH);
            ui.set_min_height((height - 24.0).max(120.0));
            ui.set_max_height(height);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(tr("PREVIEW"))
                        .font(theme::bold(10.0))
                        .color(theme.faint),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(tr(
                        "Select a file, folder, image or clipboard item to preview it here.",
                    ))
                    .font(egui::FontId::proportional(11.5))
                    .color(theme.muted),
                );
            });
        });
}

fn ui_preview_panel(
    ui: &mut Ui,
    theme: &Theme,
    height: f32,
    data: &PreviewData,
    texture: Option<egui::TextureId>,
) {
    Frame::NONE
        .fill(theme.surface_alt)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(PREVIEW_WIDTH);
            ui.set_min_height((height - 24.0).max(120.0));
            ui.set_max_height(height);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(tr("PREVIEW"))
                        .font(theme::bold(10.0))
                        .color(theme.faint),
                );
                ui.label(
                    RichText::new(truncate_chars(&data.title, 36))
                        .font(theme::bold(13.5))
                        .color(theme.text),
                );
                ui.label(
                    RichText::new(truncate_chars(&data.meta, 52))
                        .font(egui::FontId::proportional(10.5))
                        .color(theme.muted),
                );
                ui.add_space(4.0);
                ui.separator();
                ScrollArea::vertical()
                    .id_salt("kestrel_preview_scroll")
                    .auto_shrink([false, false])
                    .max_height((height - 92.0).max(80.0))
                    .show(ui, |ui| match &data.kind {
                        PreviewKind::Text { content, truncated } => {
                            if content.trim().is_empty() {
                                ui.label(
                                    RichText::new(tr("(empty file)"))
                                        .font(egui::FontId::proportional(11.5))
                                        .color(theme.muted),
                                );
                            } else {
                                ui.add(egui::Label::new(
                                    RichText::new(content.as_str())
                                        .font(egui::FontId::monospace(11.0))
                                        .color(theme.text),
                                ));
                            }
                            if *truncated {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(tr("… preview truncated"))
                                        .font(egui::FontId::proportional(10.5))
                                        .color(theme.faint),
                                );
                            }
                        }
                        PreviewKind::Image {
                            width,
                            height: image_height,
                        } => {
                            if let Some(texture) = texture {
                                let max_w = PREVIEW_WIDTH - 24.0;
                                let max_h = (height - 130.0).max(80.0);
                                let scale = (max_w / *width as f32)
                                    .min(max_h / *image_height as f32)
                                    .min(1.0);
                                let size = Vec2::new(
                                    (*width as f32 * scale).max(1.0),
                                    (*image_height as f32 * scale).max(1.0),
                                );
                                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                                ui.painter().image(
                                    texture,
                                    rect,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else {
                                ui.label(
                                    RichText::new(tr("Could not decode this image"))
                                        .font(egui::FontId::proportional(11.5))
                                        .color(theme.muted),
                                );
                            }
                        }
                        PreviewKind::Directory { entries, total } => {
                            if entries.is_empty() {
                                ui.label(
                                    RichText::new(tr("(empty folder)"))
                                        .font(egui::FontId::proportional(11.5))
                                        .color(theme.muted),
                                );
                            }
                            for entry in entries {
                                ui.label(
                                    RichText::new(entry.as_str())
                                        .font(egui::FontId::monospace(11.0))
                                        .color(theme.text),
                                );
                            }
                            if *total > entries.len() {
                                ui.label(
                                    RichText::new(format!(
                                        "… and {} more",
                                        total.saturating_sub(entries.len())
                                    ))
                                    .font(egui::FontId::proportional(10.5))
                                    .color(theme.faint),
                                );
                            }
                        }
                        PreviewKind::Binary => {
                            ui.label(
                                RichText::new(tr(
                                    "No text preview is available for this file type.",
                                ))
                                .font(egui::FontId::proportional(11.5))
                                .color(theme.muted),
                            );
                        }
                    });
            });
        });
}

/// Empty queries collapse to the small search-only window, unless pinned
/// favorites should be visible underneath the search field.
fn use_compact_window(query: &str, has_favorites: bool) -> bool {
    query.trim().is_empty() && !has_favorites
}

/// Whether the main window should be created without a taskbar button so the
/// tray icon is the only persistent launcher affordance.
pub fn hide_to_tray_enabled(config_flag: bool, tray_platform: bool, wayland_session: bool) -> bool {
    // Wayland activation tokens restore the existing surface reliably when it is
    // minimized through the compositor; keep the taskbar path on Wayland for now.
    config_flag && tray_platform && !wayland_session
}

fn can_preview_item(item: &LauncherItem) -> bool {
    item.path.is_some()
        && matches!(
            item.kind,
            ItemKind::File | ItemKind::Folder | ItemKind::Clipboard
        )
}

fn shortcut_from_item(item: &LauncherItem) -> Option<ShortcutAction> {
    match &item.action {
        Action::OpenPath(path) => Some(ShortcutAction::Path {
            path: path.display().to_string(),
        }),
        Action::OpenUrl(url) => Some(ShortcutAction::Url { url: url.clone() }),
        Action::CopyText(text) => Some(ShortcutAction::Copy { text: text.clone() }),
        Action::RunShell(command) => Some(ShortcutAction::Shell {
            command: command.clone(),
        }),
        Action::Launch(spec) => Some(ShortcutAction::Launch {
            program: spec.program.clone(),
            args: spec.args.clone(),
            cwd: spec.cwd.as_ref().map(|cwd| cwd.display().to_string()),
        }),
        Action::ExtensionCommand {
            extension_id,
            command_id,
            args,
            keyword,
        } => Some(ShortcutAction::Extension {
            extension_id: extension_id.clone(),
            command_id: command_id.clone(),
            args: args.clone(),
            keyword: keyword.clone(),
        }),
        _ => None,
    }
}

fn key_token(key: egui::Key) -> Option<&'static str> {
    use egui::Key;
    Some(match key {
        Key::A => "A",
        Key::B => "B",
        Key::C => "C",
        Key::D => "D",
        Key::E => "E",
        Key::F => "F",
        Key::G => "G",
        Key::H => "H",
        Key::I => "I",
        Key::J => "J",
        Key::K => "K",
        Key::L => "L",
        Key::M => "M",
        Key::N => "N",
        Key::O => "O",
        Key::P => "P",
        Key::Q => "Q",
        Key::R => "R",
        Key::S => "S",
        Key::T => "T",
        Key::U => "U",
        Key::V => "V",
        Key::W => "W",
        Key::X => "X",
        Key::Y => "Y",
        Key::Z => "Z",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",
        Key::F1 => "F1",
        Key::F2 => "F2",
        Key::F3 => "F3",
        Key::F4 => "F4",
        Key::F5 => "F5",
        Key::F6 => "F6",
        Key::F7 => "F7",
        Key::F8 => "F8",
        Key::F9 => "F9",
        Key::F10 => "F10",
        Key::F11 => "F11",
        Key::F12 => "F12",
        Key::F13 => "F13",
        Key::F14 => "F14",
        Key::F15 => "F15",
        Key::F16 => "F16",
        Key::F17 => "F17",
        Key::F18 => "F18",
        Key::F19 => "F19",
        Key::F20 => "F20",
        Key::F21 => "F21",
        Key::F22 => "F22",
        Key::F23 => "F23",
        Key::F24 => "F24",
        Key::Space => "Space",
        Key::Enter => "Enter",
        Key::Tab => "Tab",
        Key::Backspace => "Backspace",
        Key::Escape => "Escape",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::Home => "Home",
        Key::End => "End",
        Key::Insert => "Insert",
        Key::Delete => "Delete",
        Key::Comma => "Comma",
        Key::Period => "Period",
        Key::Slash => "Slash",
        Key::Backslash => "Backslash",
        Key::Semicolon => "Semicolon",
        Key::Quote => "Quote",
        Key::Backtick => "Backquote",
        Key::Minus => "Minus",
        Key::Equals => "Equal",
        Key::OpenBracket => "BracketLeft",
        Key::CloseBracket => "BracketRight",
        _ => return None,
    })
}

/// Turn a recorded egui key press into Kestrel's `Ctrl+Shift+K` spelling.
#[cfg(test)]
fn format_recorded_hotkey(key: egui::Key, modifiers: &egui::Modifiers) -> Option<String> {
    format_recorded_hotkey_with_super(key, modifiers, false)
}

fn format_recorded_hotkey_with_super(
    key: egui::Key,
    modifiers: &egui::Modifiers,
    super_pressed: bool,
) -> Option<String> {
    let name = key_token(key)?;
    let mut parts = Vec::new();
    if cfg!(target_os = "macos") {
        if modifiers.mac_cmd || modifiers.command {
            parts.push("Cmd".to_string());
        }
        if modifiers.ctrl {
            parts.push("Ctrl".to_string());
        }
    } else {
        if modifiers.ctrl || modifiers.command {
            parts.push("Ctrl".to_string());
        }
        if super_pressed {
            parts.push("Super".to_string());
        }
    }
    if modifiers.alt {
        parts.push(if cfg!(target_os = "macos") {
            "Option".to_string()
        } else {
            "Alt".to_string()
        });
    }
    if modifiers.shift {
        parts.push("Shift".to_string());
    }
    if parts.is_empty() && !name.starts_with('F') {
        return None;
    }
    parts.push(name.to_string());
    Some(parts.join("+"))
}

fn hotkey_guard_text(key: egui::Key) -> Option<String> {
    if key == egui::Key::Space {
        return Some(" ".into());
    }
    let token = key_token(key)?;
    if token.chars().count() == 1 {
        return Some(token.to_ascii_lowercase());
    }
    let text = match token {
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Semicolon" => ";",
        "Quote" => "'",
        "Backquote" => "`",
        "Backslash" => "\\",
        "Minus" => "-",
        "Equal" => "=",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        _ => return None,
    };
    Some(text.to_string())
}

fn hotkey_spec_main_key(spec: &str) -> Option<egui::Key> {
    let token = spec
        .split('+')
        .map(str::trim)
        .rfind(|token| !token.is_empty())?;
    let lower = token.to_ascii_lowercase();
    let normalized = match lower.as_str() {
        "space" | "spacebar" => "Space",
        "enter" | "return" => "Enter",
        "esc" | "escape" => "Escape",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "up" | "arrowup" => "Up",
        "down" | "arrowdown" => "Down",
        "left" | "arrowleft" => "Left",
        "right" | "arrowright" => "Right",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "home" => "Home",
        "end" => "End",
        "insert" => "Insert",
        "delete" => "Delete",
        "backtick" | "backquote" | "grave" => "Backquote",
        "comma" | "," => "Comma",
        "period" | "." => "Period",
        "slash" | "/" => "Slash",
        "semicolon" | ";" => "Semicolon",
        "quote" | "'" => "Quote",
        "bracketleft" | "[" => "BracketLeft",
        "bracketright" | "]" => "BracketRight",
        "backslash" | "\\" => "Backslash",
        "minus" | "-" => "Minus",
        "equal" | "=" => "Equal",
        _ => token,
    };
    egui::Key::ALL
        .iter()
        .copied()
        .find(|key| key_token(*key).is_some_and(|name| name.eq_ignore_ascii_case(normalized)))
}

fn hotkey_guard_from_spec(spec: &str) -> Option<HotkeyGuard> {
    let key = hotkey_spec_main_key(spec)?;
    let text = hotkey_guard_text(key);
    let now = Instant::now();
    Some(HotkeyGuard {
        key,
        text,
        until: now + Duration::from_secs(5),
        last_activity: now,
        released: false,
    })
}

fn display_shortcut(spec: &str) -> String {
    let display = hotkey::display_hotkey(spec);
    if !cfg!(target_os = "macos") {
        return display;
    }
    let mut out = String::new();
    for part in display.split('+') {
        match part {
            "Cmd" | "Super" => out.push('⌘'),
            "Option" => out.push('⌥'),
            "Ctrl" => out.push('⌃'),
            "Shift" => out.push('⇧'),
            other => out.push_str(other),
        }
    }
    out
}

fn alias_keyword_counts(aliases: &[Alias]) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for alias in aliases {
        let keyword = alias.keyword.trim().to_lowercase();
        if !keyword.is_empty() {
            *counts.entry(keyword).or_insert(0) += 1;
        }
    }
    counts
}

fn alias_reserved_keywords(config: &Config) -> Vec<String> {
    let mut reserved = vec![
        "open".to_string(),
        "find".to_string(),
        "f".to_string(),
        "fm".to_string(),
        "a".to_string(),
        "settings".to_string(),
        "preferences".to_string(),
    ];
    reserved.extend(config.clipboard_keywords());
    let snippet = config.snippet_keyword.trim().to_lowercase();
    if !snippet.is_empty() {
        reserved.push(snippet);
    }
    reserved
}

fn alias_issue(
    alias: &Alias,
    keyword_counts: &HashMap<String, usize>,
    reserved: &[String],
) -> Option<&'static str> {
    if alias.name.trim().is_empty() {
        return Some(tr("Name is required"));
    }
    let keyword = alias.keyword.trim().to_lowercase();
    if keyword.is_empty() {
        return Some(tr("Keyword is required"));
    }
    if reserved.contains(&keyword) {
        return Some(tr("This keyword is reserved by a built-in prefix"));
    }
    if keyword_counts.get(&keyword).copied().unwrap_or(0) > 1 {
        return Some(tr(
            "Duplicate keyword: only the first matching alias is used",
        ));
    }
    if alias.action.is_blank() {
        return Some(tr("Target is required"));
    }
    if let ShortcutAction::Url { url } = &alias.action {
        let url = url.trim();
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Some(tr("URL aliases must start with http:// or https://"));
        }
    }
    None
}

fn alias_preview(alias: &Alias) -> String {
    let keyword = alias.keyword.trim();
    let kind = AliasActionKind::of(&alias.action);
    let target = AliasActionKind::target_text(&alias.action);
    let sample = if target.contains("{query}") {
        format!("{keyword} example")
    } else {
        keyword.to_string()
    };
    format!(
        "{} `{}` → {} · {}",
        tr("Example"),
        sample,
        kind.label(),
        truncate_chars(target.trim(), 72)
    )
}

fn next_alias_keyword(aliases: &[Alias]) -> String {
    for index in 1..=9999 {
        let candidate = if index == 1 {
            "alias".to_string()
        } else {
            format!("alias{index}")
        };
        if !aliases
            .iter()
            .any(|alias| alias.keyword.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    "alias10000".to_string()
}

fn settings_card<R>(ui: &mut Ui, theme: &Theme, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::NONE
        .fill(theme.surface)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::symmetric(20, 18))
        .outer_margin(Margin::symmetric(0, 8))
        .shadow(theme.card_shadow)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

fn settings_heading(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.label(
        RichText::new(crate::i18n::tr(text))
            .font(theme::bold(14.5))
            .color(theme.text),
    );
}

fn settings_hint(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.label(
        RichText::new(crate::i18n::tr(text))
            .font(egui::FontId::proportional(11.5))
            .color(theme.muted),
    );
}

fn settings_row_frame<R>(ui: &mut Ui, theme: &Theme, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::NONE
        .fill(theme.surface_alt)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 11))
        .outer_margin(Margin::symmetric(0, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

fn toggle_switch(ui: &mut Ui, theme: &Theme, value: &mut bool) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(Vec2::new(44.0, 24.0), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let painter = ui.painter().clone();
    let track_fill = if *value {
        theme.accent
    } else if response.hovered() {
        theme.raised
    } else {
        theme.surface
    };
    let track_stroke = if *value {
        theme.accent_border
    } else if response.hovered() {
        theme.border_strong
    } else {
        theme.border
    };
    painter.rect_filled(rect, CornerRadius::same(12), track_fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, track_stroke),
        StrokeKind::Inside,
    );
    let knob_x = if *value {
        rect.right() - 12.0
    } else {
        rect.left() + 12.0
    };
    painter.circle_filled(
        Pos2::new(knob_x, rect.center().y),
        8.0,
        if *value { theme.on_accent } else { theme.muted },
    );
    response
}

fn settings_toggle_row(
    ui: &mut Ui,
    theme: &Theme,
    title: &str,
    description: &str,
    value: &mut bool,
) -> bool {
    let mut changed = false;
    let title = crate::i18n::tr(title);
    let description = crate::i18n::tr(description);
    settings_row_frame(ui, theme, |ui| {
        ui.horizontal(|ui| {
            let text_width = (ui.available_width() - 60.0).max(120.0);
            ui.vertical(|ui| {
                ui.set_width(text_width);
                ui.label(
                    RichText::new(title)
                        .font(theme::bold(13.0))
                        .color(theme.text),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new(description)
                        .font(egui::FontId::proportional(11.5))
                        .color(theme.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if toggle_switch(ui, theme, value).changed() {
                    changed = true;
                }
            });
        });
    });
    changed
}

fn settings_slider_row(
    ui: &mut Ui,
    theme: &Theme,
    title: &str,
    description: Option<&str>,
    add_slider: impl FnOnce(&mut Ui) -> egui::Response,
) -> bool {
    let mut changed = false;
    let title = crate::i18n::tr(title);
    settings_row_frame(ui, theme, |ui| {
        ui.label(
            RichText::new(title)
                .font(theme::bold(13.0))
                .color(theme.text),
        );
        if let Some(description) = description {
            ui.add_space(1.0);
            settings_hint(ui, theme, description);
        }
        ui.add_space(4.0);
        changed = add_slider(ui).changed();
    });
    changed
}

trait SliderValue: Copy + PartialEq {
    fn to_f32(self) -> f32;
    fn from_f32(value: f32) -> Self;
    fn text(self) -> String;
}

impl SliderValue for f32 {
    fn to_f32(self) -> f32 {
        self
    }

    fn from_f32(value: f32) -> Self {
        value
    }

    fn text(self) -> String {
        format!("{self:.2}")
    }
}

impl SliderValue for usize {
    fn to_f32(self) -> f32 {
        self as f32
    }

    fn from_f32(value: f32) -> Self {
        value.round().max(0.0) as Self
    }

    fn text(self) -> String {
        format_count(self)
    }
}

impl SliderValue for u32 {
    fn to_f32(self) -> f32 {
        self as f32
    }

    fn from_f32(value: f32) -> Self {
        value.round().max(0.0) as Self
    }

    fn text(self) -> String {
        self.to_string()
    }
}

fn styled_slider<T: SliderValue>(
    ui: &mut Ui,
    theme: &Theme,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    id_source: &str,
) -> egui::Response {
    let min = range.start().to_f32();
    let max = range.end().to_f32();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::hover());
    let mut response = ui.interact(
        rect,
        ui.make_persistent_id(("kestrel_slider", id_source)),
        Sense::click_and_drag(),
    );
    let value_width = 76.0;
    let knob_radius = 7.0;
    let rail_left = rect.left() + knob_radius;
    let rail_right = (rect.right() - value_width - 12.0 - knob_radius).max(rail_left + 20.0);
    let rail_y = rect.center().y;
    if response.is_pointer_button_down_on() {
        if let Some(pos) = response.interact_pointer_pos() {
            if pos.x <= rail_right + knob_radius + 4.0 && max > min {
                let normalized = ((pos.x - rail_left) / (rail_right - rail_left)).clamp(0.0, 1.0);
                let new_value = T::from_f32(min + normalized * (max - min));
                if new_value != *value {
                    *value = new_value;
                    response.mark_changed();
                }
            }
        }
    }
    let painter = ui.painter().clone();
    let rail = Rect::from_min_max(
        Pos2::new(rail_left, rail_y - 3.5),
        Pos2::new(rail_right, rail_y + 3.5),
    );
    painter.rect_filled(
        rail,
        CornerRadius::same(4),
        theme::mix(theme.surface_alt, theme.border_strong, 0.5),
    );
    let normalized = if max > min {
        ((value.to_f32() - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let knob_x = rail_left + (rail_right - rail_left) * normalized;
    if knob_x > rail_left {
        let filled = Rect::from_min_max(
            Pos2::new(rail_left, rail_y - 3.5),
            Pos2::new(knob_x.max(rail_left + 4.0), rail_y + 3.5),
        );
        painter.rect_filled(filled, CornerRadius::same(4), theme.accent);
    }
    let knob = Pos2::new(knob_x, rail_y);
    let active = response.hovered() || response.is_pointer_button_down_on();
    if active {
        painter.circle_filled(knob, knob_radius + 4.5, theme.accent_soft);
    }
    painter.circle_filled(knob, knob_radius, theme.surface);
    painter.circle_stroke(knob, knob_radius, Stroke::new(2.0_f32, theme.accent));
    let value_rect = Rect::from_center_size(
        Pos2::new(rect.right() - value_width * 0.5, rail_y),
        Vec2::new(value_width, 26.0),
    );
    painter.rect_filled(value_rect, CornerRadius::same(8), theme.surface);
    painter.rect_stroke(
        value_rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, theme.border),
        StrokeKind::Inside,
    );
    painter.text(
        value_rect.center(),
        Align2::CENTER_CENTER,
        value.text(),
        theme::bold(12.0),
        theme.text,
    );
    response
}

fn settings_stat(ui: &mut Ui, theme: &Theme, label: &str, value: &str) {
    let label = crate::i18n::tr(label);
    let value = crate::i18n::tr(value);
    Frame::NONE
        .fill(theme.surface_alt)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_min_size(Vec2::new(108.0, 38.0));
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(value)
                        .font(theme::bold(17.0))
                        .color(theme.text),
                );
                ui.label(
                    RichText::new(label)
                        .font(egui::FontId::proportional(11.0))
                        .color(theme.muted),
                );
            });
        });
}

fn settings_banner(ui: &mut Ui, theme: &Theme, text: &str, error: bool) {
    let text = crate::i18n::tr(text);
    let color = if error { theme.danger } else { theme.success };
    Frame::NONE
        .fill(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            22,
        ))
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 110),
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 10))
        .outer_margin(Margin::symmetric(0, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(text)
                    .font(egui::FontId::proportional(12.0))
                    .color(theme.text),
            );
        });
}

fn choice_chip(ui: &mut Ui, theme: &Theme, label: &str, selected: bool) -> egui::Response {
    let label = crate::i18n::tr(label);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(84.0, 32.0), Sense::click());
    let painter = ui.painter().clone();
    let fill = if selected {
        theme.accent_soft
    } else if response.hovered() {
        theme.hover
    } else {
        theme.surface_alt
    };
    painter.rect_filled(rect, CornerRadius::same(9), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(
            1.0_f32,
            if selected {
                theme.accent_border
            } else {
                theme.border
            },
        ),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        if selected {
            theme::bold(12.5)
        } else {
            egui::FontId::proportional(12.5)
        },
        if selected { theme.text } else { theme.muted },
    );
    response
}

fn extension_ai_prompt() -> String {
    r#"Create a Kestrel extension manifest. Return ONLY a single valid JSON object (no markdown fences, no explanation) compatible with Kestrel extension schema 1.

Top-level fields:
- schema: 1
- id: lowercase dot-separated identifier, e.g. "ai.deepseek" or "tools.pdf"
- name: display name
- version: "1.0.0"
- description: short description
- keywords: optional array of extension-level keywords (for multiple commands this opens a command menu)
- permissions: array of required permissions (only include permissions actually used)
- commands: non-empty array of commands

Command fields:
- id: unique lowercase identifier
- name: display name
- description: short description
- keywords: array of trigger keywords; can contain spaces (e.g. "pdf read")
- input: "required" | "optional" | "none"
- completions: optional array of suggested arguments (e.g. ["hello","world"]) shown as inline ghost text in the search field and completed/cycled with Tab
- actions: array of declarative actions (preferred)

Allowed actions and required permissions:
- {"type":"copy","text":"{query}"} requires "clipboard.write"
- {"type":"open_url","url":"https://example.com/","encode":true} requires "open_url"; use {query} as placeholder and set encode true
- {"type":"open_path","path":"{query}"} requires "open_path"
- {"type":"launch_app","app":"WorkBuddy AI"} requires "launch_app"; alternatively use {"type":"launch_app","program":"C:\\path\\app.exe","args":["--prompt","{query}"]}
- {"type":"notify","title":"Done","text":"{query}"} requires "notify"

Placeholders available in action strings: {query}, {arg}, {keyword}.
Empty copy actions are skipped automatically, so it is safe to place a copy action before open_url or launch_app when the query is optional.

Example (AI website shortcut):
{"schema":1,"id":"ai.deepseek","name":"DeepSeek","version":"1.0.0","description":"Open DeepSeek and copy the query","keywords":["ds","deepseek"],"permissions":["clipboard.write","open_url"],"commands":[{"id":"open","name":"DeepSeek","description":"Open DeepSeek and copy the query to the clipboard","keywords":["ds","deepseek"],"input":"optional","actions":[{"type":"copy","text":"{query}"},{"type":"open_url","url":"https://chat.deepseek.com/","encode":true}]}]}

Example (multi-command extension):
{"schema":1,"id":"tools.pdf","name":"PDF Tools","version":"1.0.0","description":"Read and write PDF files","keywords":["pdf"],"permissions":["open_path","clipboard.write"],"commands":[{"id":"open","name":"Open PDF","description":"Open a PDF file","keywords":["pdf open"],"input":"required","actions":[{"type":"open_path","path":"{query}"}]},{"id":"copy-path","name":"Copy PDF Path","description":"Copy the path to the clipboard","keywords":["pdf path"],"input":"required","actions":[{"type":"copy","text":"{query}"}]}]}

Rules:
- Do not use shell commands or unsupported action types.
- Keep keywords unique across commands and unlikely to collide with built-in keywords (open, find, settings, clipboard, snip, g, ddg, w, gh, yt).
- Multiple commands in one extension must each have their own keyword(s).
- Only use declared permissions."#
        .to_string()
}

fn settings_tab_info(tab: SettingsTab) -> (&'static str, &'static str) {
    let (title, description) = match tab {
        SettingsTab::General => (
            "General",
            "Hotkey, search behaviour and the health of your local indexes.",
        ),
        SettingsTab::Aliases => (
            "Aliases",
            "Reusable keyword shortcuts for searches, AI sites, folders, apps and commands. Default aliases like g, ds and docs can be edited, removed or extended.",
        ),
        SettingsTab::Appearance => (
            "Appearance",
            "Theme, accent colour and panel transparency. The preview updates as you edit.",
        ),
        SettingsTab::Files => (
            "Files",
            "Choose where Kestrel looks for files and how much it indexes.",
        ),
        SettingsTab::Clipboard => (
            "Clipboard",
            "Privacy-first clipboard history and searchable text snippets.",
        ),
        SettingsTab::Extensions => (
            "Extensions",
            "Add AI shortcuts, local agent launchers and scriptable capabilities. Presets install with one click; custom extensions use extension.json and optional JavaScript.",
        ),
        SettingsTab::About => (
            "About",
            "Version, shortcuts and how Kestrel relates to the tools that inspired it.",
        ),
    };
    (crate::i18n::tr(title), crate::i18n::tr(description))
}

fn format_count(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    let len = digits.len();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (len - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Mask the corners of an icon with a rounded rectangle so real application
/// icons blend into the rounded kind tiles instead of showing square corners.
fn round_icon_corners(image: &mut image::RgbaImage, radius: f32) {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return;
    }
    let (w, h) = (width as f32, height as f32);
    let radius = radius.min(w.min(h) * 0.5);
    for y in 0..height {
        for x in 0..width {
            let mut covered = 0u32;
            let mut samples = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    let qx = (px - w * 0.5).abs() - (w * 0.5 - radius);
                    let qy = (py - h * 0.5).abs() - (h * 0.5 - radius);
                    let outside = qx.max(0.0).powi(2) + qy.max(0.0).powi(2);
                    if outside <= radius * radius {
                        covered += 1;
                    }
                    samples += 1;
                }
            }
            let pixel = image.get_pixel_mut(x, y);
            pixel[3] = ((pixel[3] as f32) * covered as f32 / samples as f32).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        alias_issue, alias_keyword_counts, format_recorded_hotkey,
        format_recorded_hotkey_with_super, guard_text_matches, hide_to_tray_enabled,
        hotkey_guard_from_spec, next_alias_keyword, shortcut_from_item, toggle_should_hide,
        tray_toggle_should_hide, use_compact_window, AliasActionKind,
    };
    use crate::config::{Alias, ShortcutAction};
    use crate::model::{Action, ItemKind, LauncherItem};
    use eframe::egui::Modifiers;

    #[test]
    fn hotkey_and_tray_toggle_raise_before_hiding() {
        assert!(!toggle_should_hide(true, Some(false), None));
        assert!(toggle_should_hide(false, Some(true), None));
        assert!(toggle_should_hide(false, Some(true), Some(false)));
        assert!(!toggle_should_hide(false, Some(false), None));
        assert!(!toggle_should_hide(false, Some(true), Some(true)));
        assert!(!toggle_should_hide(false, None, None));
    }

    #[test]
    fn favorites_keep_the_full_launcher_visible_on_an_empty_query() {
        assert!(use_compact_window("", false));
        assert!(use_compact_window("   ", false));
        assert!(!use_compact_window("", true));
        assert!(!use_compact_window("notes", false));
    }

    #[test]
    fn tray_toggle_hides_visible_windows_even_when_unfocused() {
        assert!(tray_toggle_should_hide(false, Some(false)));
        assert!(tray_toggle_should_hide(false, None));
        assert!(!tray_toggle_should_hide(true, None));
        assert!(!tray_toggle_should_hide(false, Some(true)));
    }

    #[test]
    fn hide_to_tray_requires_tray_platform_and_non_wayland() {
        assert!(hide_to_tray_enabled(true, true, false));
        assert!(!hide_to_tray_enabled(false, true, false));
        assert!(!hide_to_tray_enabled(true, false, false));
        assert!(!hide_to_tray_enabled(true, true, true));
    }

    #[test]
    fn records_hotkeys_from_egui_modifiers() {
        let mut modifiers = Modifiers::CTRL;
        modifiers.shift = true;
        let spec = format_recorded_hotkey(eframe::egui::Key::K, &modifiers).unwrap();
        if cfg!(target_os = "macos") {
            assert_eq!(spec, "Cmd+Shift+K");
        } else {
            assert_eq!(spec, "Ctrl+Shift+K");
        }
        assert!(format_recorded_hotkey(eframe::egui::Key::A, &Modifiers::NONE).is_none());
        assert_eq!(
            format_recorded_hotkey(eframe::egui::Key::F9, &Modifiers::NONE).as_deref(),
            Some("F9")
        );
        if !cfg!(target_os = "macos") {
            assert_eq!(
                format_recorded_hotkey_with_super(eframe::egui::Key::K, &Modifiers::NONE, true)
                    .as_deref(),
                Some("Super+K")
            );
        }
    }

    #[test]
    fn hotkey_guard_tracks_the_configured_main_key() {
        let space = hotkey_guard_from_spec("Alt+Space").unwrap();
        assert_eq!(space.key, eframe::egui::Key::Space);
        assert_eq!(space.text.as_deref(), Some(" "));
        let letter = hotkey_guard_from_spec("Super+K").unwrap();
        assert_eq!(letter.key, eframe::egui::Key::K);
        assert_eq!(letter.text.as_deref(), Some("k"));
        let enter = hotkey_guard_from_spec("Ctrl+Enter").unwrap();
        assert_eq!(enter.key, eframe::egui::Key::Enter);
    }

    #[test]
    fn alias_target_builds_each_action_kind() {
        for (kind, target) in [
            (AliasActionKind::Path, "~/docs"),
            (AliasActionKind::Url, "https://example.com"),
            (AliasActionKind::App, "Terminal"),
            (AliasActionKind::Copy, "hello"),
            (AliasActionKind::Shell, "ls -la"),
            (AliasActionKind::Launch, "/usr/bin/foo --bar"),
            (AliasActionKind::Extension, "ai.deepseek:open"),
        ] {
            let action = kind.build(target);
            assert!(!action.is_blank());
            assert_eq!(AliasActionKind::of(&action), kind);
            assert_eq!(AliasActionKind::target_text(&action), target);
        }
    }

    #[test]
    fn shortcut_from_item_covers_pinnable_actions() {
        let item = LauncherItem::new(
            "file:/tmp/a",
            "a",
            "/tmp/a",
            ItemKind::File,
            Action::OpenPath("/tmp/a".into()),
        );
        assert_eq!(
            shortcut_from_item(&item),
            Some(ShortcutAction::Path {
                path: "/tmp/a".into()
            })
        );
        let settings = LauncherItem::new(
            "settings",
            "Settings",
            "",
            ItemKind::Setting,
            Action::Settings(None),
        );
        assert!(shortcut_from_item(&settings).is_none());
    }

    #[test]
    fn hotkey_guard_matches_repeated_ime_text() {
        assert!(guard_text_matches(Some("z"), "z"));
        assert!(guard_text_matches(Some("z"), "zzzz"));
        assert!(guard_text_matches(Some(" "), "   "));
        assert!(!guard_text_matches(Some("z"), "zh"));
        assert!(!guard_text_matches(None, "z"));
    }

    #[test]
    fn alias_validation_and_default_keywords() {
        let aliases = vec![
            Alias {
                name: "Search".into(),
                keyword: "g".into(),
                action: ShortcutAction::Url {
                    url: "https://example.com?q={query}".into(),
                },
            },
            Alias {
                name: "Duplicate".into(),
                keyword: "G".into(),
                action: ShortcutAction::Url {
                    url: "https://example.com".into(),
                },
            },
        ];
        let counts = alias_keyword_counts(&aliases);
        let reserved = vec!["a".to_string(), "f".to_string()];
        assert!(alias_issue(&aliases[0], &counts, &reserved).is_some());
        let reserved_alias = Alias {
            name: "Apps".into(),
            keyword: "a".into(),
            action: ShortcutAction::Path { path: "~/".into() },
        };
        assert!(alias_issue(&reserved_alias, &counts, &reserved).is_some());
        let bad_url = Alias {
            name: "Bad".into(),
            keyword: "bad".into(),
            action: ShortcutAction::Url {
                url: "not-a-url".into(),
            },
        };
        assert!(alias_issue(&bad_url, &counts, &reserved).is_some());
        assert_eq!(next_alias_keyword(&aliases), "alias");
        let with_alias = vec![Alias {
            name: "Alias".into(),
            keyword: "alias".into(),
            action: ShortcutAction::Copy { text: "x".into() },
        }];
        assert_eq!(next_alias_keyword(&with_alias), "alias2");
    }
}
